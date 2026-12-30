// ============================================================================
// NORVA: Native Open-source Rust-based Virtual Access
// File: src/privacy/filter_lists.rs
// Description: Parser, WebKit content-blocker compiler, local cache, and
//              hardened HTTPS updater for EasyList, EasyPrivacy, hosts, and
//              plain-domain filter lists.
// ============================================================================

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gtk::gio::prelude::InputStreamExt;
use gtk::gio;
use gtk::glib;
use serde_json::{Value, json};
use soup::prelude::*;
use url::Url;

use crate::db::shields_db::{BlockCategory, FilterListEntry};
use crate::util;

/// Maximum downloaded or imported filter list size (20 MB).
pub const MAX_LIST_BYTES: usize = 20 * 1024 * 1024;
/// Stay safely below WebKit's per-filter-list rule cap.
pub const MAX_RULES_PER_FILTER: usize = 40_000;
/// Maximum rules kept from any single list so memory and compile time stay bounded.
const MAX_RULES_PER_LIST: usize = 120_000;
/// Maximum selectors batched into a single global `css-display-none` rule.
const COSMETIC_BATCH_SIZE: usize = 200;
/// Maximum redirects followed when fetching a subscription.
const MAX_REDIRECTS: u8 = 5;
const READ_CHUNK_SIZE: usize = 64 * 1024;

/// Parsed contents of a filter list file.
#[derive(Debug, Default, Clone)]
pub struct ParsedList {
    pub network_rules: Vec<Value>,
    pub exception_rules: Vec<Value>,
    pub global_cosmetic: Vec<String>,
    pub domain_cosmetic: Vec<(Vec<String>, String)>,
    pub domains: Vec<String>,
    pub total_rules: usize,
}

/// Fast in-memory host matcher used for Rust-side subresource classification
/// without serializing tens of thousands of domains into page scripts.
#[derive(Debug, Default)]
pub struct DomainMatcher {
    domains: HashMap<String, BlockCategory>,
    allows: HashSet<String>,
}

impl DomainMatcher {
    pub fn new(allows: impl IntoIterator<Item = String>) -> Self {
        Self {
            domains: HashMap::new(),
            allows: allows.into_iter().map(|d| d.to_ascii_lowercase()).collect(),
        }
    }

    pub fn insert(&mut self, domain: &str, category: BlockCategory) {
        self.domains.entry(domain.to_ascii_lowercase()).or_insert(category);
    }

    pub fn is_allowed(&self, host: &str) -> bool {
        let host = host.to_ascii_lowercase();
        let mut current = host.as_str();
        loop {
            if self.allows.contains(current) {
                return true;
            }
            match current.split_once('.') {
                Some((_, rest)) => current = rest,
                None => return false,
            }
        }
    }

    /// Returns the category matching `host` or any parent domain, unless allowlisted.
    pub fn category_of(&self, host: &str) -> Option<BlockCategory> {
        let host = host.to_ascii_lowercase();
        if self.is_allowed(&host) {
            return None;
        }
        let mut current = host.as_str();
        loop {
            if let Some(&category) = self.domains.get(current) {
                return Some(category);
            }
            current = current.split_once('.')?.1;
        }
    }

    pub fn len(&self) -> usize {
        self.domains.len()
    }

    pub fn is_empty(&self) -> bool {
        self.domains.is_empty()
    }
}

/// Returns the subdirectory holding cached raw filter list files.
pub fn lists_dir(filter_dir: &Path) -> PathBuf {
    filter_dir.join("lists")
}

/// Ensures the filter list cache directory exists and is user-private.
pub fn ensure_lists_dir(filter_dir: &Path) -> PathBuf {
    let dir = lists_dir(filter_dir);
    let _ = fs::create_dir_all(&dir);
    let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700));
    dir
}

/// Validates a list identifier so it is safe to use as a filename stem.
pub fn is_valid_list_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
}

/// Path to the cached raw text file for a list ID, if the ID is safe.
pub fn list_path(filter_dir: &Path, id: &str) -> Option<PathBuf> {
    is_valid_list_id(id).then(|| lists_dir(filter_dir).join(format!("{id}.txt")))
}

