//! Dual-protocol Axum HTTP server providing 100% parity with v1.1.0:
//! - Streamable HTTP (`POST | GET | DELETE /mcp`) with `auto | stateful | stateless`
//!   session management (`Mcp-Session-Id`) and automatic `Accept` header normalization
//! - Legacy SSE (`GET /sse` + `POST /messages?sessionId=<id>`)
//! - Unauthenticated Discovery & Health (`GET /health`, `GET /.well-known/mcp.json`)
//! - Full CORS headers (`OPTIONS *` -> `204 No Content`)
//! - Constant-time API key authentication (`Authorization: Bearer`, `X-API-Key`, `?api_key=`)

use std::collections::HashMap;
use std::convert::Infallible;
use std::net::{IpAddr, SocketAddr};
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use axum::Router;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Query, State};
use axum::http::header::{ACCEPT, AUTHORIZATION, CONTENT_TYPE, ORIGIN, VARY};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, Request, StatusCode};
use axum::middleware::{self, Next};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use futures::Stream;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::{RwLock, mpsc, oneshot};
use url::{Host, Url};
use uuid::Uuid;
use yejian_core::{YEJIAN_RUST_VERSION, timing_safe_equal_strings};

use crate::assets::load_reader_html;
use crate::config::{HttpSessionMode, MAX_MAX_SESSIONS, MIN_MAX_SESSIONS, ServerConfig};
use crate::protocol::{
    McpServer, SUPPORTED_PROTOCOL_VERSIONS, contains_initialize_request, jsonrpc_error,
};

/// Maximum HTTP request body size (60 MiB — matches v1.1.0 parity).
pub const MAX_HTTP_BODY_BYTES: usize = 60 * 1024 * 1024;

/// Idle session timeout before reaping (30 minutes).
const SESSION_IDLE_TTL: Duration = Duration::from_secs(30 * 60);

struct StreamableSession {
    last_active: Instant,
    push_tx: Option<mpsc::Sender<Event>>,
    push_gen: u64,
}

struct LegacySseSession {
    last_active: Instant,
    tx: mpsc::Sender<Event>,
}

fn retain_active_streamable(map: &mut HashMap<String, StreamableSession>, now: Instant) {
    map.retain(|_, s| now.duration_since(s.last_active) <= SESSION_IDLE_TTL);
}

fn retain_active_sse(map: &mut HashMap<String, LegacySseSession>, now: Instant) {
    map.retain(|_, s| now.duration_since(s.last_active) <= SESSION_IDLE_TTL);
}

/// Shared state mounted on the Axum router.
pub struct HttpAppState {
    pub mcp: Arc<McpServer>,
    streamable_sessions: RwLock<HashMap<String, StreamableSession>>,
    sse_sessions: RwLock<HashMap<String, LegacySseSession>>,
}

impl HttpAppState {
    pub fn new(mcp: Arc<McpServer>) -> Arc<Self> {
        Arc::new(Self {
            mcp,
            streamable_sessions: RwLock::new(HashMap::new()),
            sse_sessions: RwLock::new(HashMap::new()),
        })
    }

    fn max_sessions(&self) -> usize {
        self.mcp
            .config
            .max_sessions
            .clamp(MIN_MAX_SESSIONS, MAX_MAX_SESSIONS)
    }

    pub async fn reap_idle_sessions(&self) {
        let now = Instant::now();
        {
            let mut map = self.streamable_sessions.write().await;
            retain_active_streamable(&mut map, now);
        }
        {
            let mut map = self.sse_sessions.write().await;
            retain_active_sse(&mut map, now);
        }
    }
}

enum SseCleanup {
    LegacySse {
        state: Arc<HttpAppState>,
        session_id: String,
    },
    StreamablePush {
        state: Arc<HttpAppState>,
        session_id: String,
        push_gen: u64,
    },
}

/// Drop-aware SSE stream wrapper that automatically unregisters closed Legacy SSE sessions
/// and clears disconnected Streamable HTTP push channels.
struct ManagedSseStream {
    rx: mpsc::Receiver<Event>,
    cleanup: Option<SseCleanup>,
}

impl Stream for ManagedSseStream {
    type Item = std::result::Result<Event, Infallible>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        match Pin::new(&mut self.rx).poll_recv(cx) {
            Poll::Ready(Some(ev)) => Poll::Ready(Some(Ok(ev))),
            Poll::Ready(None) => Poll::Ready(None),
            Poll::Pending => Poll::Pending,
        }
    }
}

impl Drop for ManagedSseStream {
    fn drop(&mut self) {
        if let Some(cleanup) = self.cleanup.take()
            && let Ok(handle) = tokio::runtime::Handle::try_current()
        {
            handle.spawn(async move {
                match cleanup {
                    SseCleanup::LegacySse { state, session_id } => {
                        state.sse_sessions.write().await.remove(&session_id);
                    }
                    SseCleanup::StreamablePush {
                        state,
                        session_id,
                        push_gen,
                    } => {
                        let mut map = state.streamable_sessions.write().await;
                        if let Some(sess) = map.get_mut(&session_id)
                            && sess.push_gen == push_gen
                        {
                            sess.push_tx = None;
                        }
                    }
                }
            });
        }
    }
}

