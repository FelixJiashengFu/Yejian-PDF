//! Security guards: symlink-safe path containment, IPv4/IPv6/DNS/redirect SSRF
//! protection, `%PDF-` magic header checks, constant-time API key comparison,
//! hex color normalization, and atomic file persistence.

use std::fs;
use std::io::Write;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, ToSocketAddrs};
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use url::{Host, Url};
use uuid::Uuid;

use crate::error::{Result, YejianError};

/// Maximum number of HTTP redirects permitted when fetching a remote PDF.
pub const MAX_REMOTE_REDIRECTS: usize = 5;

/// Default maximum remote PDF download size (50 MiB).
pub const DEFAULT_MAX_PDF_BYTES: usize = 50 * 1024 * 1024;

/// RGB color triplet (`0..=255`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RgbColor {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl RgbColor {
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    pub const fn as_array(self) -> [u8; 3] {
        [self.r, self.g, self.b]
    }

    pub fn to_hex(self) -> String {
        format!("#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
    }

    /// Rec.601 sRGB luminance in `0.0..=1.0`.
    pub fn luma_rec601(self) -> f32 {
        (0.299 * f32::from(self.r) + 0.587 * f32::from(self.g) + 0.114 * f32::from(self.b)) / 255.0
    }
}

/// Normalized `#RRGGBB` uppercase color paired with its RGB channels.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NormalizedColor {
    pub hex: String,
    pub rgb: RgbColor,
}

/// Parse and normalize `#RGB`, `RGB`, `#RRGGBB`, or `RRGGBB` into uppercase `#RRGGBB` + RGB.
pub fn normalize_hex_color(input: &str) -> Result<NormalizedColor> {
    let cleaned = input.trim();
    let raw = cleaned.strip_prefix('#').unwrap_or(cleaned);

    let expanded = match raw.len() {
        3 if raw.bytes().all(|b| b.is_ascii_hexdigit()) => {
            let mut s = String::with_capacity(6);
            for ch in raw.chars() {
                let up = ch.to_ascii_uppercase();
                s.push(up);
                s.push(up);
            }
            s
        }
        6 if raw.bytes().all(|b| b.is_ascii_hexdigit()) => raw.to_ascii_uppercase(),
        _ => return Err(YejianError::InvalidColor(input.to_string())),
    };

    let r = u8::from_str_radix(&expanded[0..2], 16)
        .map_err(|_| YejianError::InvalidColor(input.to_string()))?;
    let g = u8::from_str_radix(&expanded[2..4], 16)
        .map_err(|_| YejianError::InvalidColor(input.to_string()))?;
    let b = u8::from_str_radix(&expanded[4..6], 16)
        .map_err(|_| YejianError::InvalidColor(input.to_string()))?;

    Ok(NormalizedColor {
        hex: format!("#{expanded}"),
        rgb: RgbColor::new(r, g, b),
    })
}

/// Parse `YEJIAN_ALLOWED_DIRS` environment variable (`[,:]` on POSIX, `[;,]` on Windows).
pub fn parse_allowed_dirs(raw: &str) -> Vec<PathBuf> {
    let split_fn = |c: char| -> bool {
        if cfg!(windows) {
            c == ';' || c == ','
        } else {
            c == ':' || c == ','
        }
    };
    raw.split(split_fn)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .collect()
}

/// Maximum symlink resolution hops permitted while canonicalizing a local path.
const MAX_SYMLINK_DEPTH: usize = 40;

/// Resolve an absolute path with symlink-aware canonicalization across existing and
/// dangling symlink components so symlinks cannot escape `allowed_dirs` even for
/// not-yet-created output paths.
pub(crate) fn canonicalize_deepest(path: &Path) -> Result<PathBuf> {
    canonicalize_deepest_inner(path, 0)
}

