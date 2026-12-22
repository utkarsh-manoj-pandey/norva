// ============================================================================
// NORVA: Native Open-source Rust-based Virtual Access
// File: src/util.rs
// Description: Small, pure, security-critical helpers.
// ============================================================================

use std::path::{Path, PathBuf};
use url::Url;

/// Escapes text for use in HTML content and quoted attributes.
pub fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

/// Lower-cased (punycode) host of a URL.
pub fn host_of(url: &str) -> Option<String> {
    Url::parse(url).ok()?.host_str().map(str::to_lowercase)
}

pub fn is_web_url(url: &str) -> bool {
    url.starts_with("https://") || url.starts_with("http://")
}

/// A plain host name or address, safe to store in a comma-separated list.
pub fn is_host_name(host: &str) -> bool {
    !host.is_empty() && host.chars().all(|c| c.is_ascii_alphanumeric() || "-._[]:".contains(c))
}

/// `socks5://host:port` or an HTTP(S) proxy, with nothing else attached.
pub fn is_proxy_uri(proxy: &str) -> bool {
    Url::parse(proxy).is_ok_and(|u| {
        matches!(u.scheme(), "socks5" | "socks4" | "socks4a" | "http" | "https")
            && u.host_str().is_some_and(|h| !h.is_empty())
            && u.port_or_known_default().is_some()
            && matches!(u.path(), "" | "/")
            && u.query().is_none()
    })
}

/// Hosts that never leave this machine or LAN, or that have no TLS by design.
pub fn is_local_host(host: &str) -> bool {
    let h = host.trim_start_matches('[').trim_end_matches(']');
    if h == "localhost" || h.ends_with(".localhost") || h.ends_with(".local") || h == "::1" {
        return true;
    }
    h.parse::<std::net::Ipv4Addr>()
        .map(|ip| ip.is_loopback() || ip.is_private() || ip.is_link_local())
        .unwrap_or(false)
}

/// Whether a page may be handed camera, location or saved passwords.
pub fn is_secure_origin(url: &str) -> bool {
    match Url::parse(url) {
        Ok(u) if u.scheme() == "https" => true,
        Ok(u) if u.scheme() == "http" => u.host_str().is_some_and(|h| {
            h == "localhost" || h == "127.0.0.1" || h == "[::1]"
        }),
        _ => false,
    }
}

/// Turns a server-suggested name into a harmless file name: no directories,
/// no hidden files, no control or bidi-override characters.
pub fn safe_filename(suggested: &str) -> String {
    let base = suggested.rsplit(['/', '\\']).next().unwrap_or("");
    let cleaned: String = base
        .chars()
        .filter(|c| {
            !c.is_control()
                && !matches!(*c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        .collect();
    let cleaned = cleaned.trim().trim_start_matches('.').trim();
    if cleaned.is_empty() {
        return "download".to_string();
    }
    let chars: Vec<char> = cleaned.chars().collect();
    if chars.len() <= 120 {
        cleaned.to_string()
    } else {
        // Keep the end so the extension survives truncation.
        let head: String = chars[..80].iter().collect();
        let tail: String = chars[chars.len() - 39..].iter().collect();
        format!("{head}~{tail}")
    }
}

/// `dir/name`, or `dir/name (n).ext` so that nothing is ever overwritten.
pub fn unique_path(dir: &Path, name: &str) -> PathBuf {
    let first = dir.join(name);
    if !first.exists() {
        return first;
    }
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s, format!(".{e}")),
        _ => (name, String::new()),
    };
    (1..)
        .map(|n| dir.join(format!("{stem} ({n}){ext}")))
        .find(|p| !p.exists())
        .expect("unbounded range")
}

/// `1536` -> `1.5 KB`.
pub fn human_size(bytes: u64) -> String {
    match bytes {
        0..=1023 => format!("{bytes} B"),
        1024..=1_048_575 => format!("{:.1} KB", bytes as f64 / 1024.0),
        1_048_576..=1_073_741_823 => format!("{:.1} MB", bytes as f64 / 1_048_576.0),
        _ => format!("{:.2} GB", bytes as f64 / 1_073_741_824.0),
    }
}

/// Shows a stored UTC timestamp in the user's time zone.
pub fn local_time(rfc3339: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(rfc3339)
        .map(|t| t.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_default()
}
