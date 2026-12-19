//! Secure PDF source loader (local file, SSRF-guarded remote HTTP/HTTPS URL,
//! Base64 bytes, and compile-time embedded sample PDF) plus a bounded FIFO cache
//! of open `YejianDocument` instances for low-latency MCP App UI calls.

use std::collections::VecDeque;
use std::fs;
use std::net::SocketAddr;
use std::path::Path;
use std::time::Duration;

use base64::Engine as _;
use futures::StreamExt as _;
use reqwest::redirect::Policy;
use tokio::sync::RwLock;
use uuid::Uuid;
use yejian_core::{
    MAX_REMOTE_REDIRECTS, PdfEngine, ValidatedRemoteUrl, YejianDocument, YejianError,
    resolve_safe_local_path, validate_pdf_magic_header, validate_redirect_hop,
    validate_remote_pdf_url,
};

use crate::assets::{EMBEDDED_SAMPLE_PDF, SAMPLE_PDF_FILE_NAME};
use crate::config::ServerConfig;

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

/// Bounded FIFO cache (max 6 open documents) keyed by UUID `doc_id`.
pub struct OpenDocCache {
    entries: RwLock<VecDeque<(String, LoadedPdf)>>,
    capacity: usize,
}

impl OpenDocCache {
    pub fn new(capacity: usize) -> Self {
        Self {
            entries: RwLock::new(VecDeque::with_capacity(capacity)),
            capacity: capacity.max(1),
        }
    }

    pub async fn get(&self, doc_id: &str) -> Option<LoadedPdf> {
        let guard = self.entries.read().await;
        guard
            .iter()
            .find(|(id, _)| id == doc_id)
            .map(|(_, loaded)| loaded.clone())
    }

    pub async fn insert_or_reuse(&self, loaded: LoadedPdf) -> String {
        let mut guard = self.entries.write().await;
        for (id, existing) in guard.iter() {
            if existing.doc.doc_key() == loaded.doc.doc_key()
                && existing.resolved_location == loaded.resolved_location
            {
                return id.clone();
            }
        }
        while guard.len() >= self.capacity {
            guard.pop_front();
        }
        let doc_id = Uuid::new_v4().to_string();
        guard.push_back((doc_id.clone(), loaded));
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

/// Load a PDF from cache (`doc_id`) or from exactly one of `file_path`, `pdf_url`, `pdf_base64`, `use_sample`.
pub async fn load_pdf_source(
    args: &PdfSourceArgs,
    config: &ServerConfig,
    engine: &PdfEngine,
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

    let password = args.password.as_deref();

    // 1. Local file path (symlink-safe YEJIAN_ALLOWED_DIRS containment)
    if has_path {
        let raw_path = args.file_path.as_deref().unwrap_or_default();
        let safe_path = resolve_safe_local_path(raw_path, &config.allowed_dirs)?;
        let meta = fs::metadata(&safe_path)?;
        if !meta.is_file() {
            return Err(YejianError::InvalidPath(format!(
                "Path is not a regular file: {}",
                safe_path.display()
            )));
        }
        if meta.len() as usize > config.max_pdf_bytes {
            return Err(YejianError::InvalidPdf(format!(
                "PDF exceeds maximum allowed size ({} > {} bytes)",
                meta.len(),
                config.max_pdf_bytes
            )));
        }
        let bytes = fs::read(&safe_path)?;
        validate_pdf_magic_header(&bytes)?;
        let file_name = safe_path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "document.pdf".to_string());
        let doc = engine.open_bytes(bytes, file_name, password)?;
        let resolved_str = safe_path.display().to_string();
        return Ok(LoadedPdf {
            doc,
            source_kind: "local",
            resolved_location: resolved_str.clone(),
            local_file_path: Some(resolved_str),
        });
    }

    // 2. Embedded built-in sample PDF (works from ANY working directory)
    if has_sample {
        let bytes = EMBEDDED_SAMPLE_PDF.to_vec();
        validate_pdf_magic_header(&bytes)?;
        let doc = engine.open_bytes(bytes, SAMPLE_PDF_FILE_NAME, password)?;
        return Ok(LoadedPdf {
            doc,
            source_kind: "sample",
            resolved_location: format!("embedded://{SAMPLE_PDF_FILE_NAME}"),
            local_file_path: None,
        });
    }

    // 3. Base64-encoded PDF bytes
    if has_b64 {
        let raw_b64 = args.pdf_base64.as_deref().unwrap_or_default().trim();
        let stripped = raw_b64
            .split_once("base64,")
            .map(|(_, rest)| rest)
            .unwrap_or(raw_b64);
        let cleaned: String = stripped
            .chars()
            .filter(|c| !c.is_ascii_whitespace())
            .collect();
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(cleaned.as_bytes())
            .map_err(|e| YejianError::InvalidPdf(format!("Invalid base64 PDF payload: {e}")))?;
        if bytes.len() > config.max_pdf_bytes {
            return Err(YejianError::InvalidPdf(format!(
                "Base64 PDF exceeds maximum allowed size ({} > {} bytes)",
                bytes.len(),
                config.max_pdf_bytes
            )));
        }
        validate_pdf_magic_header(&bytes)?;
        let safe_name = args
            .file_name
            .as_deref()
            .and_then(|s| Path::new(s.trim()).file_name())
            .map(|s| s.to_string_lossy().into_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "uploaded.pdf".to_string());
        let doc = engine.open_bytes(bytes, safe_name, password)?;
        let resolved_location = format!("base64://{}", doc.doc_key());
        return Ok(LoadedPdf {
            doc,
            source_kind: "base64",
            resolved_location,
            local_file_path: None,
        });
    }

    // 4. Remote HTTP/HTTPS URL with full SSRF + redirect + streaming byte limit guard
    let raw_url = args.pdf_url.as_deref().unwrap_or_default().trim();
    if !config.allow_remote_url {
        return Err(YejianError::SsrfBlocked {
            url: raw_url.to_string(),
            reason: "Remote PDF URLs are disabled by YEJIAN_ALLOW_REMOTE_URL=false".to_string(),
        });
    }

    let (bytes, final_url) =
        fetch_remote_pdf(raw_url, config.allow_private_urls, config.max_pdf_bytes).await?;
    validate_pdf_magic_header(&bytes)?;

    let file_name = url::Url::parse(&final_url)
        .ok()
        .and_then(|u| {
            u.path_segments()
                .and_then(|mut segs| segs.next_back())
                .map(ToString::to_string)
        })
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "remote.pdf".to_string());