fn canonicalize_deepest_inner(path: &Path, depth: usize) -> Result<PathBuf> {
    if depth > MAX_SYMLINK_DEPTH {
        return Err(YejianError::InvalidPath(
            "Too many levels of symbolic links / 符号链接层级过多或存在循环".to_string(),
        ));
    }

    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()?.join(path)
    };

    if let Ok(real) = fs::canonicalize(&abs) {
        return Ok(real);
    }

    let components: Vec<Component<'_>> = abs.components().collect();
    let mut current = PathBuf::new();

    for (idx, comp) in components.iter().enumerate() {
        match comp {
            Component::Prefix(prefix) => current.push(prefix.as_os_str()),
            Component::RootDir => current.push(Component::RootDir),
            Component::CurDir => {}
            Component::ParentDir => {
                if matches!(current.components().next_back(), Some(Component::Normal(_))) {
                    current.pop();
                } else if !current.is_absolute() {
                    current.push(comp);
                }
            }
            Component::Normal(seg) => {
                let candidate = current.join(seg);
                match fs::symlink_metadata(&candidate) {
                    Ok(meta) if meta.file_type().is_symlink() => {
                        let target = fs::read_link(&candidate)?;
                        let mut next_path = if target.is_absolute() {
                            target
                        } else {
                            current.join(target)
                        };
                        for rem in &components[idx + 1..] {
                            next_path.push(rem);
                        }
                        return canonicalize_deepest_inner(&next_path, depth + 1);
                    }
                    Ok(_) => {
                        current = fs::canonicalize(&candidate).unwrap_or(candidate);
                    }
                    Err(_) => {
                        current = candidate;
                    }
                }
            }
        }
    }

    Ok(current)
}

pub(crate) fn ensure_path_inside_canonical_dir(
    path: &Path,
    canonical_base_dir: &Path,
) -> Result<PathBuf> {
    let resolved = canonicalize_deepest(path)?;
    if !is_path_inside_dir(&resolved, canonical_base_dir) {
        return Err(YejianError::PathDenied {
            path: path.display().to_string(),
        });
    }
    Ok(resolved)
}

fn is_path_inside_dir(target: &Path, base_dir: &Path) -> bool {
    if cfg!(windows) {
        let t = target.to_string_lossy().to_lowercase();
        let b = base_dir.to_string_lossy().to_lowercase();
        let b_trimmed = b.trim_end_matches(['\\', '/']);
        if t == b_trimmed {
            return true;
        }
        t.starts_with(b_trimmed)
            && matches!(t.as_bytes().get(b_trimmed.len()), Some(b'\\') | Some(b'/'))
    } else {
        target.starts_with(base_dir)
    }
}

/// Symlink-safe local path resolution and containment enforcement against `allowed_dirs`.
///
/// If `allowed_dirs` is empty, any valid local path is resolved and returned.
/// If `allowed_dirs` is non-empty, the resolved canonical path must lie inside at least one
/// canonicalized allowed directory (preventing `..` traversal and symlink escape).
pub fn resolve_safe_local_path(input_path: &str, allowed_dirs: &[PathBuf]) -> Result<PathBuf> {
    let trimmed = input_path.trim();
    if trimmed.is_empty() {
        return Err(YejianError::InvalidPath(
            "Local file path is required / 需要提供本地文件路径".to_string(),
        ));
    }
    if trimmed.contains('\0') {
        return Err(YejianError::InvalidPath(
            "Path must not contain NUL bytes / 路径不能包含空字符".to_string(),
        ));
    }

    let resolved = canonicalize_deepest(Path::new(trimmed))?;

    if !allowed_dirs.is_empty() {
        let mut allowed_canonical = Vec::with_capacity(allowed_dirs.len());
        for dir in allowed_dirs {
            if let Ok(c) = canonicalize_deepest(dir) {
                allowed_canonical.push(c);
            }
        }
        let permitted = allowed_canonical
            .iter()
            .any(|dir| is_path_inside_dir(&resolved, dir));
        if !permitted {
            return Err(YejianError::PathDenied {
                path: input_path.to_string(),
            });
        }
    }

    Ok(resolved)
}