/// Running HTTP server handle with actual bound address and graceful shutdown trigger.
pub struct RunningHttpServer {
    pub addr: SocketAddr,
    pub url: String,
    shutdown_tx: Option<oneshot::Sender<()>>,
    reaper_handle: tokio::task::JoinHandle<()>,
    server_handle: tokio::task::JoinHandle<()>,
}

impl RunningHttpServer {
    /// Gracefully shut down the Axum HTTP server and idle session reaper.
    pub async fn shutdown(mut self) {
        self.reaper_handle.abort();
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
        let _ = self.server_handle.await;
    }
}

/// Build the complete Axum router (reusable directly in unit/integration tests).
pub fn build_router(state: Arc<HttpAppState>) -> Router {
    Router::new()
        .route("/reader", get(handle_reader))
        .route("/health", get(handle_health))
        .route("/.well-known/mcp.json", get(handle_discovery))
        .route(
            "/mcp",
            post(handle_mcp_post)
                .get(handle_mcp_get)
                .delete(handle_mcp_delete),
        )
        .route("/sse", get(handle_legacy_sse))
        .route("/messages", post(handle_legacy_messages))
        .fallback(handle_not_found)
        .layer(DefaultBodyLimit::max(MAX_HTTP_BODY_BYTES))
        .layer(middleware::from_fn_with_state(
            Arc::clone(&state),
            cors_middleware,
        ))
        .with_state(state)
}

/// Normalize a configured bind host by trimming whitespace and surrounding IPv6 brackets.
fn normalize_bind_host(host: &str) -> &str {
    host.trim().trim_start_matches('[').trim_end_matches(']')
}

/// Classify whether the configured bind host is a loopback address (`127.0.0.0/8`, `::1`, or `localhost`).
pub fn is_loopback_host(host: &str) -> bool {
    let cleaned = normalize_bind_host(host);
    if cleaned.is_empty() {
        return false;
    }
    if cleaned
        .trim_end_matches('.')
        .eq_ignore_ascii_case("localhost")
    {
        return true;
    }
    match cleaned.parse::<IpAddr>() {
        Ok(IpAddr::V4(v4)) => v4.is_loopback(),
        Ok(IpAddr::V6(v6)) => v6.is_loopback(),
        Err(_) => false,
    }
}

/// Validate security guardrails before binding the HTTP listener.
///
/// Non-loopback bindings (e.g. `0.0.0.0`, `::`, LAN IPs) fail closed unless both
/// `YEJIAN_MCP_API_KEY` and `YEJIAN_ALLOWED_DIRS` are configured (or their explicit
/// unsafe opt-in flags are set). Loopback bindings continue to start cleanly while
/// emitting clear security notices when auth or directory sandboxing is unset.
pub fn validate_http_bind_security(config: &ServerConfig) -> Result<()> {
    let host = normalize_bind_host(&config.host);
    if is_loopback_host(host) {
        if config.api_key.is_none() {
            tracing::warn!(
                "Security notice: HTTP server bound to loopback host \"{host}\" without YEJIAN_MCP_API_KEY; set YEJIAN_MCP_API_KEY (or --api-key) to require authentication."
            );
        }
        if config.allowed_dirs.is_empty() {
            tracing::warn!(
                "Security notice: HTTP server bound to loopback host \"{host}\" without YEJIAN_ALLOWED_DIRS; set YEJIAN_ALLOWED_DIRS (or --allowed-dirs) to restrict local filesystem access."
            );
        }
        return Ok(());
    }

    if config.api_key.is_none() && !config.allow_unauthenticated_non_loopback {
        bail!(
            "Refusing to start HTTP server on non-loopback host \"{host}\" without authentication: \
             YEJIAN_MCP_API_KEY is not set. Provide YEJIAN_MCP_API_KEY (or --api-key), bind to a \
             loopback address (127.0.0.1 / ::1 / localhost), or explicitly opt in with \
             YEJIAN_ALLOW_UNAUTHENTICATED_NON_LOOPBACK=true / --allow-unauthenticated-non-loopback."
        );
    }

    if config.allowed_dirs.is_empty() && !config.allow_unrestricted_non_loopback_dirs {
        bail!(
            "Refusing to start HTTP server on non-loopback host \"{host}\" without a local \
             directory allowlist: YEJIAN_ALLOWED_DIRS is not set. Provide YEJIAN_ALLOWED_DIRS \
             (or --allowed-dirs), bind to a loopback address (127.0.0.1 / ::1 / localhost), or \
             explicitly opt in with YEJIAN_ALLOW_UNRESTRICTED_NON_LOOPBACK_DIRS=true / \
             --allow-unrestricted-non-loopback-dirs."
        );
    }

    Ok(())
}