/// Derives a safe unique ID for a user-supplied subscription or import name.
pub fn slug_id(name: &str) -> String {
    let slug: String = name
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let trimmed = slug.trim_matches('-');
    let base = if trimmed.is_empty() { "list" } else { trimmed };
    let short: String = base.chars().take(28).collect();
    let suffix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() % 1_000_000);
    format!("custom-{short}-{suffix}")
}

/// Validates a remote subscription URL: HTTPS only, no credentials, no local/LAN hosts.
pub fn is_valid_subscription_url(raw: &str) -> bool {
    let Ok(url) = Url::parse(raw.trim()) else {
        return false;
    };
    if url.scheme() != "https" {
        return false;
    }
    if !url.username().is_empty() || url.password().is_some() {
        return false;
    }
    url.host_str().is_some_and(|h| !h.is_empty() && !util::is_local_host(h))
}

/// Escapes regex metacharacters for WebKit's content-blocker regex dialect.
pub(crate) fn regex_escape(s: &str) -> String {
    s.chars()
        .flat_map(|c| {
            let special = "\\.+*?()|[]{}^$".contains(c);
            special.then_some('\\').into_iter().chain([c])
        })
        .collect()
}

/// Returns a clean lowercase ASCII domain suitable for WebKit rules, if valid.
pub fn normalize_domain(raw: &str) -> Option<String> {
    let d = raw.trim().trim_start_matches("*.").trim_end_matches('.').to_ascii_lowercase();
    if d.len() < 3 || d.len() > 253 || !d.contains('.') || d.starts_with('.') || d.contains("..") {
        return None;
    }
    if matches!(
        d.as_str(),
        "localhost" | "localhost.localdomain" | "local" | "broadcasthost" | "0.0.0.0" | "127.0.0.1"
    ) {
        return None;
    }
    let valid = d.split('.').all(|label| {
        !label.is_empty()
            && label.len() <= 63
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    });
    // Reject bare IPv4 addresses in domain lists.
    if !valid || d.parse::<std::net::Ipv4Addr>().is_ok() {
        return None;
    }
    Some(d)
}

/// Builds a WebKit content-blocker regex matching `domain` and its subdomains.
pub(crate) fn domain_regex(domain: &str) -> String {
    format!("^[a-z]+://([^/]*\\.)?{}[:/]", regex_escape(domain))
}