/// Returns `true` if `ip` is private, loopback, link-local, CGNAT, multicast, or reserved.
pub fn is_private_ipv4(ip: Ipv4Addr) -> bool {
    let n = u32::from(ip);
    let in_range = |start: [u8; 4], end: [u8; 4]| {
        let s = u32::from_be_bytes(start);
        let e = u32::from_be_bytes(end);
        n >= s && n <= e
    };
    in_range([0, 0, 0, 0], [0, 255, 255, 255])             // 0.0.0.0/8
        || in_range([10, 0, 0, 0], [10, 255, 255, 255])    // 10.0.0.0/8
        || in_range([100, 64, 0, 0], [100, 127, 255, 255]) // 100.64.0.0/10 CGNAT
        || in_range([127, 0, 0, 0], [127, 255, 255, 255])  // 127.0.0.0/8 loopback
        || in_range([169, 254, 0, 0], [169, 254, 255, 255]) // 169.254.0.0/16 link-local / metadata
        || in_range([172, 16, 0, 0], [172, 31, 255, 255])  // 172.16.0.0/12
        || in_range([192, 0, 0, 0], [192, 0, 0, 255])      // 192.0.0.0/24
        || in_range([192, 168, 0, 0], [192, 168, 255, 255]) // 192.168.0.0/16
        || in_range([198, 18, 0, 0], [198, 19, 255, 255])  // 198.18.0.0/15
        || in_range([224, 0, 0, 0], [255, 255, 255, 255]) // multicast / reserved
}

/// Returns `true` if `ip` is private, loopback, unspecified, link-local, site-local, ULA,
/// multicast, NAT64, 6to4, Teredo, documentation, benchmarking, discard-only, or
/// IPv4-mapped/IPv4-compatible private/reserved.
pub fn is_private_ipv6(ip: Ipv6Addr) -> bool {
    if ip.is_unspecified() || ip.is_loopback() || ip.is_multicast() {
        return true;
    }
    if let Some(v4) = ip.to_ipv4_mapped() {
        return is_private_ipv4(v4);
    }
    // Also catch legacy IPv4-compatible addresses (::x.y.z.w where top 96 bits are 0)
    if let Some(v4) = ip.to_ipv4() {
        return is_private_ipv4(v4);
    }
    let segs = ip.segments();
    let seg0 = segs[0];
    // Unique local fc00::/7
    if (seg0 & 0xfe00) == 0xfc00 {
        return true;
    }
    // Link-local fe80::/10
    if (seg0 & 0xffc0) == 0xfe80 {
        return true;
    }
    // Site-local (deprecated) fec0::/10
    if (seg0 & 0xffc0) == 0xfec0 {
        return true;
    }
    // Multicast ff00::/8
    if (seg0 & 0xff00) == 0xff00 {
        return true;
    }
    // NAT64 well-known prefix 64:ff9b::/96
    if segs[0] == 0x0064
        && segs[1] == 0xff9b
        && segs[2] == 0
        && segs[3] == 0
        && segs[4] == 0
        && segs[5] == 0
    {
        return true;
    }
    // NAT64 local-use prefix 64:ff9b:1::/48
    if segs[0] == 0x0064 && segs[1] == 0xff9b && segs[2] == 0x0001 {
        return true;
    }
    // 6to4 2002::/16
    if seg0 == 0x2002 {
        return true;
    }
    // Teredo 2001:0000::/32
    if seg0 == 0x2001 && segs[1] == 0x0000 {
        return true;
    }
    // Documentation 2001:db8::/32
    if seg0 == 0x2001 && segs[1] == 0x0db8 {
        return true;
    }
    // Benchmarking 2001:0002::/48
    if seg0 == 0x2001 && segs[1] == 0x0002 && segs[2] == 0x0000 {
        return true;
    }
    // Discard-only 100::/64
    if seg0 == 0x0100 && segs[1] == 0 && segs[2] == 0 && segs[3] == 0 {
        return true;
    }
    false
}

