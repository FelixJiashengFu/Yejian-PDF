//! Secure PDF source loader (local file, SSRF-guarded remote HTTP/HTTPS URL,
//! Base64 bytes, and compile-time embedded sample PDF) plus a bounded LRU cache
//! of open `YejianDocument` instances keyed by both `doc_id` and source metadata.

use std::collections::VecDeque;
use std::fs;
use std::future::Future;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime};

use base64::Engine as _;
use futures::StreamExt as _;
use reqwest::redirect::Policy;
use sha2::{Digest, Sha256};
use tokio::sync::RwLock;
use url::Url;
use uuid::Uuid;
use yejian_core::{
    MAX_REMOTE_REDIRECTS, PdfEngine, SourceFormat, ValidatedRemoteUrl, YejianDocument, YejianError,
    resolve_safe_local_path, validate_pdf_magic_header, validate_redirect_hop,
    validate_remote_pdf_url,
};

use crate::assets::{EMBEDDED_SAMPLE_PDF, SAMPLE_PDF_FILE_NAME};
use crate::config::ServerConfig;

/// Default TTL for cached remote HTTP/HTTPS PDF documents (60 seconds).
pub const DEFAULT_REMOTE_URL_CACHE_TTL: Duration = Duration::from_secs(60);

/// Input arguments describing where to load a PDF from.
#[derive(Debug, Clone, Default)]
pub struct PdfSourceArgs {
    pub doc_id: Option<String>,
    pub file_path: Option<String>,
    pub pdf_url: Option<String>,
    pub pdf_base64: Option<String>,
    pub file_name: Option<String>,
    pub use_sample: bool,
    pub password: Option<String>,
}

/// Loaded PDF document alongside its source provenance.
#[derive(Clone)]
pub struct LoadedPdf {
    pub doc: YejianDocument,
    pub source_kind: &'static str,
    pub resolved_location: String,
    pub local_file_path: Option<String>,
}

/// Source-derived cache key for transparent document reuse across MCP tool calls.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum SourceCacheKey {
    LocalFile {
        canonical_path: PathBuf,
        file_len: u64,
        modified: Option<SystemTime>,
        password_digest: [u8; 32],
    },
    Sample {
        sample_id: &'static str,
        password_digest: [u8; 32],
    },
    RemoteUrl {
        normalized_url: String,
        password_digest: [u8; 32],
    },
}

/// Compute a domain-separated SHA-256 digest of an optional PDF password.
/// `None` and `Some("")` intentionally map to distinct digests.
pub fn hash_password(password: Option<&str>) -> [u8; 32] {
    let mut hasher = Sha256::new();
    match password {
        None => hasher.update([0u8]),
        Some(pwd) => {
            hasher.update([1u8]);
            hasher.update(pwd.as_bytes());
        }
    }
    hasher.finalize().into()
}

/// Snapshot of `OpenDocCache` lookup counters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CacheStats {
    pub hits: u64,
    pub misses: u64,
}

struct CacheEntry {
    doc_id: String,
    source_key: Option<SourceCacheKey>,
    loaded: LoadedPdf,
    expires_at: Option<Instant>,
}

/// Bounded LRU cache (default max 6 open documents) supporting both UUID `doc_id`
/// lookups (MCP App UI) and source-keyed lookups (core MCP tools).
pub struct OpenDocCache {
    /// Ordered from least-recently-used (front) to most-recently-used (back).
    entries: RwLock<VecDeque<CacheEntry>>,
    capacity: usize,
    remote_ttl: Duration,
    hits: AtomicU64,
    misses: AtomicU64,
}

impl OpenDocCache {
    pub fn new(capacity: usize) -> Self {
        Self::with_remote_ttl(capacity, DEFAULT_REMOTE_URL_CACHE_TTL)
    }

    pub fn with_remote_ttl(capacity: usize, remote_ttl: Duration) -> Self {
        let cap = capacity.max(1);
        Self {
            entries: RwLock::new(VecDeque::with_capacity(cap)),
            capacity: cap,
            remote_ttl,
            hits: AtomicU64::new(0),
            misses: AtomicU64::new(0),
        }
    }