/// Bind TCP listener and start serving dual-protocol Streamable HTTP + Legacy SSE.
pub async fn start_http_server(mcp: Arc<McpServer>) -> Result<RunningHttpServer> {
    validate_http_bind_security(&mcp.config)?;
    let host = normalize_bind_host(&mcp.config.host);
    let listener = TcpListener::bind((host, mcp.config.port)).await?;
    let addr = listener.local_addr()?;
    let url = if mcp.config.host == "0.0.0.0" {
        format!("http://127.0.0.1:{}", addr.port())
    } else {
        format!("http://{addr}")
    };

    let state = HttpAppState::new(mcp);
    let router = build_router(Arc::clone(&state));

    let reaper_state = Arc::clone(&state);
    let reaper_handle = tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(60));
        loop {
            interval.tick().await;
            reaper_state.reap_idle_sessions().await;
        }
    });

    let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();
    let server_handle = tokio::spawn(async move {
        let _ = axum::serve(listener, router)
            .with_graceful_shutdown(async {
                let _ = shutdown_rx.await;
            })
            .await;
    });

    Ok(RunningHttpServer {
        addr,
        url,
        shutdown_tx: Some(shutdown_tx),
        reaper_handle,
        server_handle,
    })
}

fn browser_origin_allowed(origin: &str, allowed: &[String]) -> bool {
    if allowed.iter().any(|value| value == origin) {
        return true;
    }
    let Ok(url) = Url::parse(origin) else {
        return false;
    };
    url.origin().ascii_serialization() == origin
        && matches!(url.scheme(), "http" | "https")
        && match url.host() {
            Some(Host::Domain("localhost")) => true,
            Some(Host::Ipv4(ip)) => ip.is_loopback(),
            Some(Host::Ipv6(ip)) => ip.is_loopback(),
            _ => false,
        }
}

async fn cors_middleware(
    State(state): State<Arc<HttpAppState>>,
    req: Request<axum::body::Body>,
    next: Next,
) -> Response {
    let origin = req.headers().get(ORIGIN).cloned();
    if let Some(origin) = &origin
        && !origin
            .to_str()
            .ok()
            .is_some_and(|value| browser_origin_allowed(value, &state.mcp.config.allowed_origins))
    {
        return StatusCode::FORBIDDEN.into_response();
    }
    let unsupported_version = req.uri().path() == "/mcp"
        && req
            .headers()
            .get("mcp-protocol-version")
            .is_some_and(|header| {
                !header
                    .to_str()
                    .ok()
                    .is_some_and(|version| SUPPORTED_PROTOCOL_VERSIONS.contains(&version))
            });
    let mut resp = if req.method() == Method::OPTIONS {
        StatusCode::NO_CONTENT.into_response()
    } else if unsupported_version {
        json_response(
            StatusCode::BAD_REQUEST,
            jsonrpc_error(Value::Null, -32600, "Unsupported MCP-Protocol-Version"),
            None,
        )
    } else {
        next.run(req).await
    };
    apply_cors_headers(resp.headers_mut(), origin);
    resp
}

fn apply_cors_headers(headers: &mut HeaderMap, origin: Option<HeaderValue>) {
    headers.append(VARY, HeaderValue::from_static("Origin"));
    if let Some(origin) = origin {
        headers.insert(
            HeaderName::from_static("access-control-allow-origin"),
            origin,
        );
    }
    headers.insert(
        HeaderName::from_static("access-control-allow-methods"),
        HeaderValue::from_static("GET, POST, DELETE, OPTIONS"),
    );
    headers.insert(
        HeaderName::from_static("access-control-allow-headers"),
        HeaderValue::from_static(
            "Content-Type, Authorization, X-API-Key, Mcp-Session-Id, MCP-Protocol-Version, Last-Event-ID",
        ),
    );
    headers.insert(
        HeaderName::from_static("access-control-expose-headers"),
        HeaderValue::from_static("Mcp-Session-Id, MCP-Protocol-Version"),
    );
}

#[derive(Debug, Default, Deserialize)]
struct AuthQuery {
    api_key: Option<String>,
    #[serde(rename = "sessionId")]
    session_id: Option<String>,
}