/// Parses a single EasyList/EasyPrivacy/AdGuard/hosts/plain-domain filter list.
///
/// Unsupported procedural rules (`#+js`, `#?#`, `:has-text`, mixed domain
/// triggers, non-ASCII regexes) are skipped cleanly so WebKit never rejects
/// the compiled filter store.
pub fn parse(content: &str, include_cosmetic: bool) -> ParsedList {
    let mut out = ParsedList::default();
    let mut seen_domains = HashSet::new();
    let mut seen_rules = HashSet::new();
    let mut seen_cosmetic = HashSet::new();

    for raw_line in content.lines() {
        if out.total_rules >= MAX_RULES_PER_LIST {
            break;
        }
        let line = raw_line.trim();
        if line.is_empty()
            || line.starts_with('!')
            || line.starts_with('[')
            || (line.starts_with('#') && !line.starts_with("##"))
        {
            continue;
        }

        // Cosmetic rules (element hiding) — skip exceptions (`#@#`), extended (`#?#`), scriptlets (`#+js`), HTML (`##^`).
        if let Some(pos) = line.find("##") {
            if !include_cosmetic || line.contains("#@#") || line.contains("#?#") || line.contains("#+js") {
                continue;
            }
            let (domains_part, selector) = line.split_at(pos);
            let selector = selector[2..].trim();
            if selector.starts_with('^') || !is_safe_css_selector(selector) {
                continue;
            }
            if domains_part.is_empty() {
                if seen_cosmetic.insert(selector.to_string()) {
                    out.global_cosmetic.push(selector.to_string());
                    out.total_rules += 1;
                }
            } else {
                let mut pos_domains = Vec::new();
                let mut neg_domains = Vec::new();
                let mut ok = true;
                for d in domains_part.split(',') {
                    if let Some(stripped) = d.strip_prefix('~') {
                        match normalize_domain(stripped) {
                            Some(norm) => neg_domains.push(format!("*{norm}")),
                            None => ok = false,
                        }
                    } else if let Some(norm) = normalize_domain(d) {
                        pos_domains.push(format!("*{norm}"));
                    } else {
                        ok = false;
                    }
                }
                // WebKit cannot mix positive and negated domains on one rule.
                if ok && !(pos_domains.is_empty() && neg_domains.is_empty()) && !(!pos_domains.is_empty() && !neg_domains.is_empty()) {
                    let key = format!("{domains_part}##{selector}");
                    if seen_cosmetic.insert(key) {
                        if !pos_domains.is_empty() {
                            out.domain_cosmetic.push((pos_domains, selector.to_string()));
                        } else {
                            // Negated global cosmetic rule encoded with leading `~`.
                            out.domain_cosmetic.push((
                                neg_domains.into_iter().map(|d| format!("~{d}")).collect(),
                                selector.to_string(),
                            ));
                        }
                        out.total_rules += 1;
                    }
                }
            }
            continue;
        }
        if line.contains("#@#") || line.contains("#?#") || line.contains("#$#") || line.contains("#+js") {
            continue;
        }

        // Hosts-file entry: `0.0.0.0 ads.example.com` or `127.0.0.1 tracker.example.com`.
        if let Some(domain) = parse_hosts_line(line) {
            let key = format!("d:{domain}");
            if seen_rules.insert(key) {
                out.network_rules.push(json!({
                    "trigger": {
                        "url-filter": domain_regex(&domain),
                        "load-type": ["third-party"],
                    },
                    "action": { "type": "block" },
                }));
                if seen_domains.insert(domain.clone()) {
                    out.domains.push(domain);
                }
                out.total_rules += 1;
            }
            continue;
        }

        // Plain domain list entry: `tracker.example.com` or `*.tracker.example.com`.
        if !line.contains(['/', '$', '^', '*', '|', '@', ' ', '\t']) {
            if let Some(domain) = normalize_domain(line) {
                let key = format!("d:{domain}");
                if seen_rules.insert(key) {
                    out.network_rules.push(json!({
                        "trigger": {
                            "url-filter": domain_regex(&domain),
                            "load-type": ["third-party"],
                        },
                        "action": { "type": "block" },
                    }));
                    if seen_domains.insert(domain.clone()) {
                        out.domains.push(domain);
                    }
                    out.total_rules += 1;
                }
                continue;
            }
        }

        // ABP / EasyList / EasyPrivacy network rule (or `@@` exception rule).
        let (is_exception, body) = match line.strip_prefix("@@") {
            Some(rest) => (true, rest),
            None => (false, line),
        };
        let (pattern, options) = match body.split_once('$') {
            Some((p, o)) => (p, Some(o)),
            None => (body, None),
        };
        if let Some((rule, matched_domain)) = compile_network_rule(pattern, options, is_exception) {
            let dedup = rule.to_string();
            if seen_rules.insert(dedup) {
                if is_exception {
                    out.exception_rules.push(rule);
                } else {
                    if let Some(d) = matched_domain
                        && seen_domains.insert(d.clone())
                    {
                        out.domains.push(d);
                    }
                    out.network_rules.push(rule);
                }
                out.total_rules += 1;
            }
        }
    }

    out
}

fn parse_hosts_line(line: &str) -> Option<String> {
    let mut parts = line.split_whitespace();
    let ip = parts.next()?;
    if !matches!(ip, "0.0.0.0" | "127.0.0.1" | "::" | "::1") {
        return None;
    }
    let host = parts.next()?;
    let host = host.split('#').next()?;
    normalize_domain(host)
}