    pub fn remote_ttl(&self) -> Duration {
        self.remote_ttl
    }

    pub fn stats(&self) -> CacheStats {
        CacheStats {
            hits: self.hits.load(Ordering::Relaxed),
            misses: self.misses.load(Ordering::Relaxed),
        }
    }

    pub fn reset_stats(&self) {
        self.hits.store(0, Ordering::Relaxed);
        self.misses.store(0, Ordering::Relaxed);
    }

    pub async fn len(&self) -> usize {
        self.entries.read().await.len()
    }

    pub async fn is_empty(&self) -> bool {
        self.entries.read().await.is_empty()
    }

    pub async fn get(&self, doc_id: &str) -> Option<LoadedPdf> {
        let mut guard = self.entries.write().await;
        if let Some(pos) = guard.iter().position(|e| e.doc_id == doc_id)
            && let Some(entry) = guard.remove(pos)
        {
            let loaded = entry.loaded.clone();
            guard.push_back(entry);
            self.hits.fetch_add(1, Ordering::Relaxed);
            return Some(loaded);
        }
        self.misses.fetch_add(1, Ordering::Relaxed);
        None
    }

    pub async fn get_by_source_key(&self, key: &SourceCacheKey) -> Option<LoadedPdf> {
        let mut guard = self.entries.write().await;
        let now = Instant::now();
        if let Some(pos) = guard
            .iter()
            .position(|e| e.source_key.as_ref() == Some(key))
        {
            let expired = guard[pos].expires_at.is_some_and(|exp| now >= exp);
            if expired {
                guard.remove(pos);
                self.misses.fetch_add(1, Ordering::Relaxed);
                return None;
            }
            if let Some(entry) = guard.remove(pos) {
                let loaded = entry.loaded.clone();
                guard.push_back(entry);
                self.hits.fetch_add(1, Ordering::Relaxed);
                return Some(loaded);
            }
        }
        self.misses.fetch_add(1, Ordering::Relaxed);
        None
    }

    pub async fn insert_with_source_key(&self, key: SourceCacheKey, loaded: LoadedPdf) -> String {
        let expires_at = match key {
            SourceCacheKey::RemoteUrl { .. } => Some(Instant::now() + self.remote_ttl),
            SourceCacheKey::LocalFile { .. } | SourceCacheKey::Sample { .. } => None,
        };
        let mut guard = self.entries.write().await;
        if let Some(pos) = guard
            .iter()
            .position(|e| e.source_key.as_ref() == Some(&key))
            && let Some(mut existing) = guard.remove(pos)
        {
            let doc_id = existing.doc_id.clone();
            existing.loaded = loaded;
            existing.expires_at = expires_at;
            guard.push_back(existing);
            return doc_id;
        }
        while guard.len() >= self.capacity {
            guard.pop_front();
        }
        let doc_id = Uuid::new_v4().to_string();
        guard.push_back(CacheEntry {
            doc_id: doc_id.clone(),
            source_key: Some(key),
            loaded,
            expires_at,
        });
        doc_id
    }

    pub async fn insert_or_reuse(&self, loaded: LoadedPdf) -> String {
        let mut guard = self.entries.write().await;
        if let Some(pos) = guard.iter().rposition(|existing| {
            existing.loaded.doc.doc_key() == loaded.doc.doc_key()
                && existing.loaded.resolved_location == loaded.resolved_location
        }) && let Some(entry) = guard.remove(pos)
        {
            let id = entry.doc_id.clone();
            guard.push_back(entry);
            return id;
        }
        while guard.len() >= self.capacity {
            guard.pop_front();
        }
        let doc_id = Uuid::new_v4().to_string();
        guard.push_back(CacheEntry {
            doc_id: doc_id.clone(),
            source_key: None,
            loaded,
            expires_at: None,
        });
        doc_id
    }
}