fn extract_api_key(headers: &HeaderMap, query_key: Option<&str>) -> Option<String> {
    if let Some(auth_val) = headers.get(AUTHORIZATION).and_then(|v| v.to_str().ok()) {
        let trimmed = auth_val.trim();
        if let Some(rest) = trimmed
            .strip_prefix("Bearer ")
            .or_else(|| trimmed.strip_prefix("bearer "))
            .or_else(|| {
                if trimmed.len() > 7 && trimmed[..7].eq_ignore_ascii_case("bearer ") {
                    Some(&trimmed[7..])
                } else {
                    None
                }
            })
        {
            let token = rest.trim();
            if !token.is_empty() {
                return Some(token.to_string());
            }
        }
    }

    if let Some(x_key) = headers.get("x-api-key").and_then(|v| v.to_str().ok()) {
        let token = x_key.trim();
        if !token.is_empty() {
            return Some(token.to_string());
        }
    }

    if let Some(q_key) = query_key {
        let token = q_key.trim();
        if !token.is_empty() {
            return Some(token.to_string());
        }
    }

    None
}

fn check_auth(
    state: &HttpAppState,
    headers: &HeaderMap,
    query_key: Option<&str>,
) -> Option<Response> {
    let expected = state.mcp.config.api_key.as_deref()?;
    let provided = extract_api_key(headers, query_key);
    let authorized = provided
        .as_deref()
        .is_some_and(|p| timing_safe_equal_strings(p, expected));

    if authorized {
        None
    } else {
        Some(json_response(
            StatusCode::UNAUTHORIZED,
            jsonrpc_error(
                Value::Null,
                -32001,
                "Unauthorized: valid Bearer token, X-API-Key, or ?api_key= is required",
            ),
            None,
        ))
    }
}

fn json_response(status: StatusCode, body: Value, session_id: Option<&str>) -> Response {
    let payload = serde_json::to_vec(&body).unwrap_or_else(|_| b"{}".to_vec());
    let mut resp = (status, payload).into_response();
    resp.headers_mut().insert(
        CONTENT_TYPE,
        HeaderValue::from_static("application/json; charset=utf-8"),
    );
    if let Some(sid) = session_id
        && let Ok(hv) = HeaderValue::from_str(sid)
    {
        resp.headers_mut()
            .insert(HeaderName::from_static("mcp-session-id"), hv);
    }
    resp
}

fn client_wants_sse_only(headers: &HeaderMap, json_response_only: bool) -> bool {
    if json_response_only {
        return false;
    }
    let accept = headers
        .get(ACCEPT)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    accept.contains("text/event-stream") && !accept.contains("application/json")
}

// =============================================================================
// GET /reader, GET /health & GET /.well-known/mcp.json (Unauthenticated)
// =============================================================================

async fn handle_reader(State(state): State<Arc<HttpAppState>>) -> Response {
    let (html, _source) = load_reader_html(state.mcp.config.app_html_path.as_deref());
    let mut resp = (StatusCode::OK, html).into_response();
    resp.headers_mut().insert(
        CONTENT_TYPE,
        HeaderValue::from_static("text/html; charset=utf-8"),
    );
    resp.headers_mut().insert(
        HeaderName::from_static("x-frame-options"),
        HeaderValue::from_static("DENY"),
    );
    resp.headers_mut().insert(
        HeaderName::from_static("content-security-policy"),
        HeaderValue::from_static("frame-ancestors 'none'"),
    );
    resp
}

async fn handle_health(State(state): State<Arc<HttpAppState>>) -> Response {
    let streamable_count = state.streamable_sessions.read().await.len();
    let sse_count = state.sse_sessions.read().await.len();
    json_response(
        StatusCode::OK,
        json!({
            "status": "ok",
            "name": "yejian-pdf-mcp",
            "version": YEJIAN_RUST_VERSION,
            "backend": state.mcp.backend_name(),
            "httpMode": state.mcp.config.http_mode.as_str(),
            "transports": ["streamable-http", "sse"],
            "endpoints": {
                "reader": "/reader",
                "mcp": "/mcp",
                "sse": "/sse",
                "messages": "/messages",
                "discovery": "/.well-known/mcp.json"
            },
            "counts": {
                "tools": state.mcp.tool_count(),
                "resources": state.mcp.resource_count(),
                "prompts": state.mcp.prompt_count()
            },
            "authRequired": state.mcp.config.api_key.is_some(),
            "activeSessions": {
                "streamable": streamable_count,
                "sse": sse_count
            }
        }),
        None,
    )
}

async fn handle_discovery(State(state): State<Arc<HttpAppState>>) -> Response {
    json_response(
        StatusCode::OK,
        json!({
            "name": "yejian-pdf-mcp",
            "displayName": "Yejian PDF (页间 PDF) Native Rust MCP Server",
            "version": YEJIAN_RUST_VERSION,
            "backend": state.mcp.backend_name(),
            "description": "Single-binary Rust MCP server for Yejian PDF: HiDPI PDFium/Hayro rendering, 24 backgrounds, 15 paper-ink themes with Smart Image Preservation, TOC outline, regex search, bookmarks/notes, PDF toolkit, reading stats, and embedded HiDPI interactive reader UI.",
            "transports": {
                "streamableHttp": "/mcp",
                "sse": "/sse",
                "messages": "/messages"
            },
            "auth": if state.mcp.config.api_key.is_some() {
                json!({ "type": "bearer_or_api_key" })
            } else {
                json!({ "type": "none" })
            }
        }),
        None,
    )
}