/// Returns `true` if `ip` belongs to any private, loopback, link-local, or reserved range.
pub fn is_private_or_reserved_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_private_ipv4(v4),
        IpAddr::V6(v6) => is_private_ipv6(v6),
    }
}

/// Parse an IP string (stripping any `%zone` suffix) and check if private/reserved.
/// Fails closed (returns `true`) for unparseable IP strings.
pub fn is_private_or_reserved_ip_str(raw: &str) -> bool {
    let cleaned = raw
        .trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .split('%')
        .next()
        .unwrap_or("");
    match cleaned.parse::<IpAddr>() {
        Ok(ip) => is_private_or_reserved_ip(ip),
        Err(_) => true,
    }
}

/// Result of validating a remote PDF URL against SSRF rules.
#[derive(Debug, Clone)]
pub struct ValidatedRemoteUrl {
    pub url: Url,
    pub hostname: String,
    pub resolved_ips: Vec<IpAddr>,
}

/// Validate a remote PDF URL against protocol, credential, loopback, private IP, and DNS SSRF rules.
pub fn validate_remote_pdf_url(
    raw_url: &str,
    allow_private_urls: bool,
) -> Result<ValidatedRemoteUrl> {
    let trimmed = raw_url.trim();
    let parsed = Url::parse(trimmed).map_err(|e| YejianError::InvalidUrl {
        url: raw_url.to_string(),
        reason: e.to_string(),
    })?;

    match parsed.scheme() {
        "http" | "https" => {}
        other => {
            return Err(YejianError::SsrfBlocked {
                url: raw_url.to_string(),
                reason: format!(
                    "Unsupported URL protocol \"{other}:\". Only http:// and https:// are allowed / 仅支持 http:// 与 https:// 链接"
                ),
            });
        }
    }

    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(YejianError::SsrfBlocked {
            url: raw_url.to_string(),
            reason:
                "URLs with embedded credentials are not allowed / 不允许在 URL 中包含用户名或密码"
                    .to_string(),
        });
    }

    let host = parsed.host().ok_or_else(|| YejianError::InvalidUrl {
        url: raw_url.to_string(),
        reason: "URL missing hostname".to_string(),
    })?;

    let hostname = match &host {
        Host::Domain(d) => d.to_string(),
        Host::Ipv4(v4) => v4.to_string(),
        Host::Ipv6(v6) => v6.to_string(),
    };

    let mut resolved_ips = Vec::new();

    if !allow_private_urls {
        let lower = hostname.trim_end_matches('.').to_ascii_lowercase();
        if lower == "localhost" || lower.ends_with(".localhost") {
            return Err(YejianError::SsrfBlocked {
                url: raw_url.to_string(),
                reason: format!(
                    "Blocked private/loopback host \"{hostname}\" / 出于安全限制，已拦截本地回环或内网地址"
                ),
            });
        }

        match host {
            Host::Ipv4(v4) => {
                if is_private_ipv4(v4) {
                    return Err(YejianError::SsrfBlocked {
                        url: raw_url.to_string(),
                        reason: format!(
                            "Blocked private/reserved IP \"{v4}\" / 出于安全限制，已拦截私网或保留 IP"
                        ),
                    });
                }
                resolved_ips.push(IpAddr::V4(v4));
            }
            Host::Ipv6(v6) => {
                if is_private_ipv6(v6) {
                    return Err(YejianError::SsrfBlocked {
                        url: raw_url.to_string(),
                        reason: format!(
                            "Blocked private/reserved IP \"{v6}\" / 出于安全限制，已拦截私网或保留 IP"
                        ),
                    });
                }
                resolved_ips.push(IpAddr::V6(v6));
            }
            Host::Domain(domain) => {
                let port = parsed.port_or_known_default().unwrap_or(443);
                let addrs =
                    (domain, port)
                        .to_socket_addrs()
                        .map_err(|e| YejianError::SsrfBlocked {
                            url: raw_url.to_string(),
                            reason: format!(
                                "Unable to resolve host \"{domain}\": {e} / 无法解析域名"
                            ),
                        })?;
                for addr in addrs {
                    let ip = addr.ip();
                    if is_private_or_reserved_ip(ip) {
                        return Err(YejianError::SsrfBlocked {
                            url: raw_url.to_string(),
                            reason: format!(
                                "Blocked URL resolving to private/reserved IP ({ip}) / 目标域名解析到了内网或保留 IP，已拦截"
                            ),
                        });
                    }
                    resolved_ips.push(ip);
                }
                if resolved_ips.is_empty() {
                    return Err(YejianError::SsrfBlocked {
                        url: raw_url.to_string(),
                        reason: format!("Unable to resolve host \"{domain}\" / 无法解析域名"),
                    });
                }
            }
        }
    }

    Ok(ValidatedRemoteUrl {
        url: parsed,
        hostname,
        resolved_ips,
    })
}