/// Format byte sizes cleanly for human-readable tool summaries.
pub fn format_bytes(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = 1024.0 * 1024.0;
    if (bytes as f64) >= MIB {
        format!("{:.2} MiB", bytes as f64 / MIB)
    } else if (bytes as f64) >= KIB {
        format!("{:.1} KiB", bytes as f64 / KIB)
    } else {
        format!("{bytes} B")
    }
}

/// Allow books, documents and pictures.
///
/// Source code, configuration and data files stay closed: this server is for reading
/// documents and must not become a general way to read a user's files.
pub fn require_document(name: &str, bytes: &[u8]) -> std::result::Result<(), YejianError> {
    match SourceFormat::detect(name, bytes) {
        None | Some(SourceFormat::Pdf) => validate_pdf_magic_header(bytes),
        Some(format) if format.is_document() => Ok(()),
        Some(_) => Err(YejianError::InvalidPath(format!(
            "\"{name}\" is not a document. Use PDF, EPUB, DOCX, FB2, Markdown, HTML, SVG, CBZ or a picture"
        ))),
    }
}

/// The same rule for toolbox inputs, which are read by path.
pub fn require_document_path(path: &Path) -> std::result::Result<(), YejianError> {
    use std::io::Read as _;
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    match SourceFormat::from_name(&name) {
        Some(format) if !format.is_document() => {
            let mut head = Vec::new();
            fs::File::open(path)?.take(1024).read_to_end(&mut head)?;
            require_document(&name, &head)
        }
        _ => Ok(()),
    }
}