fn compile_network_rule(pattern: &str, options: Option<&str>, is_exception: bool) -> Option<(Value, Option<String>)> {
    if !pattern.is_ascii() || options.is_some_and(|o| !o.is_ascii()) {
        return None;
    }
    let mut load_type: Option<&'static str> = None;
    let mut resource_types: Vec<&'static str> = Vec::new();
    let mut if_domains: Vec<String> = Vec::new();
    let mut unless_domains: Vec<String> = Vec::new();
    let mut match_case = false;
    let mut whole_domain_only = false;

    if let Some(opts) = options {
        for raw_opt in opts.split(',') {
            let opt = raw_opt.trim().to_ascii_lowercase();
            if opt.is_empty() || opt == "important" || opt == "all" {
                continue;
            }
            if opt == "badfilter" || opt == "generichide" || opt == "elemhide" || opt == "genericblock" {
                return None;
            }
            if opt.starts_with("redirect")
                || opt.starts_with("removeparam")
                || opt.starts_with("csp")
                || opt.starts_with("rewrite")
                || opt.starts_with("denyallow")
                || opt.starts_with("header")
                || opt.starts_with("replace")
                || opt.starts_with("method")
                || opt.starts_with("to=")
            {
                return None;
            }
            match opt.as_str() {
                "third-party" | "3p" => load_type = Some("third-party"),
                "~third-party" | "first-party" | "1p" => load_type = Some("first-party"),
                "match-case" => match_case = true,
                "script" => push_unique(&mut resource_types, "script"),
                "image" => push_unique(&mut resource_types, "image"),
                "stylesheet" | "css" => push_unique(&mut resource_types, "style-sheet"),
                "font" => push_unique(&mut resource_types, "font"),
                "media" => push_unique(&mut resource_types, "media"),
                "xmlhttprequest" | "xhr" | "fetch" | "other" => push_unique(&mut resource_types, "raw"),
                "subdocument" => push_unique(&mut resource_types, "document"),
                "document" if is_exception => {
                    push_unique(&mut resource_types, "document");
                    whole_domain_only = true;
                }
                "ping" | "beacon" => push_unique(&mut resource_types, "ping"),
                "popup" => push_unique(&mut resource_types, "popup"),
                "object" | "websocket" | "webrtc" => return None,
                s if s.starts_with("domain=") => {
                    for entry in s[7..].split('|') {
                        if let Some(neg) = entry.strip_prefix('~') {
                            unless_domains.push(format!("*{}", normalize_domain(neg)?));
                        } else {
                            if_domains.push(format!("*{}", normalize_domain(entry)?));
                        }
                    }
                }
                // Ignore negated resource types (e.g. `~script`) when we'd otherwise over-block.
                s if s.starts_with('~') => return None,
                _ => return None,
            }
        }
    }

    // WebKit rejects triggers containing both `if-domain` and `unless-domain`.
    if !if_domains.is_empty() && !unless_domains.is_empty() {
        return None;
    }

    let (url_filter, pure_domain) = if let Some(rest) = pattern.strip_prefix("||") {
        let stripped = rest.strip_suffix('^').unwrap_or(rest);
        if let Some(domain) = normalize_domain(stripped) {
            (domain_regex(&domain), Some(domain))
        } else {
            // Host + path rule like `||example.com/ads/*`.
            let (host_part, tail) = match rest.find(['/', '^', '?']) {
                Some(idx) => (&rest[..idx], &rest[idx..]),
                None => (rest, ""),
            };
            let domain = normalize_domain(host_part)?;
            let tail_regex = abp_glob_to_regex(tail)?;
            (format!("^[a-z]+://([^/]*\\.)?{}{}", regex_escape(&domain), tail_regex), None)
        }
    } else if pattern.starts_with('|') || pattern.starts_with('/') {
        // Skip raw regex literals (`/foo/`) and unsupported scheme-anchored forms.
        return None;
    } else if pattern.len() >= 6 && (pattern.contains('*') || pattern.contains('^')) {
        let regex = abp_glob_to_regex(pattern)?;
        if regex.len() < 6 || regex == ".*" {
            return None;
        }
        (regex, None)
    } else {
        return None;
    };

    if url_filter.len() > 220 {
        return None;
    }

    let mut trigger = serde_json::Map::new();
    trigger.insert("url-filter".into(), Value::String(url_filter));
    if match_case {
        trigger.insert("url-filter-is-case-sensitive".into(), Value::Bool(true));
    }
    if let Some(lt) = load_type {
        trigger.insert("load-type".into(), json!([lt]));
    }
    if !resource_types.is_empty() {
        trigger.insert("resource-type".into(), json!(resource_types));
    }
    if whole_domain_only && is_exception {
        if let Some(d) = &pure_domain {
            // `@@||example.com^$document` exempts the page itself and its subresources.
            return Some((
                json!({
                    "trigger": {
                        "url-filter": ".*",
                        "if-domain": [format!("*{d}")],
                    },
                    "action": { "type": "ignore-previous-rules" },
                }),
                None,
            ));
        }
    }
    if !if_domains.is_empty() {
        trigger.insert("if-domain".into(), json!(if_domains));
    } else if !unless_domains.is_empty() {
        trigger.insert("unless-domain".into(), json!(unless_domains));
    }

    let action_type = if is_exception { "ignore-previous-rules" } else { "block" };
    // Only record pure unconditioned domain blocks in the fast Rust DomainMatcher.
    let matcher_domain = if !is_exception
        && if_domains.is_empty()
        && unless_domains.is_empty()
        && resource_types.is_empty()
    {
        pure_domain
    } else {
        None
    };

    Some((
        json!({
            "trigger": Value::Object(trigger),
            "action": { "type": action_type },
        }),
        matcher_domain,
    ))
}