// =============================================================================
// Streamable HTTP: POST | GET | DELETE /mcp
// =============================================================================

async fn handle_mcp_post(
    State(state): State<Arc<HttpAppState>>,
    headers: HeaderMap,
    Query(query): Query<AuthQuery>,
    body: Bytes,
) -> Response {
    if let Some(unauth) = check_auth(&state, &headers, query.api_key.as_deref()) {
        return unauth;
    }

    let parsed: Value = match serde_json::from_slice(&body) {
        Ok(v) => v,
        Err(_) => {
            return json_response(
                StatusCode::BAD_REQUEST,
                jsonrpc_error(Value::Null, -32700, "Parse error: Invalid JSON"),
                None,
            );
        }
    };

    let incoming_sid = headers
        .get("mcp-session-id")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);

    let effective_sid = if let Some(sid) = incoming_sid {
        let mut map = state.streamable_sessions.write().await;
        match map.get_mut(&sid) {
            Some(sess) => {
                sess.last_active = Instant::now();
                Some(sid)
            }
            None => {
                return json_response(
                    StatusCode::NOT_FOUND,
                    jsonrpc_error(Value::Null, -32001, "Session not found"),
                    None,
                );
            }
        }
    } else {
        let is_init = contains_initialize_request(&parsed);
        let mode = state.mcp.config.http_mode;

        if is_init && mode != HttpSessionMode::Stateless {
            let max_sessions = state.max_sessions();
            let now = Instant::now();
            let mut map = state.streamable_sessions.write().await;
            if map.len() >= max_sessions {
                retain_active_streamable(&mut map, now);
            }
            if map.len() >= max_sessions {
                let req_id = parsed.get("id").cloned().unwrap_or(Value::Null);
                return json_response(
                    StatusCode::SERVICE_UNAVAILABLE,
                    jsonrpc_error(
                        req_id,
                        -32000,
                        "Service Unavailable: maximum active sessions reached",
                    ),
                    None,
                );
            }
            let new_sid = Uuid::new_v4().to_string();
            map.insert(
                new_sid.clone(),
                StreamableSession {
                    last_active: now,
                    push_tx: None,
                    push_gen: 0,
                },
            );
            Some(new_sid)
        } else if !is_init && mode == HttpSessionMode::Stateful {
            return json_response(
                StatusCode::BAD_REQUEST,
                jsonrpc_error(
                    Value::Null,
                    -32000,
                    "Bad Request: Mcp-Session-Id is required in stateful mode",
                ),
                None,
            );
        } else {
            // Auto non-init or stateless mode: execute one-shot cleanly
            None
        }
    };

    let maybe_resp = state.mcp.handle_jsonrpc_value(parsed).await;

    match maybe_resp {
        None => {
            let mut resp = StatusCode::ACCEPTED.into_response();
            if let Some(ref sid) = effective_sid
                && let Ok(hv) = HeaderValue::from_str(sid)
            {
                resp.headers_mut()
                    .insert(HeaderName::from_static("mcp-session-id"), hv);
            }
            resp
        }
        Some(resp_val) => {
            if client_wants_sse_only(&headers, state.mcp.config.json_response_only) {
                let data = serde_json::to_string(&resp_val).unwrap_or_else(|_| "{}".to_string());
                let (tx, rx) = mpsc::channel::<Event>(2);
                let _ = tx.try_send(Event::default().event("message").data(data));
                drop(tx);
                let stream = ManagedSseStream { rx, cleanup: None };
                let mut resp = Sse::new(stream).into_response();
                if let Some(ref sid) = effective_sid
                    && let Ok(hv) = HeaderValue::from_str(sid)
                {
                    resp.headers_mut()
                        .insert(HeaderName::from_static("mcp-session-id"), hv);
                }
                resp
            } else {
                json_response(StatusCode::OK, resp_val, effective_sid.as_deref())
            }
        }
    }
}