/// Load a PDF from cache (`doc_id` or source key) or from exactly one of `file_path`, `pdf_url`, `pdf_base64`, `use_sample`.
pub async fn load_pdf_source(
    args: &PdfSourceArgs,
    config: &ServerConfig,
    engine: &Arc<PdfEngine>,
    http_client: &reqwest::Client,
    cache: Option<&OpenDocCache>,
) -> std::result::Result<LoadedPdf, YejianError> {
    if let Some(cache) = cache
        && let Some(ref doc_id) = args.doc_id
        && !doc_id.trim().is_empty()
        && let Some(cached) = cache.get(doc_id.trim()).await
    {
        return Ok(cached);
    }

    let has_path = args
        .file_path
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty());
    let has_url = args
        .pdf_url
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty());
    let has_b64 = args
        .pdf_base64
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty());
    let has_sample = args.use_sample;

    let count = usize::from(has_path)
        + usize::from(has_url)
        + usize::from(has_b64)
        + usize::from(has_sample);

    if count == 0 {
        return Err(YejianError::InvalidPath(
            "Provide one PDF source: file_path, pdf_url, pdf_base64, or use_sample=true / \
             请提供 PDF 来源：file_path、pdf_url、pdf_base64 或 use_sample=true"
                .to_string(),
        ));
    }
    if count > 1 && !(has_path && !has_url && !has_b64 && has_sample) {
        return Err(YejianError::InvalidPath(
            "Specify only one PDF source (file_path, pdf_url, pdf_base64, or use_sample) / \
             请仅指定一种 PDF 来源"
                .to_string(),
        ));
    }

    let password = args.password.clone();
    let password_digest = hash_password(password.as_deref());

    // 1. Local file path (symlink-safe YEJIAN_ALLOWED_DIRS containment)
    if has_path {
        let raw_path = args.file_path.clone().unwrap_or_default();
        let allowed_dirs = config.allowed_dirs.clone();
        let max_pdf_bytes = config.max_pdf_bytes;
        let (safe_path, source_key) =
            tokio::task::spawn_blocking(move || -> std::result::Result<_, YejianError> {
            let safe_path = resolve_safe_local_path(&raw_path, &allowed_dirs)?;
            let meta = fs::metadata(&safe_path)?;
            if !meta.is_file() {
                return Err(YejianError::InvalidPath(format!(
                    "Path is not a regular file: {}",
                    safe_path.display()
                )));
            }
            if meta.len() as usize > max_pdf_bytes {
                return Err(YejianError::FileTooLarge {
                    actual_bytes: meta.len(),
                    max_bytes: max_pdf_bytes as u64,
                });
            }
            let source_key = SourceCacheKey::LocalFile {
                canonical_path: safe_path.clone(),
                file_len: meta.len(),
                modified: meta.modified().ok(),
                password_digest,
            };
            Ok((safe_path, source_key))
        })
        .await
        .map_err(|e| YejianError::Backend(format!("Blocking task failed: {e}")))??;

        if let Some(cache) = cache
            && let Some(cached) = cache.get_by_source_key(&source_key).await
        {
            return Ok(cached);
        }
        let engine = Arc::clone(engine);
        let loaded = tokio::task::spawn_blocking(move || -> std::result::Result<_, YejianError> {
            let bytes = fs::read(&safe_path)?;
            let file_name = safe_path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "document.pdf".to_string());
            require_document(&file_name, &bytes)?;
            let folder = safe_path.parent().unwrap_or(Path::new("."));
            let doc = engine.open_bytes_in(bytes, file_name, password.as_deref(), folder)?;
            let resolved_str = safe_path.display().to_string();
            Ok(LoadedPdf {
                doc,
                source_kind: "local",
                resolved_location: resolved_str.clone(),
                local_file_path: Some(resolved_str),
            })
        })
        .await
        .map_err(|e| YejianError::Backend(format!("Blocking task failed: {e}")))??;

        if let Some(cache) = cache {
            cache
                .insert_with_source_key(source_key, loaded.clone())
                .await;
        }
        return Ok(loaded);
    }

    // 2. Embedded built-in sample PDF (works from ANY working directory)
    if has_sample {
        let source_key = SourceCacheKey::Sample {
            sample_id: SAMPLE_PDF_FILE_NAME,
            password_digest,
        };
        if let Some(cache) = cache
            && let Some(cached) = cache.get_by_source_key(&source_key).await
        {
            return Ok(cached);
        }

        let engine = Arc::clone(engine);
        let loaded = tokio::task::spawn_blocking(move || -> std::result::Result<_, YejianError> {
            let bytes = EMBEDDED_SAMPLE_PDF.to_vec();
            validate_pdf_magic_header(&bytes)?;
            let doc = engine.open_bytes(bytes, SAMPLE_PDF_FILE_NAME, password.as_deref())?;
            Ok(LoadedPdf {
                doc,
                source_kind: "sample",
                resolved_location: format!("embedded://{SAMPLE_PDF_FILE_NAME}"),
                local_file_path: None,
            })
        })
        .await
        .map_err(|e| YejianError::Backend(format!("Blocking task failed: {e}")))??;

        if let Some(cache) = cache {
            cache
                .insert_with_source_key(source_key, loaded.clone())
                .await;
        }
        return Ok(loaded);
    }

    // 3. Base64-encoded PDF bytes
    if has_b64 {
        let raw_b64 = args.pdf_base64.clone().unwrap_or_default();
        let file_name_arg = args.file_name.clone();
        let max_pdf_bytes = config.max_pdf_bytes;
        let engine = Arc::clone(engine);
        let loaded = tokio::task::spawn_blocking(move || -> std::result::Result<_, YejianError> {
            let trimmed = raw_b64.trim();
            let stripped = trimmed
                .split_once("base64,")
                .map(|(_, rest)| rest)
                .unwrap_or(trimmed);
            let cleaned: String = stripped
                .chars()
                .filter(|c| !c.is_ascii_whitespace())
                .collect();
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(cleaned.as_bytes())
                .map_err(|e| YejianError::InvalidPdf(format!("Invalid base64 PDF payload: {e}")))?;
            if bytes.len() > max_pdf_bytes {
                return Err(YejianError::FileTooLarge {
                    actual_bytes: bytes.len() as u64,
                    max_bytes: max_pdf_bytes as u64,
                });
            }
            let safe_name = file_name_arg
                .as_deref()
                .and_then(|s| Path::new(s.trim()).file_name())
                .map(|s| s.to_string_lossy().into_owned())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "uploaded.pdf".to_string());
            require_document(&safe_name, &bytes)?;
            let doc = engine.open_bytes(bytes, safe_name, password.as_deref())?;
            let resolved_location = format!("base64://{}", doc.doc_key());
            Ok(LoadedPdf {
                doc,
                source_kind: "base64",
                resolved_location,
                local_file_path: None,
            })
        })
        .await
        .map_err(|e| YejianError::Backend(format!("Blocking task failed: {e}")))??;
        if let Some(cache) = cache {
            cache.insert_or_reuse(loaded.clone()).await;
        }
        return Ok(loaded);
    }

    // 4. Remote HTTP/HTTPS URL with full SSRF + redirect + streaming byte limit guard
    let raw_url = args.pdf_url.as_deref().unwrap_or_default().trim();
    if !config.allow_remote_url {
        return Err(YejianError::SsrfBlocked {
            url: raw_url.to_string(),
            reason: "Remote PDF URLs are disabled by YEJIAN_ALLOW_REMOTE_URL=false".to_string(),
        });
    }

    let raw_url_owned = raw_url.to_string();
    let allow_private_urls = config.allow_private_urls;
    let validated = tokio::task::spawn_blocking(move || {
        validate_remote_pdf_url(&raw_url_owned, allow_private_urls)
    })
    .await
    .map_err(|e| YejianError::Backend(format!("Blocking task failed: {e}")))??;

    let source_key = SourceCacheKey::RemoteUrl {
        normalized_url: validated.url.as_str().to_string(),
        password_digest,
    };
    if let Some(cache) = cache
        && let Some(cached) = cache.get_by_source_key(&source_key).await
    {
        return Ok(cached);
    }

    let (bytes, final_url) = fetch_validated_remote_pdf_inner(
        validated,
        allow_private_urls,
        config.max_pdf_bytes,
        Some(http_client),
        |current_url, location, hop| async move {
            tokio::task::spawn_blocking(move || {
                validate_redirect_hop(&current_url, &location, hop, allow_private_urls)
            })
            .await
            .map_err(|e| YejianError::Backend(format!("Blocking task failed: {e}")))?
        },
    )
    .await?;

    let engine = Arc::clone(engine);
    let loaded = tokio::task::spawn_blocking(move || -> std::result::Result<_, YejianError> {
        validate_pdf_magic_header(&bytes)?;

        let file_name = Url::parse(&final_url)
            .ok()
            .and_then(|u| {
                u.path_segments()
                    .and_then(|mut segs| segs.next_back())
                    .map(ToString::to_string)
            })
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "remote.pdf".to_string());

        let doc = engine.open_bytes(bytes, file_name, password.as_deref())?;
        Ok(LoadedPdf {
            doc,
            source_kind: "remote",
            resolved_location: final_url,
            local_file_path: None,
        })
    })
    .await
    .map_err(|e| YejianError::Backend(format!("Blocking task failed: {e}")))??;

    if let Some(cache) = cache {
        cache
            .insert_with_source_key(source_key, loaded.clone())
            .await;
    }
    Ok(loaded)
}

