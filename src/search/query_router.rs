// ============================================================================
// NORVA: Native Open-source Rust-based Virtual Access
// File: src/search/query_router.rs
// Description: Omnibox input parser, Bang command dispatcher & search query routing.
// ============================================================================

use crate::db::settings_db::SettingsDatabase;
use std::sync::Arc;

/// Destination resolved from omnibox input.
///
/// I have written this enum to cleanly classify parsed address bar intentions:
/// - `DirectUrl`: The user provided an explicit URL or valid domain destination.
/// - `Search`: The user submitted a query or bang shortcut to be executed via a search engine.
/// - `InternalPage`: The user navigated to a native `norva://` subsystem view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolvedTarget {
    DirectUrl(String),
    Search {
        engine_name: String,
        query: String,
        target_url: String,
    },
    InternalPage(String),
}

impl ResolvedTarget {
    /// Extracts the resolved destination as a navigable URL string.
    pub fn to_url(&self) -> String {
        match self {
            ResolvedTarget::DirectUrl(u) => u.clone(),
            ResolvedTarget::Search { target_url, .. } => target_url.clone(),
            ResolvedTarget::InternalPage(p) => p.clone(),
        }
    }

    /// Consumes the target and returns the destination URL string.
    pub fn into_url(self) -> String {
        match self {
            ResolvedTarget::DirectUrl(u) => u,
            ResolvedTarget::Search { target_url, .. } => target_url,
            ResolvedTarget::InternalPage(p) => p,
        }
    }
}

/// Query Router for the NORVA Omnibox.
///
/// I have upgraded this router because the browser address bar is the most frequent
/// point of human-computer interaction. A smart, privacy-centric omnibox must
/// effortlessly differentiate between direct domain visits, internal system panels
/// (like `norva://shields`), bang shortcuts (`!ahmia hidden services`, `!gh repo`),
/// and standard queries, without leaking typing telemetry to external networks.
#[derive(Clone)]
pub struct QueryRouter {
    settings_db: Arc<SettingsDatabase>,
}

impl QueryRouter {
    /// Creates a new query router linked to the settings database.
    pub fn new(settings_db: Arc<SettingsDatabase>) -> Self {
        Self { settings_db }
    }

    /// Resolves raw omnibox text into an unambiguous navigation target.
    ///
    /// I have written this routing logic to inspect prefixes, bang hotkeys, and domain syntax:
    /// 1. If it starts with `norva://`, route to the internal page.
    /// 2. If it starts with a bang (e.g. `!ahmia`, `!g`, `!b`, `!ddg`, `!y`, `!gh`, `!w`), route to that engine.
    /// 3. If it looks like a URL, domain, or IP address, add a scheme if missing and navigate.
    /// 4. Otherwise, execute a search using the user's default configured search engine.
    pub fn resolve(&self, input: &str) -> ResolvedTarget {
        let trimmed = input.trim();
        if trimmed.is_empty() {
            return ResolvedTarget::InternalPage("norva://newtab".to_string());
        }

        // 1. Internal NORVA pages
        if trimmed.starts_with("norva://") {
            return ResolvedTarget::InternalPage(trimmed.to_string());
        }

        // 2. Bang commands (e.g., "!g rust programming", "!ahmia hidden marketplace", "!b cloud", "!gh norva")
        if trimmed.starts_with('!') {
            let mut parts = trimmed.splitn(2, ' ');
            let bang = parts.next().unwrap_or("");
            let query = parts.next().unwrap_or("").trim();

            // Special alias "!onion" -> Ahmia
            let effective_bang = if bang.eq_ignore_ascii_case("!onion") {
                "!ahmia"
            } else {
                bang
            };

            if let Some(engine) = self.settings_db.get_engine_by_bang(effective_bang) {
                let target_url = if query.is_empty() {
                    // Navigate to engine homepage
                    engine.query_template.split('?').next().unwrap_or(&engine.query_template).to_string()
                } else {
                    crate::search::engine::expand_search_template(&engine.query_template, query)
                };

                return ResolvedTarget::Search {
                    engine_name: engine.name,
                    query: query.to_string(),
                    target_url,
                };
            }
        }

        // 3. Check if input is a valid URL or host
        if let Some(url) = as_url(trimmed) {
            return ResolvedTarget::DirectUrl(url);
        }

        // 4. Fallback to default configured search engine
        let default_engine = self.settings_db.get_default_engine();
        let target_url = crate::search::engine::expand_search_template(&default_engine.query_template, trimmed);

        ResolvedTarget::Search {
            engine_name: default_engine.name,
            query: trimmed.to_string(),
            target_url,
        }
    }
}

/// Turns input that names an address into a URL; `None` means "search for it".
///
/// Anything that looks local must never fall through to a search engine, which
/// would send the address of a private service to a third party.
fn as_url(input: &str) -> Option<String> {
    let lowered = input.to_ascii_lowercase();
    if lowered == "about:blank" {
        return Some(lowered);
    }
    if ["http://", "https://", "ftp://", "file://"].iter().any(|s| lowered.starts_with(s)) {
        return Some(input.to_string());
    }
    if input.contains(char::is_whitespace) {
        return None;
    }

    let end = input.find(['/', '?', '#']).unwrap_or(input.len());
    let (authority, rest) = input.split_at(end);
    // `name@host` is an email address far more often than a login URL.
    if authority.contains('@') {
        return None;
    }
    let (host, port) = match authority.rfind(':') {
        Some(at) if !authority[at..].contains(']') => (&authority[..at], Some(&authority[at + 1..])),
        _ => (authority, None),
    };
    if port.is_some_and(|p| p.parse::<u16>().is_err()) {
        return None;
    }

    let ipv6 = host
        .strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .is_some_and(|h| h.parse::<std::net::Ipv6Addr>().is_ok());
    let ipv4 = host.parse::<std::net::Ipv4Addr>().is_ok() && host.split('.').count() == 4;
    let labels: Vec<&str> = host.split('.').collect();
    let well_formed = !host.is_empty()
        && labels.iter().all(|l| !l.is_empty() && l.chars().all(|c| c.is_alphanumeric() || c == '-' || c == '_'));

    const COMMON_TLDS: &[&str] = &[
        "com", "org", "net", "io", "dev", "ai", "app", "edu", "gov", "co", "in", "uk", "de", "fr", "jp",
        "cn", "ru", "fi", "ca", "me", "xyz", "info", "onion", "tech", "cloud", "rs", "site", "online",
        "live", "local", "lan", "internal", "test",
    ];
    let tld = labels.last().copied().unwrap_or("").to_lowercase();
    let domain = well_formed
        && labels.len() > 1
        && (COMMON_TLDS.contains(&tld.as_str())
            // With a port or path, any alphabetic suffix reads as an address.
            || (tld.len() > 1 && tld.chars().all(char::is_alphabetic) && (port.is_some() || rest.starts_with('/'))));
    let localhost = host.eq_ignore_ascii_case("localhost");
    // Intranet names such as `printer:631/jobs` or `router:8080`.
    let intranet = well_formed && labels.len() == 1 && port.is_some() && host.chars().any(char::is_alphabetic)
        && rest.starts_with('/');

    if !(ipv6 || ipv4 || domain || localhost || intranet) {
        return None;
    }
    let local = ipv6 && host == "[::1]" || localhost || intranet || crate::util::is_local_host(host);
    Some(format!("{}://{input}", if local { "http" } else { "https" }))
}