async fn handle_mcp_get(
    State(state): State<Arc<HttpAppState>>,
    headers: HeaderMap,
    Query(query): Query<AuthQuery>,
) -> Response {
    if let Some(unauth) = check_auth(&state, &headers, query.api_key.as_deref()) {
        return unauth;
    }
    if state.mcp.config.http_mode == HttpSessionMode::Stateless {
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    }

    let Some(sid) = headers
        .get("mcp-session-id")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return json_response(
            StatusCode::BAD_REQUEST,
            jsonrpc_error(Value::Null, -32000, "Mcp-Session-Id header is required"),
            None,
        );
    };

    let (rx, push_gen) = {
        let mut map = state.streamable_sessions.write().await;
        match map.get_mut(sid) {
            Some(sess) => {
                let (tx, rx) = mpsc::channel::<Event>(32);
                sess.last_active = Instant::now();
                sess.push_gen = sess.push_gen.wrapping_add(1);
                sess.push_tx = Some(tx);
                (rx, sess.push_gen)
            }
            None => {
                return json_response(
                    StatusCode::NOT_FOUND,
                    jsonrpc_error(Value::Null, -32001, "Session not found"),
                    None,
                );
            }
        }
    };

    let stream = ManagedSseStream {
        rx,
        cleanup: Some(SseCleanup::StreamablePush {
            state: Arc::clone(&state),
            session_id: sid.to_string(),
            push_gen,
        }),
    };
    let mut resp = Sse::new(stream)
        .keep_alive(
            KeepAlive::new()
                .interval(Duration::from_secs(15))
                .text("keep-alive"),
        )
        .into_response();
    if let Ok(hv) = HeaderValue::from_str(sid) {
        resp.headers_mut()
            .insert(HeaderName::from_static("mcp-session-id"), hv);
    }
    resp
}

async fn handle_mcp_delete(
    State(state): State<Arc<HttpAppState>>,
    headers: HeaderMap,
    Query(query): Query<AuthQuery>,
) -> Response {
    if let Some(unauth) = check_auth(&state, &headers, query.api_key.as_deref()) {
        return unauth;
    }
    if state.mcp.config.http_mode == HttpSessionMode::Stateless {
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    }

    let Some(sid) = headers
        .get("mcp-session-id")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return json_response(
            StatusCode::BAD_REQUEST,
            jsonrpc_error(Value::Null, -32000, "Mcp-Session-Id header is required"),
            None,
        );
    };

    let removed = state
        .streamable_sessions
        .write()
        .await
        .remove(sid)
        .is_some();
    if !removed {
        return json_response(
            StatusCode::NOT_FOUND,
            jsonrpc_error(Value::Null, -32001, "Session not found"),
            None,
        );
    }

    json_response(
        StatusCode::OK,
        json!({ "deleted": true, "sessionId": sid }),
        None,
    )
}

// =============================================================================
// Legacy SSE Transport: GET /sse & POST /messages?sessionId=<id>
// =============================================================================

async fn handle_legacy_sse(
    State(state): State<Arc<HttpAppState>>,
    headers: HeaderMap,
    Query(query): Query<AuthQuery>,
) -> Response {
    if let Some(unauth) = check_auth(&state, &headers, query.api_key.as_deref()) {
        return unauth;
    }

    let (session_id, rx) = {
        let max_sessions = state.max_sessions();
        let now = Instant::now();
        let mut map = state.sse_sessions.write().await;
        if map.len() >= max_sessions {
            retain_active_sse(&mut map, now);
        }
        if map.len() >= max_sessions {
            return json_response(
                StatusCode::SERVICE_UNAVAILABLE,
                jsonrpc_error(
                    Value::Null,
                    -32000,
                    "Service Unavailable: maximum active SSE sessions reached",
                ),
                None,
            );
        }

        let session_id = Uuid::new_v4().to_string();
        let (tx, rx) = mpsc::channel::<Event>(64);

        // Build RFC-safe messages callback endpoint forwarding ?api_key= if query-param auth was used
        let mut endpoint_url = format!("/messages?sessionId={session_id}");
        if let Some(ref key) = query.api_key {
            let trimmed = key.trim();
            if !trimmed.is_empty() {
                let encoded: String = url::form_urlencoded::Serializer::new(String::new())
                    .append_pair("api_key", trimmed)
                    .finish();
                endpoint_url.push('&');
                endpoint_url.push_str(&encoded);
            }
        }

        let _ = tx.try_send(Event::default().event("endpoint").data(endpoint_url));

        map.insert(
            session_id.clone(),
            LegacySseSession {
                last_active: now,
                tx,
            },
        );
        (session_id, rx)
    };

    let stream = ManagedSseStream {
        rx,
        cleanup: Some(SseCleanup::LegacySse {
            state: Arc::clone(&state),
            session_id,
        }),
    };

    Sse::new(stream)
        .keep_alive(
            KeepAlive::new()
                .interval(Duration::from_secs(15))
                .text("keep-alive"),
        )
        .into_response()
}