fn build_remote_http_client(
    validated: &ValidatedRemoteUrl,
    allow_private_urls: bool,
) -> std::result::Result<reqwest::Client, YejianError> {
    let mut builder = reqwest::Client::builder()
        .redirect(Policy::none())
        .timeout(Duration::from_secs(20))
        .user_agent("yejian-pdf-mcp/2.0");

    if !allow_private_urls {
        builder = builder.no_proxy();
        if matches!(validated.url.host(), Some(url::Host::Domain(_))) {
            if validated.resolved_ips.is_empty() {
                return Err(YejianError::SsrfBlocked {
                    url: validated.url.to_string(),
                    reason: format!(
                        "No validated IP addresses available for host \"{}\"",
                        validated.hostname
                    ),
                });
            }
            let port = validated.url.port_or_known_default().unwrap_or(443);
            let socket_addrs: Vec<SocketAddr> = validated
                .resolved_ips
                .iter()
                .map(|ip| SocketAddr::new(*ip, port))
                .collect();
            builder = builder.resolve_to_addrs(&validated.hostname, &socket_addrs);
        }
    }

    builder
        .build()
        .map_err(|e| YejianError::Backend(format!("Failed to build HTTP client: {e}")))
}

#[cfg_attr(not(test), allow(dead_code))]
async fn fetch_validated_remote_pdf<F>(
    initial: ValidatedRemoteUrl,
    allow_private_urls: bool,
    max_pdf_bytes: usize,
    mut validate_next_hop: F,
) -> std::result::Result<(Vec<u8>, String), YejianError>
where
    F: FnMut(&url::Url, &str, usize) -> std::result::Result<ValidatedRemoteUrl, YejianError>,
{
    fetch_validated_remote_pdf_inner(
        initial,
        allow_private_urls,
        max_pdf_bytes,
        None,
        |current_url, location, hop| std::future::ready(validate_next_hop(&current_url, &location, hop)),
    )
    .await
}