/// Validate a redirect hop against the redirect ceiling (`MAX_REMOTE_REDIRECTS = 5`) and SSRF rules.
pub fn validate_redirect_hop(
    current_url: &Url,
    location_header: &str,
    hop_index: usize,
    allow_private_urls: bool,
) -> Result<ValidatedRemoteUrl> {
    if hop_index >= MAX_REMOTE_REDIRECTS {
        return Err(YejianError::SsrfBlocked {
            url: location_header.to_string(),
            reason: format!("Too many redirects (max {MAX_REMOTE_REDIRECTS}) / 重定向次数过多"),
        });
    }
    let next_url =
        current_url
            .join(location_header.trim())
            .map_err(|e| YejianError::InvalidUrl {
                url: location_header.to_string(),
                reason: e.to_string(),
            })?;
    validate_remote_pdf_url(next_url.as_str(), allow_private_urls)
}

/// Verify `%PDF-` signature exists within the first 1024 bytes (per PDF spec).
pub fn validate_pdf_magic_header(bytes: &[u8]) -> Result<()> {
    const MAGIC: &[u8] = b"%PDF-";
    let search_len = bytes.len().min(1024);
    let found = bytes[..search_len].windows(MAGIC.len()).any(|w| w == MAGIC);
    if !found {
        return Err(YejianError::InvalidPdf(
            "Missing %PDF- header within first 1024 bytes / 文件不是有效的 PDF（缺少 %PDF- 文件头）"
                .to_string(),
        ));
    }
    Ok(())
}

/// Constant-time byte-slice equality comparison (resistant to timing side-channels).
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    let len_eq = a.len() == b.len();
    let mut diff: u8 = if len_eq { 0 } else { 1 };
    let cmp_len = a.len().min(b.len());
    for i in 0..cmp_len {
        diff |= a[i] ^ b[i];
    }
    // Fold any trailing bytes of the longer slice to keep work proportional to max len
    if a.len() > cmp_len {
        for &byte in &a[cmp_len..] {
            diff |= std::hint::black_box(byte) ^ byte;
        }
    } else if b.len() > cmp_len {
        for &byte in &b[cmp_len..] {
            diff |= std::hint::black_box(byte) ^ byte;
        }
    }
    std::hint::black_box(diff) == 0 && len_eq
}

/// Constant-time UTF-8 string equality for Bearer / X-API-Key token checks.
pub fn timing_safe_equal_strings(a: &str, b: &str) -> bool {
    constant_time_eq(a.as_bytes(), b.as_bytes())
}

/// Atomically persist bytes to `path` via a same-directory temporary file + rename.
pub fn atomic_write_file(path: &Path, data: &[u8]) -> Result<()> {
    let parent = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    fs::create_dir_all(parent)?;

    let file_name = path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".to_string());
    let tmp_name = format!(
        ".{file_name}.tmp-{}-{}",
        std::process::id(),
        &Uuid::new_v4().simple().to_string()[..8]
    );
    let tmp_path = parent.join(tmp_name);

    let write_res = (|| -> std::io::Result<()> {
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)?;
        f.write_all(data)?;
        f.sync_all()?;
        Ok(())
    })();
    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(err.into());
    }

    if let Err(err) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err.into());
    }
    Ok(())
}