async fn handle_legacy_messages(
    State(state): State<Arc<HttpAppState>>,
    headers: HeaderMap,
    Query(query): Query<AuthQuery>,
    body: Bytes,
) -> Response {
    if let Some(unauth) = check_auth(&state, &headers, query.api_key.as_deref()) {
        return unauth;
    }

    let Some(sid) = query
        .session_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return json_response(
            StatusCode::BAD_REQUEST,
            json!({ "error": "Missing sessionId query parameter" }),
            None,
        );
    };

    let tx = {
        let mut map = state.sse_sessions.write().await;
        match map.get_mut(sid) {
            Some(sess) => {
                sess.last_active = Instant::now();
                sess.tx.clone()
            }
            None => {
                return json_response(
                    StatusCode::NOT_FOUND,
                    json!({ "error": format!("SSE session not found: {sid}") }),
                    None,
                );
            }
        }
    };

    let parsed: Value = match serde_json::from_slice(&body) {
        Ok(v) => v,
        Err(_) => {
            return json_response(
                StatusCode::BAD_REQUEST,
                jsonrpc_error(Value::Null, -32700, "Parse error: Invalid JSON"),
                None,
            );
        }
    };

    if let Some(resp_val) = state.mcp.handle_jsonrpc_value(parsed).await {
        let data = serde_json::to_string(&resp_val).unwrap_or_else(|_| "{}".to_string());
        if tx
            .send(Event::default().event("message").data(data))
            .await
            .is_err()
        {
            state.sse_sessions.write().await.remove(sid);
            return json_response(
                StatusCode::GONE,
                json!({ "error": "SSE stream closed" }),
                None,
            );
        }
    }

    (StatusCode::ACCEPTED, "Accepted").into_response()
}