fn push_unique(list: &mut Vec<&'static str>, item: &'static str) {
    if !list.contains(&item) {
        list.push(item);
    }
}

/// Converts a simple ABP wildcard/separator pattern into a WebKit-safe ASCII regex.
/// Returns `None` if it contains characters unsupported by WebKit's subset.
fn abp_glob_to_regex(input: &str) -> Option<String> {
    let input = input.trim_end_matches('|');
    if !input.is_ascii() {
        return None;
    }
    let mut out = String::with_capacity(input.len() * 2);
    for c in input.chars() {
        match c {
            '*' => out.push_str(".*"),
            '^' => out.push_str("[:/?#]"),
            '\\' | '.' | '+' | '?' | '(' | ')' | '[' | ']' | '{' | '}' | '$' | '|' => {
                // Reject `|` alternation inside raw patterns and `{}` quantifiers.
                if matches!(c, '|' | '{' | '}') {
                    return None;
                }
                out.push('\\');
                out.push(c);
            }
            c if c.is_ascii_graphic() => out.push(c),
            _ => return None,
        }
    }
    Some(out)
}

/// Checks whether a CSS selector is safe to pass to WebKit `css-display-none`.
fn is_safe_css_selector(selector: &str) -> bool {
    if selector.is_empty() || selector.len() > 240 || !selector.is_ascii() {
        return false;
    }
    let lower = selector.to_ascii_lowercase();
    for forbidden in [
        ":-abp-", ":has-text", ":has(", ":xpath", ":upward", ":remove", ":style",
        ":matches-css", ":matches-path", ":matches-attr", ":watch-attr", ":min-text-length",
        ":nth-ancestor", ":others", "{", "}", "/*", "*/", "<<", "::",
    ] {
        if lower.contains(forbidden) {
            return false;
        }
    }
    if selector.starts_with(',') || selector.ends_with(',') || selector.contains(",,") {
        return false;
    }
    let (mut parens, mut brackets) = (0i32, 0i32);
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for c in selector.chars() {
        if escaped {
            escaped = false;
            continue;
        }
        if let Some(q) = quote {
            if c == '\\' {
                escaped = true;
            } else if c == q {
                quote = None;
            }
            continue;
        }
        match c {
            '\\' => escaped = true,
            '"' | '\'' => quote = Some(c),
            '(' => parens += 1,
            ')' => {
                parens -= 1;
                if parens < 0 {
                    return false;
                }
            }
            '[' => brackets += 1,
            ']' => {
                brackets -= 1;
                if brackets < 0 {
                    return false;
                }
            }
            _ => {}
        }
    }
    quote.is_none() && parens == 0 && brackets == 0 && !escaped
}

/// Turns a parsed list's cosmetic selectors into WebKit `css-display-none` rules.
pub fn cosmetic_rules(global: &[String], scoped: &[(Vec<String>, String)]) -> Vec<Value> {
    let mut rules = Vec::new();
    for chunk in global.chunks(COSMETIC_BATCH_SIZE) {
        rules.push(json!({
            "trigger": { "url-filter": ".*" },
            "action": { "type": "css-display-none", "selector": chunk.join(", ") },
        }));
    }
    for (domains, selector) in scoped {
        let negated = domains.iter().all(|d| d.starts_with('~'));
        if negated {
            let clean: Vec<String> = domains.iter().map(|d| d[1..].to_string()).collect();
            rules.push(json!({
                "trigger": { "url-filter": ".*", "unless-domain": clean },
                "action": { "type": "css-display-none", "selector": selector },
            }));
        } else {
            rules.push(json!({
                "trigger": { "url-filter": ".*", "if-domain": domains },
                "action": { "type": "css-display-none", "selector": selector },
            }));
        }
    }
    rules
}