async fn fetch_validated_remote_pdf_inner<F, Fut>(
    initial: ValidatedRemoteUrl,
    allow_private_urls: bool,
    max_pdf_bytes: usize,
    pooled_client: Option<&reqwest::Client>,
    mut validate_next_hop: F,
) -> std::result::Result<(Vec<u8>, String), YejianError>
where
    F: FnMut(url::Url, String, usize) -> Fut,
    Fut: Future<Output = std::result::Result<ValidatedRemoteUrl, YejianError>>,
{
    let mut current = initial;

    for hop in 0..=MAX_REMOTE_REDIRECTS {
        let owned_client;
        let client = if !allow_private_urls
            && matches!(current.url.host(), Some(url::Host::Domain(_)))
        {
            owned_client = build_remote_http_client(&current, allow_private_urls)?;
            &owned_client
        } else if let Some(pooled) = pooled_client {
            pooled
        } else {
            owned_client = build_remote_http_client(&current, allow_private_urls)?;
            &owned_client
        };
        let resp =
            client
                .get(current.url.clone())
                .send()
                .await
                .map_err(|e| YejianError::InvalidUrl {
                    url: current.url.to_string(),
                    reason: format!("Remote fetch failed: {e}"),
                })?;

        let status = resp.status();
        if status.is_redirection() {
            let location = resp
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .ok_or_else(|| YejianError::InvalidUrl {
                    url: current.url.to_string(),
                    reason: "Redirect response missing Location header".to_string(),
                })?
                .to_string();
            current = validate_next_hop(current.url.clone(), location, hop).await?;
            continue;
        }

        if !status.is_success() {
            return Err(YejianError::InvalidUrl {
                url: current.url.to_string(),
                reason: format!("Remote server returned HTTP {}", status.as_u16()),
            });
        }

        if let Some(len) = resp.content_length()
            && len as usize > max_pdf_bytes
        {
            return Err(YejianError::FileTooLarge {
                actual_bytes: len,
                max_bytes: max_pdf_bytes as u64,
            });
        }

        let mut buf = Vec::new();
        let mut stream = resp.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|e| YejianError::InvalidUrl {
                url: current.url.to_string(),
                reason: format!("Failed while streaming remote PDF: {e}"),
            })?;
            if buf.len().saturating_add(chunk.len()) > max_pdf_bytes {
                return Err(YejianError::FileTooLarge {
                    actual_bytes: buf.len().saturating_add(chunk.len()) as u64,
                    max_bytes: max_pdf_bytes as u64,
                });
            }
            buf.extend_from_slice(&chunk);
        }

        return Ok((buf, current.url.to_string()));
    }

    Err(YejianError::SsrfBlocked {
        url: current.url.to_string(),
        reason: format!("Too many redirects (max {MAX_REMOTE_REDIRECTS})"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{Router, http::HeaderMap, response::Redirect, routing::get};
    use std::net::{IpAddr, Ipv4Addr};
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    use tokio::net::TcpListener;

    #[tokio::test]
    async fn fetch_validated_remote_pdf_pins_dns_across_redirect_hops() {
        let hop1_hits = Arc::new(AtomicUsize::new(0));
        let hop2_hits = Arc::new(AtomicUsize::new(0));

        // Hop 2 server: serves a minimal valid PDF payload and checks Host header
        let hop2_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let hop2_port = hop2_listener.local_addr().unwrap().port();
        let hop2_hits_clone = Arc::clone(&hop2_hits);
        let hop2_app = Router::new().route(
            "/final.pdf",
            get(move |headers: HeaderMap| {
                let hits = Arc::clone(&hop2_hits_clone);
                async move {
                    let host = headers
                        .get(axum::http::header::HOST)
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or_default();
                    assert_eq!(host, format!("hop2.invalid:{hop2_port}"));
                    hits.fetch_add(1, Ordering::SeqCst);
                    b"%PDF-1.7\n%%EOF\n".as_slice()
                }
            }),
        );
        let hop2_handle = tokio::spawn(async move {
            let _ = axum::serve(hop2_listener, hop2_app).await;
        });

        // Hop 1 server: redirects to an unresolvable `.invalid` domain on hop2_port
        let hop1_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let hop1_port = hop1_listener.local_addr().unwrap().port();
        let hop1_hits_clone = Arc::clone(&hop1_hits);
        let redirect_target = format!("http://hop2.invalid:{hop2_port}/final.pdf");
        let hop1_app = Router::new().route(
            "/start.pdf",
            get(move |headers: HeaderMap| {
                let hits = Arc::clone(&hop1_hits_clone);
                let target = redirect_target.clone();
                async move {
                    let host = headers
                        .get(axum::http::header::HOST)
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or_default();
                    assert_eq!(host, format!("hop1.invalid:{hop1_port}"));
                    hits.fetch_add(1, Ordering::SeqCst);
                    Redirect::temporary(&target)
                }
            }),
        );
        let hop1_handle = tokio::spawn(async move {
            let _ = axum::serve(hop1_listener, hop1_app).await;
        });

        let initial_url =
            url::Url::parse(&format!("http://hop1.invalid:{hop1_port}/start.pdf")).unwrap();
        let initial = ValidatedRemoteUrl {
            url: initial_url,
            hostname: "hop1.invalid".to_string(),
            resolved_ips: vec![IpAddr::V4(Ipv4Addr::LOCALHOST)],
        };

        let (bytes, final_url) =
            fetch_validated_remote_pdf(initial, false, 1024 * 1024, |current, location, hop| {
                assert_eq!(hop, 0);
                let next_url = current.join(location).unwrap();
                assert_eq!(next_url.host_str(), Some("hop2.invalid"));
                Ok(ValidatedRemoteUrl {
                    url: next_url,
                    hostname: "hop2.invalid".to_string(),
                    resolved_ips: vec![IpAddr::V4(Ipv4Addr::LOCALHOST)],
                })
            })
            .await
            .expect("pinned DNS across redirect hops should succeed");

        assert_eq!(bytes, b"%PDF-1.7\n%%EOF\n");
        assert_eq!(
            final_url,
            format!("http://hop2.invalid:{hop2_port}/final.pdf")
        );
        assert_eq!(hop1_hits.load(Ordering::SeqCst), 1);
        assert_eq!(hop2_hits.load(Ordering::SeqCst), 1);

        hop1_handle.abort();
        hop2_handle.abort();
    }

    fn make_loaded(engine: &PdfEngine, label: &str) -> LoadedPdf {
        let doc = engine
            .open_bytes(EMBEDDED_SAMPLE_PDF.to_vec(), label, None)
            .expect("open sample pdf");
        LoadedPdf {
            doc,
            source_kind: "local",
            resolved_location: format!("/tmp/{label}"),
            local_file_path: Some(format!("/tmp/{label}")),
        }
    }

    #[test]
    fn password_digest_distinguishes_none_empty_and_nonempty() {
        let d_none = hash_password(None);
        let d_empty = hash_password(Some(""));
        let d_secret = hash_password(Some("secret"));
        let d_other = hash_password(Some("other"));
        assert_ne!(d_none, d_empty);
        assert_ne!(d_none, d_secret);
        assert_ne!(d_empty, d_secret);
        assert_ne!(d_secret, d_other);
        assert_eq!(d_secret, hash_password(Some("secret")));
    }

    #[test]
    fn only_documents_pass_the_gate() {
        assert!(require_document("a.pdf", b"%PDF-1.7\n").is_ok());
        assert!(require_document("notes.md", b"# Title").is_ok());
        assert!(require_document("data.json", b"%PDF-1.7\n").is_ok());
        for name in ["config.json", "id.toml", "run.sh", "log.txt", "rows.csv", ".env", "key"] {
            assert!(require_document(name, b"SECRET=1").is_err(), "{name}");
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        fs::write(&path, b"{}").unwrap();
        assert!(require_document_path(&path).is_err());
        let path = dir.path().join("notes.md");
        fs::write(&path, b"# Title").unwrap();
        assert!(require_document_path(&path).is_ok());
    }

    #[tokio::test]
    async fn lru_eviction_preserves_recently_accessed_entries() {
        let engine = PdfEngine::auto();
        let cache = OpenDocCache::new(6);

        let mut keys = Vec::new();
        for i in 0..6 {
            let key = SourceCacheKey::LocalFile {
                canonical_path: PathBuf::from(format!("/tmp/doc-{i}.pdf")),
                file_len: 100 + i as u64,
                modified: None,
                password_digest: hash_password(None),
            };
            let loaded = make_loaded(&engine, &format!("doc-{i}.pdf"));
            cache.insert_with_source_key(key.clone(), loaded).await;
            keys.push(key);
        }
        assert_eq!(cache.len().await, 6);

        // Touch entry 0 so entry 1 becomes least-recently-used
        assert!(cache.get_by_source_key(&keys[0]).await.is_some());

        // Insert 7th entry -> should evict entry 1, NOT entry 0
        let key6 = SourceCacheKey::LocalFile {
            canonical_path: PathBuf::from("/tmp/doc-6.pdf"),
            file_len: 106,
            modified: None,
            password_digest: hash_password(None),
        };
        cache
            .insert_with_source_key(key6.clone(), make_loaded(&engine, "doc-6.pdf"))
            .await;
        assert_eq!(cache.len().await, 6);

        assert!(cache.get_by_source_key(&keys[0]).await.is_some());
        assert!(cache.get_by_source_key(&keys[1]).await.is_none());
        assert!(cache.get_by_source_key(&key6).await.is_some());
    }

    #[tokio::test]
    async fn remote_url_entries_expire_after_ttl() {
        let engine = PdfEngine::auto();
        let cache = OpenDocCache::with_remote_ttl(6, Duration::from_millis(40));
        let key = SourceCacheKey::RemoteUrl {
            normalized_url: "https://example.com/test.pdf".to_string(),
            password_digest: hash_password(None),
        };
        cache
            .insert_with_source_key(key.clone(), make_loaded(&engine, "remote.pdf"))
            .await;

        assert!(cache.get_by_source_key(&key).await.is_some());
        assert_eq!(cache.stats(), CacheStats { hits: 1, misses: 0 });

        tokio::time::sleep(Duration::from_millis(60)).await;

        assert!(cache.get_by_source_key(&key).await.is_none());
        assert_eq!(cache.stats(), CacheStats { hits: 1, misses: 1 });
        assert_eq!(cache.len().await, 0);
    }
}