async fn handle_not_found() -> Response {
    json_response(
        StatusCode::NOT_FOUND,
        json!({
            "error": "Not Found",
            "endpoints": ["/reader", "/mcp", "/sse", "/messages", "/health", "/.well-known/mcp.json"]
        }),
        None,
    )
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::config::ServerConfig;
    use tempfile::TempDir;

    fn test_state(max_sessions: usize) -> (TempDir, Arc<HttpAppState>) {
        let tmp = TempDir::new().unwrap();
        let mut cfg = ServerConfig::for_testing(tmp.path().to_path_buf());
        cfg.max_sessions = max_sessions;
        let mcp = Arc::new(McpServer::new(cfg));
        (tmp, HttpAppState::new(mcp))
    }

    fn init_payload(id: i64) -> Bytes {
        Bytes::from(
            serde_json::to_vec(&json!({
                "jsonrpc": "2.0",
                "id": id,
                "method": "initialize",
                "params": {
                    "protocolVersion": "2025-03-26",
                    "capabilities": {},
                    "clientInfo": { "name": "unit-test", "version": "1.0" }
                }
            }))
            .unwrap(),
        )
    }

    #[tokio::test]
    async fn expired_streamable_sessions_are_reaped_before_rejecting() {
        let (_tmp, state) = test_state(1);
        let stale_time = Instant::now() - SESSION_IDLE_TTL - Duration::from_secs(1);
        state.streamable_sessions.write().await.insert(
            "stale-sid".to_string(),
            StreamableSession {
                last_active: stale_time,
                push_tx: None,
                push_gen: 0,
            },
        );

        let resp = handle_mcp_post(
            State(Arc::clone(&state)),
            HeaderMap::new(),
            Query(AuthQuery::default()),
            init_payload(1),
        )
        .await;
        assert_eq!(resp.status(), StatusCode::OK);
        let map = state.streamable_sessions.read().await;
        assert_eq!(map.len(), 1);
        assert!(!map.contains_key("stale-sid"));
    }

    #[tokio::test]
    async fn expired_sse_sessions_are_reaped_before_rejecting() {
        let (_tmp, state) = test_state(1);
        let stale_time = Instant::now() - SESSION_IDLE_TTL - Duration::from_secs(1);
        let (tx, _rx) = mpsc::channel::<Event>(1);
        state.sse_sessions.write().await.insert(
            "stale-sse".to_string(),
            LegacySseSession {
                last_active: stale_time,
                tx,
            },
        );

        let resp = handle_legacy_sse(
            State(Arc::clone(&state)),
            HeaderMap::new(),
            Query(AuthQuery::default()),
        )
        .await;
        assert_eq!(resp.status(), StatusCode::OK);
        let map = state.sse_sessions.read().await;
        assert_eq!(map.len(), 1);
        assert!(!map.contains_key("stale-sse"));
    }

    #[tokio::test]
    async fn streamable_get_drop_clears_push_tx_without_clobbering_newer_stream() {
        let (_tmp, state) = test_state(4);
        state.streamable_sessions.write().await.insert(
            "sid-1".to_string(),
            StreamableSession {
                last_active: Instant::now(),
                push_tx: None,
                push_gen: 0,
            },
        );

        let mut headers = HeaderMap::new();
        headers.insert(
            HeaderName::from_static("mcp-session-id"),
            HeaderValue::from_static("sid-1"),
        );

        let resp1 = handle_mcp_get(
            State(Arc::clone(&state)),
            headers.clone(),
            Query(AuthQuery::default()),
        )
        .await;
        assert_eq!(resp1.status(), StatusCode::OK);
        assert!(
            state.streamable_sessions.read().await["sid-1"]
                .push_tx
                .is_some()
        );

        // Dropping the first stream clears push_tx.
        drop(resp1);
        tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                if state.streamable_sessions.read().await["sid-1"]
                    .push_tx
                    .is_none()
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("push_tx should be cleared after stream drop");

        // Opening a second stream while a first stream is still alive, then dropping the first,
        // must not clear the newer stream's push_tx.
        let resp_old = handle_mcp_get(
            State(Arc::clone(&state)),
            headers.clone(),
            Query(AuthQuery::default()),
        )
        .await;
        let resp_new = handle_mcp_get(
            State(Arc::clone(&state)),
            headers,
            Query(AuthQuery::default()),
        )
        .await;
        assert_eq!(resp_old.status(), StatusCode::OK);
        assert_eq!(resp_new.status(), StatusCode::OK);

        drop(resp_old);
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(
            state.streamable_sessions.read().await["sid-1"]
                .push_tx
                .is_some(),
            "dropping older stream must not clear newer stream's push_tx"
        );

        drop(resp_new);
        tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                if state.streamable_sessions.read().await["sid-1"]
                    .push_tx
                    .is_none()
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("push_tx should be cleared after newer stream drops");
    }

    #[test]
    fn loopback_host_classification() {
        for host in [
            "127.0.0.1",
            "127.0.0.2",
            "127.255.255.254",
            "::1",
            "[::1]",
            "localhost",
            "LOCALHOST",
            "localhost.",
            " 127.0.0.1 ",
        ] {
            assert!(
                is_loopback_host(host),
                "Expected \"{host}\" to be classified as loopback"
            );
        }

        for host in [
            "0.0.0.0",
            "::",
            "[::]",
            "192.168.1.10",
            "10.0.0.5",
            "172.16.0.2",
            "example.com",
            "localhost.example.com",
            "::ffff:127.0.0.1",
            "",
            "   ",
        ] {
            assert!(
                !is_loopback_host(host),
                "Expected \"{host}\" to be classified as non-loopback"
            );
        }
    }

    #[test]
    fn non_loopback_requires_auth_and_allowed_dirs_by_default() {
        let mut cfg = ServerConfig::for_testing(PathBuf::from("/tmp/yejian-test"));
        cfg.host = "0.0.0.0".to_string();

        // Missing API key fails closed
        let err = validate_http_bind_security(&cfg).unwrap_err().to_string();
        assert!(
            err.contains("YEJIAN_MCP_API_KEY"),
            "Unexpected error: {err}"
        );

        // With API key but without allowed_dirs fails closed and does not leak secret
        let secret = "top-secret-token-never-print";
        cfg.api_key = Some(secret.to_string());
        let err = validate_http_bind_security(&cfg).unwrap_err().to_string();
        assert!(
            err.contains("YEJIAN_ALLOWED_DIRS"),
            "Unexpected error: {err}"
        );
        assert!(!err.contains(secret), "Error message must not leak API key");

        // With both API key and allowed_dirs succeeds
        cfg.allowed_dirs = vec![PathBuf::from("/data/pdfs")];
        assert!(validate_http_bind_security(&cfg).is_ok());
    }

    #[test]
    fn non_loopback_explicit_opt_in_flags_and_ipv6_wildcard() {
        let mut cfg = ServerConfig::for_testing(PathBuf::from("/tmp/yejian-test"));
        cfg.host = "::".to_string();
        assert!(validate_http_bind_security(&cfg).is_err());

        cfg.allow_unauthenticated_non_loopback = true;
        // Still blocked because allowed_dirs is empty
        let err = validate_http_bind_security(&cfg).unwrap_err().to_string();
        assert!(
            err.contains("YEJIAN_ALLOWED_DIRS"),
            "Unexpected error: {err}"
        );

        cfg.allow_unrestricted_non_loopback_dirs = true;
        assert!(validate_http_bind_security(&cfg).is_ok());
    }

    #[test]
    fn loopback_hosts_allow_dev_startup_without_auth_or_allowlist() {
        for host in ["127.0.0.1", "::1", "localhost"] {
            let mut cfg = ServerConfig::for_testing(PathBuf::from("/tmp/yejian-test"));
            cfg.host = host.to_string();
            assert!(
                validate_http_bind_security(&cfg).is_ok(),
                "Loopback host {host} should start cleanly"
            );
        }
    }

    #[tokio::test]
    async fn reader_endpoint_sets_anti_framing_headers() {
        let (_tmp, state) = test_state(4);
        let resp = handle_reader(State(Arc::clone(&state))).await;
        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(
            resp.headers()
                .get(CONTENT_TYPE)
                .and_then(|v| v.to_str().ok()),
            Some("text/html; charset=utf-8")
        );
        assert_eq!(
            resp.headers()
                .get("x-frame-options")
                .and_then(|v| v.to_str().ok()),
            Some("DENY")
        );
        assert_eq!(
            resp.headers()
                .get("content-security-policy")
                .and_then(|v| v.to_str().ok()),
            Some("frame-ancestors 'none'")
        );
    }
}