/// Splits `rules` into WebKit-sized JSON documents, appending `tail` (exceptions,
/// custom blocks/allows, and `shields_off` overrides) to the end of EVERY chunk.
///
/// WebKit evaluates `ignore-previous-rules` only within the same compiled filter
/// object, so overrides must live in every chunk.
pub fn pack_chunks(rules: Vec<Value>, tail: &[Value]) -> Vec<String> {
    if rules.is_empty() {
        return Vec::new();
    }
    let room = MAX_RULES_PER_FILTER.saturating_sub(tail.len()).max(1);
    rules
        .chunks(room)
        .map(|slice| {
            let mut batch = Vec::with_capacity(slice.len() + tail.len());
            batch.extend_from_slice(slice);
            batch.extend_from_slice(tail);
            Value::Array(batch).to_string()
        })
        .collect()
}

/// Reads and parses a cached raw filter list file from disk.
pub fn load_cached(filter_dir: &Path, entry: &FilterListEntry, include_cosmetic: bool) -> Option<ParsedList> {
    let path = list_path(filter_dir, &entry.id)?;
    let meta = fs::metadata(&path).ok()?;
    if meta.len() as usize > MAX_LIST_BYTES {
        return None;
    }
    let content = fs::read_to_string(path).ok()?;
    Some(parse(&content, include_cosmetic))
}

/// Writes filter list text atomically with `0600` permissions.
pub fn write_cached(filter_dir: &Path, id: &str, content: &str) -> Result<PathBuf, String> {
    if !is_valid_list_id(id) {
        return Err("Invalid filter list identifier.".into());
    }
    let dir = ensure_lists_dir(filter_dir);
    let target = dir.join(format!("{id}.txt"));
    let tmp = dir.join(format!("{id}.txt.tmp"));
    fs::write(&tmp, content.as_bytes()).map_err(|e| e.to_string())?;
    let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
    fs::rename(&tmp, &target).map_err(|e| e.to_string())?;
    Ok(target)
}

/// Removes a cached filter list file from disk.
pub fn remove_cached(filter_dir: &Path, id: &str) {
    if let Some(path) = list_path(filter_dir, id) {
        let _ = fs::remove_file(path);
    }
}

/// Imports a local UTF-8 filter list file (up to 20 MB), parses it, and caches it.
pub fn import_local_file(filter_dir: &Path, id: &str, source: &Path) -> Result<usize, String> {
    let meta = fs::metadata(source).map_err(|e| e.to_string())?;
    if meta.len() as usize > MAX_LIST_BYTES {
        return Err("Filter list exceeds the 20 MB limit.".into());
    }
    let content = fs::read_to_string(source).map_err(|e| e.to_string())?;
    let parsed = parse(&content, true);
    if parsed.total_rules == 0 {
        return Err("No compatible filter rules found in that file.".into());
    }
    write_cached(filter_dir, id, &content)?;
    Ok(parsed.total_rules)
}

/// Result of a conditional HTTPS fetch.
pub enum FetchOutcome {
    Updated {
        body: String,
        etag: Option<String>,
        last_modified: Option<String>,
    },
    NotModified,
}

/// Fetches a filter list over HTTPS using `soup3` (respecting the configured proxy).
///
/// Follows redirects manually so a remote server can never downgrade from HTTPS
/// to HTTP or redirect to a local/private address.
pub fn fetch_list(
    url: &str,
    etag: Option<String>,
    last_modified: Option<String>,
    proxy: &str,
    done: impl FnOnce(Result<FetchOutcome, String>) + 'static,
) {
    if !is_valid_subscription_url(url) {
        return done(Err("Subscription URL must use public https://.".into()));
    }
    let session = soup::Session::new();
    session.set_timeout(30);
    session.set_user_agent("NORVA");
    if util::is_proxy_uri(proxy) {
        let resolver = gio::SimpleProxyResolver::new(Some(proxy), [] as [&str; 0]);
        session.set_proxy_resolver(Some(&resolver));
    }
    fetch_hop(session, url.to_string(), etag, last_modified, 0, done);
}