/// Validate and normalize an external PDF `/URI` link target against a strict scheme allowlist.
///
/// Only `http`, `https`, and `mailto` schemes are permitted. Any input containing ASCII/Unicode
/// control characters (including NUL, CR, LF, TAB) or failing `url::Url::parse` is rejected.
pub fn sanitize_pdf_link_uri(raw: &str) -> Option<String> {
    if raw.chars().any(char::is_control) {
        return None;
    }

    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    let parsed = Url::parse(trimmed).ok()?;
    match parsed.scheme() {
        "http" | "https" => Some(parsed.into()),
        "mailto" => {
            if parsed.path().trim().is_empty() && parsed.query().is_none() {
                return None;
            }
            Some(parsed.into())
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::sanitize_pdf_link_uri;

    #[test]
    fn sanitize_pdf_link_uri_allows_http_https_and_mailto() {
        assert_eq!(
            sanitize_pdf_link_uri("http://example.com/docs?q=1#top").as_deref(),
            Some("http://example.com/docs?q=1#top")
        );
        assert_eq!(
            sanitize_pdf_link_uri("https://example.com/path").as_deref(),
            Some("https://example.com/path")
        );
        assert_eq!(
            sanitize_pdf_link_uri("  https://example.com/padded  ").as_deref(),
            Some("https://example.com/padded")
        );
        assert_eq!(
            sanitize_pdf_link_uri("mailto:reader@example.com").as_deref(),
            Some("mailto:reader@example.com")
        );
        assert_eq!(
            sanitize_pdf_link_uri("mailto:reader@example.com?subject=Hello").as_deref(),
            Some("mailto:reader@example.com?subject=Hello")
        );
    }

    #[test]
    fn sanitize_pdf_link_uri_normalizes_case_insensitive_schemes() {
        assert_eq!(
            sanitize_pdf_link_uri("HTTP://Example.COM/page").as_deref(),
            Some("http://example.com/page")
        );
        assert_eq!(
            sanitize_pdf_link_uri("HTTPS://Example.COM/page").as_deref(),
            Some("https://example.com/page")
        );
        assert_eq!(
            sanitize_pdf_link_uri("MAILTO:user@example.com").as_deref(),
            Some("mailto:user@example.com")
        );
    }

    #[test]
    fn sanitize_pdf_link_uri_rejects_disallowed_schemes() {
        for blocked in [
            "file:///etc/passwd",
            "file://localhost/C:/Windows/System32/calc.exe",
            "smb://10.0.0.1/share/payload.exe",
            "javascript:alert(1)",
            "JAVASCRIPT:alert(1)",
            "data:text/html,<script>alert(1)</script>",
            "ftp://example.com/file.pdf",
            "ms-msdt:/id PCWDiagnostic",
            "vscode://file/etc/passwd",
            "tel:+1234567890",
            "custom-app://open?arg=1",
        ] {
            assert_eq!(
                sanitize_pdf_link_uri(blocked),
                None,
                "expected URI to be rejected: {blocked}"
            );
        }
    }

    #[test]
    fn sanitize_pdf_link_uri_rejects_control_chars_and_malformed_inputs() {
        for invalid in [
            "",
            "   ",
            "mailto:",
            "mailto:   ",
            "example.com",
            "/etc/passwd",
            "\\\\server\\share\\file.pdf",
            "C:\\Windows\\System32\\cmd.exe",
            "https://",
            "http://[invalid",
            "https://example.com\0/evil",
            "https://example.com/\r\nX-Injected: 1",
            " \n https://example.com ",
            "\thttps://example.com",
            "https://example.com/\x1fpath",
            "https://example.com/\x7fpath",
        ] {
            assert_eq!(
                sanitize_pdf_link_uri(invalid),
                None,
                "expected invalid URI to be rejected: {invalid:?}"
            );
        }
    }
}