    let doc = engine.open_bytes(bytes, file_name, password)?;
    Ok(LoadedPdf {
        doc,
        source_kind: "remote",
        resolved_location: final_url,
        local_file_path: None,
    })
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

async fn fetch_remote_pdf(
    raw_url: &str,
    allow_private_urls: bool,
    max_pdf_bytes: usize,
) -> std::result::Result<(Vec<u8>, String), YejianError> {
    let initial = validate_remote_pdf_url(raw_url, allow_private_urls)?;
    fetch_validated_remote_pdf(
        initial,
        allow_private_urls,
        max_pdf_bytes,
        |current, location, hop| validate_redirect_hop(current, location, hop, allow_private_urls),
    )
    .await
}

async fn fetch_validated_remote_pdf<F>(
    initial: ValidatedRemoteUrl,
    allow_private_urls: bool,
    max_pdf_bytes: usize,
    mut validate_next_hop: F,
) -> std::result::Result<(Vec<u8>, String), YejianError>
where
    F: FnMut(&url::Url, &str, usize) -> std::result::Result<ValidatedRemoteUrl, YejianError>,
{
    let mut current = initial;

    for hop in 0..=MAX_REMOTE_REDIRECTS {
        let client = build_remote_http_client(&current, allow_private_urls)?;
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
                })?;
            current = validate_next_hop(&current.url, location, hop)?;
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
            return Err(YejianError::InvalidPdf(format!(
                "Remote PDF exceeds maximum allowed size ({len} > {max_pdf_bytes} bytes)"
            )));
        }

        let mut buf = Vec::new();
        let mut stream = resp.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|e| YejianError::InvalidUrl {
                url: current.url.to_string(),
                reason: format!("Failed while streaming remote PDF: {e}"),
            })?;
            if buf.len().saturating_add(chunk.len()) > max_pdf_bytes {
                return Err(YejianError::InvalidPdf(format!(
                    "Remote PDF stream exceeded maximum allowed size ({max_pdf_bytes} bytes)"
                )));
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
}