fn fetch_hop(
    session: soup::Session,
    url: String,
    etag: Option<String>,
    last_modified: Option<String>,
    hops: u8,
    done: impl FnOnce(Result<FetchOutcome, String>) + 'static,
) {
    if hops > MAX_REDIRECTS {
        return done(Err("Too many redirects.".into()));
    }
    if !is_valid_subscription_url(&url) {
        return done(Err("Redirect target refused (must be public https://).".into()));
    }
    let Ok(message) = soup::Message::new("GET", &url) else {
        return done(Err("Invalid subscription URL.".into()));
    };
    message.set_flags(soup::MessageFlags::NO_REDIRECT);
    if let Some(headers) = message.request_headers() {
        headers.append("Accept", "text/plain, */*;q=0.1");
        if let Some(ref tag) = etag {
            headers.append("If-None-Match", tag);
        } else if let Some(ref since) = last_modified {
            headers.append("If-Modified-Since", since);
        }
    }

    let msg_ref = message.clone();
    session.clone().send_async(
        &message,
        glib::Priority::DEFAULT,
        gio::Cancellable::NONE,
        move |result| {
            let stream = match result {
                Ok(s) => s,
                Err(err) => return done(Err(err.to_string())),
            };
            let status = msg_ref.status();
            let headers = msg_ref.response_headers();

            if matches!(
                status,
                soup::Status::MovedPermanently
                    | soup::Status::Found
                    | soup::Status::SeeOther
                    | soup::Status::TemporaryRedirect
                    | soup::Status::PermanentRedirect
            ) {
                let Some(loc) = headers.as_ref().and_then(|h| h.one("Location")) else {
                    return done(Err("Redirect response missing Location header.".into()));
                };
                let next = Url::parse(&url).and_then(|base| base.join(loc.as_str()));
                return match next {
                    Ok(target) => fetch_hop(session, target.to_string(), etag, last_modified, hops + 1, done),
                    Err(_) => done(Err("Invalid redirect URL.".into())),
                };
            }

            if status == soup::Status::NotModified {
                return done(Ok(FetchOutcome::NotModified));
            }
            if status != soup::Status::Ok {
                return done(Err(format!("Server returned HTTP {}.", msg_ref.status_code())));
            }
            if let Some(h) = &headers
                && h.content_length() > MAX_LIST_BYTES as i64
            {
                return done(Err("Filter list exceeds the 20 MB limit.".into()));
            }

            let new_etag = headers.as_ref().and_then(|h| h.one("ETag")).map(|v| v.to_string());
            let new_mod = headers
                .as_ref()
                .and_then(|h| h.one("Last-Modified"))
                .map(|v| v.to_string());

            let buf = Rc::new(RefCell::new(Vec::new()));
            let done = Rc::new(RefCell::new(Some(done)));
            read_loop(stream, buf, move |res| {
                if let Some(cb) = done.borrow_mut().take() {
                    cb(res.and_then(|bytes| {
                        let body = String::from_utf8(bytes)
                            .map_err(|_| "Filter list is not valid UTF-8.".to_string())?;
                        let trimmed = body.trim_start().to_ascii_lowercase();
                        if trimmed.starts_with("<!doctype html") || trimmed.starts_with("<html") {
                            return Err("Server returned HTML instead of a filter list.".into());
                        }
                        Ok(FetchOutcome::Updated {
                            body,
                            etag: new_etag.clone(),
                            last_modified: new_mod.clone(),
                        })
                    }));
                }
            });
        },
    );
}

fn read_loop(
    stream: gio::InputStream,
    buf: Rc<RefCell<Vec<u8>>>,
    done: impl Fn(Result<Vec<u8>, String>) + 'static,
) {
    let stream_next = stream.clone();
    stream.read_bytes_async(READ_CHUNK_SIZE, glib::Priority::DEFAULT, gio::Cancellable::NONE, move |res| {
        match res {
            Ok(bytes) if bytes.is_empty() => {
                let data = std::mem::take(&mut *buf.borrow_mut());
                done(Ok(data));
            }
            Ok(bytes) => {
                {
                    let mut out = buf.borrow_mut();
                    if out.len() + bytes.len() > MAX_LIST_BYTES {
                        return done(Err("Filter list exceeds the 20 MB limit.".into()));
                    }
                    out.extend_from_slice(&bytes);
                }
                read_loop(stream_next, buf, done);
            }
            Err(err) => done(Err(err.to_string())),
        }
    });
}
