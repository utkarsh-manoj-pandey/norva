// ============================================================================
// NORVA: Native Open-source Rust-based Virtual Access
// File: src/privacy/adblocker.rs
// Description: Built-in baseline blocklists, tracking-parameter stripping,
//              custom rule enforcement, and WebKit content-blocker builder
//              combining built-in rules with updatable filter lists.
// ============================================================================

use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use url::Url;

use super::filter_lists::{self, CompactMatcher, DomainMatcher};
use crate::db::shields_db::{BlockCategory, FilterListEntry, ShieldsDatabase};

/// Bump whenever compiled bundle layout or parser semantics change so stale
/// manifests are rebuilt automatically.
const BUNDLE_FORMAT_VERSION: u32 = 2;
const MANIFEST_FILE: &str = "manifest.json";

/// Outcome of evaluating a destination URL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FilterAction {
    Allow,
    Block { category: BlockCategory, domain: String },
    SanitizeUrl(String),
}

/// Active shield toggles and per-site/custom rule inputs for rule compilation.
#[derive(Debug, Clone)]
pub struct ShieldConfig {
    pub adblock_enabled: bool,
    pub tracker_protection: bool,
    pub cosmetic_filtering: bool,
    pub shields_off: Vec<String>,
    pub custom_blocks: Vec<String>,
    pub custom_allows: Vec<String>,
}

const ADS: &[&str] = &[
    "doubleclick.net", "adservice.google.com", "pagead2.googlesyndication.com",
    "googletagservices.com", "googletagmanager.com", "adroll.com", "criteo.com", "criteo.net",
    "outbrain.com", "taboola.com", "media.net", "revcontent.com", "adnxs.com",
    "rubiconproject.com", "pubmatic.com", "casalemedia.com", "casale-media.com",
    "advertising.com", "bidswitch.net", "moatads.com", "smartadserver.com", "inmobi.com",
    "amazon-adsystem.com", "popcash.net", "popads.net", "propellerads.com", "mgid.com",
    "adcolony.com", "admob.com", "applifier.com", "ad-delivery.net", "adform.net",
    "adtechus.com", "yieldmo.com", "sharethrough.com", "teads.tv", "sovrn.com", "openx.net",
    "zemanta.com", "undertone.com", "tribalfusion.com", "googlesyndication.com",
    "googleadservices.com", "ads-twitter.com", "ads.tiktok.com", "gemini.yahoo.com",
];

const TRACKERS: &[&str] = &[
    "scorecardresearch.com", "quantserve.com", "analytics.google.com", "google-analytics.com",
    "stats.wp.com", "hotjar.com", "mouseflow.com", "crazyegg.com", "clarity.ms", "mixpanel.com",
    "segment.io", "segment.com", "amplitude.com", "heapanalytics.com", "fullstory.com",
    "logrocket.com", "inspectlet.com", "luckyorange.com", "mc.yandex.ru",
    "telemetry.mozilla.org", "telemetry.microsoft.com", "vortex.data.microsoft.com",
    "events.reddit.com", "pixel.facebook.com", "connect.facebook.net", "analytics.twitter.com",
    "snap.licdn.com", "tr.snapchat.com", "analytics.tiktok.com", "bat.bing.com",
    "yahoo-analytics.com", "nr-data.net", "newrelic.com", "browser-intake-datadoghq.com",
    "sentry.io", "branch.io", "appsflyer.com", "adjust.com", "kochava.com", "singular.net",
];

const FINGERPRINTERS: &[&str] = &[
    "fpjs.io", "fingerprint.com", "augur.io", "iovation.com", "threatmetrix.com",
    "perimeterx.com",
];

const MINERS: &[&str] = &[
    "coin-hive.com", "coinhive.com", "crypto-loot.com", "cryptoloot.pro", "monerominer.rocks",
    "webminepool.com", "minr.pw",
];

/// Click-tracking query parameters. Generic names that real sites rely on
/// (such as `tag` or `si`) are deliberately left alone.
const TRACKING_PARAMS: &[&str] = &[
    "utm_source", "utm_medium", "utm_campaign", "utm_term", "utm_content", "utm_id", "fbclid",
    "gclid", "gbraid", "wbraid", "msclkid", "twclid", "ttclid", "mc_eid", "_hsenc", "_hsmi",
    "zanpid", "igshid", "ref_src", "yclid", "sc_cid", "dclid", "ascsubtag", "s_kwcid",
    "irclickid", "ef_id", "mkevt", "mkcid",
];

/// High-confidence ad-network selectors (safe fallback even before EasyList is downloaded).
const COSMETIC: &str = ".adsbygoogle, [id^=\"google_ads_\"], [id^=\"div-gpt-ad\"], \
.taboola-placeholder, .outbrain-placeholder, [data-ad-client], [data-ad-slot], \
.yandex-rtb, .criteo-ad, .dfp-ad";

/// Matches `host` or any parent domain against the built-in baseline lists.
pub fn category_of(host: &str) -> Option<BlockCategory> {
    let lists = [
        (ADS, BlockCategory::Ad),
        (TRACKERS, BlockCategory::Tracker),
        (FINGERPRINTERS, BlockCategory::Fingerprinter),
        (MINERS, BlockCategory::Cryptominer),
    ];
    let mut current = host;
    loop {
        if let Some((_, category)) = lists.iter().find(|(list, _)| list.contains(&current)) {
            return Some(*category);
        }
        current = current.split_once('.')?.1;
    }
}

/// Every built-in blocked domain.
pub fn blocked_domains() -> impl Iterator<Item = &'static str> {
    [ADS, TRACKERS, FINGERPRINTERS, MINERS].into_iter().flatten().copied()
}

/// `url` without click-tracking parameters, if it carried any.
pub fn strip_tracking(url: &str) -> Option<String> {
    let mut parsed = Url::parse(url).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return None;
    }
    let query = parsed.query()?;
    // Work on the raw pairs so untouched parameters keep their exact encoding.
    let kept: Vec<&str> = query
        .split('&')
        .filter(|pair| !TRACKING_PARAMS.contains(&pair.split('=').next().unwrap_or("")))
        .collect();
    if kept.len() == query.split('&').count() {
        return None;
    }
    let rebuilt = kept.join("&");
    parsed.set_query((!rebuilt.is_empty()).then_some(rebuilt.as_str()));
    Some(parsed.to_string())
}

/// WebKit content rules for the built-in baseline list (used directly by tests
/// and as a standalone helper).
pub fn block_rules(allowed_sites: &[String]) -> String {
    let mut rules: Vec<Value> = blocked_domains()
        .map(|domain| {
            json!({
                "trigger": {
                    "url-filter": filter_lists::domain_regex(domain),
                    "load-type": ["third-party"],
                },
                "action": { "type": "block" },
            })
        })
        .collect();
    rules.push(json!({
        "trigger": { "url-filter": ".*" },
        "action": { "type": "css-display-none", "selector": COSMETIC },
    }));
    if !allowed_sites.is_empty() {
        let domains: Vec<String> = allowed_sites.iter().map(|s| format!("*{s}")).collect();
        rules.push(json!({
            "trigger": { "url-filter": ".*", "if-domain": domains },
            "action": { "type": "ignore-previous-rules" },
        }));
    }
    Value::Array(rules).to_string()
}

/// Builds modular WebKit content-blocker JSON chunks from the built-in baseline,
/// every enabled cached filter list, custom domain rules, and per-site exceptions,
/// plus a fast `DomainMatcher` for Rust-side block categorization.
pub fn build_filter_bundle(
    filter_dir: &Path,
    config: &ShieldConfig,
    lists: &[FilterListEntry],
) -> (Vec<(String, String)>, DomainMatcher) {
    let mut matcher = DomainMatcher::new(config.custom_allows.clone());

    let mut ad_rules: Vec<Value> = Vec::new();
    let mut tracker_rules: Vec<Value> = Vec::new();
    let mut annoyance_rules: Vec<Value> = Vec::new();
    let mut doc_exceptions: BTreeSet<String> = BTreeSet::new();
    let mut allow_domains: BTreeSet<String> = BTreeSet::new();
    let mut shared_exceptions: Vec<Value> = Vec::new();
    let mut seen_exceptions: HashSet<String> = HashSet::new();
    let mut global_cosmetic: Vec<String> = Vec::new();
    let mut scoped_cosmetic: Vec<(Vec<String>, String)> = Vec::new();
    let mut global_cosmetic_exceptions: Vec<String> = Vec::new();
    let mut domain_cosmetic_exceptions: Vec<(Vec<String>, String)> = Vec::new();

    if config.adblock_enabled {
        for &d in ADS {
            ad_rules.push(third_party_block(d));
            matcher.insert(d, BlockCategory::Ad);
        }
        for &d in MINERS {
            ad_rules.push(third_party_block(d));
            matcher.insert(d, BlockCategory::Cryptominer);
        }
    }

    if config.tracker_protection {
        for &d in TRACKERS {
            tracker_rules.push(third_party_block(d));
            matcher.insert(d, BlockCategory::Tracker);
        }
        for &d in FINGERPRINTERS {
            tracker_rules.push(third_party_block(d));
            matcher.insert(d, BlockCategory::Fingerprinter);
        }
    }

    let mut loaded_any_cosmetic = false;
    for entry in lists.iter().filter(|l| l.enabled) {
        let include = match entry.category.as_str() {
            "tracker" => config.tracker_protection,
            "annoyance" => config.cosmetic_filtering || config.adblock_enabled,
            _ => config.adblock_enabled,
        };
        if !include {
            continue;
        }
        let Some(parsed) = filter_lists::load_cached(filter_dir, entry, config.cosmetic_filtering) else {
            continue;
        };
        let cat = if entry.category == "tracker" {
            BlockCategory::Tracker
        } else {
            BlockCategory::Ad
        };
        for d in parsed.domains {
            matcher.insert(&d, cat);
        }
        for d in parsed.doc_exception_domains {
            matcher.insert_doc_allow(&d);
            doc_exceptions.insert(d);
        }
        for d in parsed.exception_domains {
            matcher.insert_list_allow(&d);
            allow_domains.insert(d);
        }
        for rule in parsed.exception_rules {
            let key = rule.to_string();
            if seen_exceptions.insert(key) {
                shared_exceptions.push(rule);
            }
        }
        if config.cosmetic_filtering {
            if !parsed.global_cosmetic.is_empty() || !parsed.domain_cosmetic.is_empty() {
                loaded_any_cosmetic = true;
                global_cosmetic.extend(parsed.global_cosmetic);
                scoped_cosmetic.extend(parsed.domain_cosmetic);
            }
            global_cosmetic_exceptions.extend(parsed.global_cosmetic_exceptions);
            domain_cosmetic_exceptions.extend(parsed.domain_cosmetic_exceptions);
        }
        match entry.category.as_str() {
            "tracker" => tracker_rules.extend(parsed.network_rules),
            "annoyance" => annoyance_rules.extend(parsed.network_rules),
            _ => ad_rules.extend(parsed.network_rules),
        }
    }

    for d in &config.custom_blocks {
        if let Some(norm) = filter_lists::normalize_domain(d) {
            matcher.insert_custom_block(&norm);
        }
    }
    for d in &config.shields_off {
        if let Some(norm) = filter_lists::normalize_domain(d) {
            matcher.insert_shields_off(&norm);
        }
    }

    // Build shared tail slices appended to EVERY compiled filter chunk so
    // WebKit's per-filter `ignore-previous-rules` holds across chunk boundaries.
    // Precedence inside every chunk:
    //   block rules < list `@@` exceptions < custom blocks < custom allows < shields_off
    let doc_exception_rules = filter_lists::compact_if_domain_ignore_rules(doc_exceptions);
    let mut list_tail: Vec<Value> = Vec::new();
    let mut dropped_exceptions = 0usize;
    let mut push_budgeted = |rule: Value| {
        if list_tail.len() < filter_lists::MAX_LIST_TAIL_RULES {
            list_tail.push(rule);
        } else {
            dropped_exceptions += 1;
        }
    };
    for rule in doc_exception_rules.iter().cloned() {
        push_budgeted(rule);
    }
    for d in &allow_domains {
        push_budgeted(json!({
            "trigger": { "url-filter": filter_lists::domain_regex(d) },
            "action": { "type": "ignore-previous-rules" },
        }));
    }
    for rule in shared_exceptions {
        push_budgeted(rule);
    }
    if dropped_exceptions > 0 {
        eprintln!(
            "norva: capped shared exception tail at {} rules ({dropped_exceptions} omitted)",
            filter_lists::MAX_LIST_TAIL_RULES
        );
    }

    let mut cosmetic_list_tail: Vec<Value> = doc_exception_rules;
    cosmetic_list_tail.truncate(filter_lists::MAX_LIST_TAIL_RULES);

    let mut user_override_tail: Vec<Value> = Vec::new();
    if !config.custom_allows.is_empty() {
        let patterns: Vec<String> = config
            .custom_allows
            .iter()
            .filter_map(|d| filter_lists::normalize_domain(d))
            .collect();
        for d in &patterns {
            // Allow requests to this domain itself, and disable filtering when visiting it.
            user_override_tail.push(json!({
                "trigger": { "url-filter": filter_lists::domain_regex(d) },
                "action": { "type": "ignore-previous-rules" },
            }));
        }
        user_override_tail.extend(filter_lists::compact_if_domain_ignore_rules(patterns));
    }
    if !config.shields_off.is_empty() {
        let normalized: Vec<String> = config
            .shields_off
            .iter()
            .filter_map(|s| filter_lists::normalize_domain(s))
            .collect();
        if !normalized.is_empty() {
            user_override_tail.extend(filter_lists::compact_if_domain_ignore_rules(normalized));
        } else {
            let domains: Vec<String> = config.shields_off.iter().map(|s| format!("*{s}")).collect();
            user_override_tail.push(json!({
                "trigger": { "url-filter": ".*", "if-domain": domains },
                "action": { "type": "ignore-previous-rules" },
            }));
        }
    }

    let mut network_tail: Vec<Value> = Vec::with_capacity(list_tail.len() + user_override_tail.len());
    network_tail.extend_from_slice(&list_tail);
    network_tail.extend_from_slice(&user_override_tail);

    let mut cosmetic_tail: Vec<Value> =
        Vec::with_capacity(cosmetic_list_tail.len() + user_override_tail.len());
    cosmetic_tail.extend_from_slice(&cosmetic_list_tail);
    cosmetic_tail.extend_from_slice(&user_override_tail);

    // Custom block rules apply to both first-party and third-party requests and sit
    // after list `@@` exceptions (but before user `custom_allows` and `shields_off`).
    let custom_block_rules: Vec<Value> = config
        .custom_blocks
        .iter()
        .filter_map(|d| filter_lists::normalize_domain(d))
        .map(|d| {
            json!({
                "trigger": { "url-filter": filter_lists::domain_regex(&d) },
                "action": { "type": "block" },
            })
        })
        .collect();

    let mut chunks: Vec<(String, String)> = Vec::new();
    let mut push_group = |prefix: &str, rules: Vec<Value>, tail: &[Value]| {
        if rules.is_empty() {
            return;
        }
        for (idx, json) in filter_lists::pack_chunks(rules, tail).into_iter().enumerate() {
            chunks.push((format!("shield-{prefix}-{idx}"), json));
        }
    };

    if !ad_rules.is_empty() {
        let mut ads_tail = Vec::with_capacity(
            list_tail.len() + custom_block_rules.len() + user_override_tail.len(),
        );
        ads_tail.extend_from_slice(&list_tail);
        ads_tail.extend_from_slice(&custom_block_rules);
        ads_tail.extend_from_slice(&user_override_tail);
        push_group("ads", ad_rules, &ads_tail);
    } else if !custom_block_rules.is_empty() {
        push_group("ads", custom_block_rules, &user_override_tail);
    }
    push_group("trackers", tracker_rules, &network_tail);
    push_group("annoyances", annoyance_rules, &network_tail);

    if config.cosmetic_filtering {
        let mut cosmetic = Vec::new();
        if !loaded_any_cosmetic {
            cosmetic.push(json!({
                "trigger": { "url-filter": ".*" },
                "action": { "type": "css-display-none", "selector": COSMETIC },
            }));
        }
        cosmetic.extend(filter_lists::cosmetic_rules_with_exceptions(
            &global_cosmetic,
            &scoped_cosmetic,
            &global_cosmetic_exceptions,
            &domain_cosmetic_exceptions,
        ));
        for (idx, json) in filter_lists::pack_chunks(cosmetic, &cosmetic_tail).into_iter().enumerate() {
            chunks.push((format!("shield-cosmetic-{idx}"), json));
        }
    }

    (chunks, matcher)
}

#[derive(Debug, Serialize, Deserialize)]
struct BundleManifest {
    version: u32,
    fingerprint: String,
    chunk_keys: Vec<String>,
    matcher: CompactMatcher,
}

fn manifest_path(filter_dir: &Path) -> PathBuf {
    filter_dir.join(MANIFEST_FILE)
}

/// Deterministic fingerprint covering format version, active toggles, custom
/// rules, enabled lists, and cached list file metadata.
pub fn bundle_fingerprint(filter_dir: &Path, config: &ShieldConfig, lists: &[FilterListEntry]) -> String {
    let sorted = |items: &[String]| {
        let mut v: Vec<String> = items
            .iter()
            .map(|s| filter_lists::normalize_domain(s).unwrap_or_else(|| s.trim().to_ascii_lowercase()))
            .collect();
        v.sort();
        v.dedup();
        v
    };
    let mut enabled: Vec<&FilterListEntry> = lists.iter().filter(|l| l.enabled).collect();
    enabled.sort_by(|a, b| a.id.cmp(&b.id));
    let list_meta: Vec<Value> = enabled
        .into_iter()
        .map(|entry| {
            let file = filter_lists::list_path(filter_dir, &entry.id)
                .and_then(|p| std::fs::metadata(p).ok())
                .map(|m| {
                    let nanos = m
                        .modified()
                        .ok()
                        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                        .map_or((0u64, 0u32), |d| (d.as_secs(), d.subsec_nanos()));
                    (m.len(), nanos.0, nanos.1)
                });
            json!([
                entry.id,
                entry.category,
                entry.rule_count,
                entry.last_updated,
                file.map(|f| f.0),
                file.map(|f| f.1),
                file.map(|f| f.2),
            ])
        })
        .collect();
    let payload = json!({
        "v": BUNDLE_FORMAT_VERSION,
        "ad": config.adblock_enabled,
        "tr": config.tracker_protection,
        "co": config.cosmetic_filtering,
        "off": sorted(&config.shields_off),
        "blk": sorted(&config.custom_blocks),
        "alw": sorted(&config.custom_allows),
        "lists": list_meta,
    })
    .to_string();
    filter_lists::fnv1a_128_hex(payload.as_bytes())
}

/// Loads the cached manifest when its fingerprint matches and every compiled
/// chunk blob is still present on disk.
pub fn load_manifest(filter_dir: &Path, fingerprint: &str) -> Option<(Vec<String>, DomainMatcher)> {
    let raw = std::fs::read_to_string(manifest_path(filter_dir)).ok()?;
    let manifest: BundleManifest = serde_json::from_str(&raw).ok()?;
    if manifest.version != BUNDLE_FORMAT_VERSION || manifest.fingerprint != fingerprint {
        return None;
    }
    if manifest
        .chunk_keys
        .iter()
        .any(|key| !filter_dir.join(key).is_file())
    {
        return None;
    }
    Some((manifest.chunk_keys, DomainMatcher::from_compact(manifest.matcher)))
}

/// Persists the compiled bundle manifest atomically with `0600` permissions.
pub fn save_manifest(
    filter_dir: &Path,
    fingerprint: &str,
    chunk_keys: Vec<String>,
    matcher: &DomainMatcher,
) -> Result<(), String> {
    let manifest = BundleManifest {
        version: BUNDLE_FORMAT_VERSION,
        fingerprint: fingerprint.to_string(),
        chunk_keys,
        matcher: matcher.to_compact(),
    };
    let bytes = serde_json::to_vec(&manifest).map_err(|e| e.to_string())?;
    filter_lists::write_private_atomic(&manifest_path(filter_dir), &bytes)
}

fn third_party_block(domain: &str) -> Value {
    json!({
        "trigger": {
            "url-filter": filter_lists::domain_regex(domain),
            "load-type": ["third-party"],
        },
        "action": { "type": "block" },
    })
}

/// WebKit content rules that upgrade `http` to `https`, except for local
/// addresses, onion services and hosts the user chose to open insecurely.
pub fn https_rules<'a>(insecure_hosts: impl IntoIterator<Item = &'a String>) -> String {
    let mut rules = vec![json!({
        "trigger": { "url-filter": ".*" },
        "action": { "type": "make-https" },
    })];
    let mut exempt: Vec<String> = [
        r"localhost[:/]",
        r"[^/:]*\.localhost[:/]",
        r"[^/:]*\.local[:/]",
        r"[^/:]*\.onion[:/]",
        r"127\.[0-9]+\.[0-9]+\.[0-9]+[:/]",
        r"10\.[0-9]+\.[0-9]+\.[0-9]+[:/]",
        r"192\.168\.[0-9]+\.[0-9]+[:/]",
        r"172\.1[6-9]\.[0-9]+\.[0-9]+[:/]",
        r"172\.2[0-9]\.[0-9]+\.[0-9]+[:/]",
        r"172\.3[01]\.[0-9]+\.[0-9]+[:/]",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    exempt.extend(insecure_hosts.into_iter().map(|h| format!("{}[:/]", filter_lists::regex_escape(h))));
    rules.extend(exempt.into_iter().map(|pattern| {
        json!({
            "trigger": { "url-filter": format!("^http://{pattern}") },
            "action": { "type": "ignore-previous-rules" },
        })
    }));
    Value::Array(rules).to_string()
}

/// Blocklist evaluation with live custom rules, shield toggles, dynamic filter
/// list matching, and statistics recorded to `privacy_shields.db`.
#[derive(Clone)]
pub struct AdBlockEngine {
    shields_db: Arc<ShieldsDatabase>,
    matcher: Arc<RwLock<Arc<DomainMatcher>>>,
}

impl AdBlockEngine {
    pub fn new(shields_db: Arc<ShieldsDatabase>) -> Self {
        Self {
            shields_db,
            matcher: Arc::new(RwLock::new(Arc::new(Self::baseline_matcher()))),
        }
    }

    fn baseline_matcher() -> DomainMatcher {
        let mut m = DomainMatcher::default();
        for &d in ADS {
            m.insert(d, BlockCategory::Ad);
        }
        for &d in MINERS {
            m.insert(d, BlockCategory::Cryptominer);
        }
        for &d in TRACKERS {
            m.insert(d, BlockCategory::Tracker);
        }
        for &d in FINGERPRINTERS {
            m.insert(d, BlockCategory::Fingerprinter);
        }
        m
    }

    /// Swaps in a freshly compiled `DomainMatcher` after list updates or rule changes.
    pub fn set_matcher(&self, matcher: DomainMatcher) {
        if let Ok(mut slot) = self.matcher.write() {
            *slot = Arc::new(matcher);
        }
    }

    /// True when filtering is disabled on `page_host` (`shields_off`, `custom_allows`,
    /// or a list `@@||page_host^$document` rule).
    pub fn is_page_exempt(&self, page_host: &str) -> bool {
        self.matcher
            .read()
            .ok()
            .is_some_and(|m| m.is_page_exempt(&page_host.to_ascii_lowercase()))
    }

    /// Looks up the active block category for `host` (respecting toggles and custom rules).
    pub fn classify_host(&self, host: &str) -> Option<BlockCategory> {
        let host = host.to_ascii_lowercase();
        let matcher = self.matcher.read().ok()?.clone();
        if matcher.is_custom_allowed(&host) {
            return None;
        }
        if matcher.is_custom_blocked(&host) {
            return Some(BlockCategory::Ad);
        }
        let cat = matcher.category_of(&host)?;
        match cat {
            BlockCategory::Ad | BlockCategory::Cryptominer if !self.shields_db.is_enabled("adblock_enabled", true) => None,
            BlockCategory::Tracker | BlockCategory::Fingerprinter if !self.shields_db.is_enabled("tracker_protection", true) => None,
            _ => Some(cat),
        }
    }

    /// Classifies a subresource or pop-up request made from `page_host`, mirroring
    /// WebKit precedence (`shields_off`/`custom_allows` > `custom_blocks` > `doc_allows` > third-party lists).
    pub fn classify_for_page(&self, host: &str, page_host: &str) -> Option<BlockCategory> {
        let host = host.to_ascii_lowercase();
        let page = page_host.to_ascii_lowercase();
        let matcher = self.matcher.read().ok()?.clone();
        if !page.is_empty() && (matcher.is_shields_off(&page) || matcher.is_custom_allowed(&page)) {
            return None;
        }
        if matcher.is_custom_allowed(&host) {
            return None;
        }
        if matcher.is_custom_blocked(&host) {
            return Some(BlockCategory::Ad);
        }
        if !page.is_empty()
            && (matcher.is_doc_allowed(&page) || filter_lists::is_same_host_or_subdomain(&host, &page))
        {
            return None;
        }
        let cat = matcher.category_of(&host)?;
        match cat {
            BlockCategory::Ad | BlockCategory::Cryptominer if !self.shields_db.is_enabled("adblock_enabled", true) => None,
            BlockCategory::Tracker | BlockCategory::Fingerprinter if !self.shields_db.is_enabled("tracker_protection", true) => None,
            _ => Some(cat),
        }
    }

    /// Strips tracking parameters only when `strip_tracking_params` is enabled.
    pub fn strip_url(&self, raw_url: &str) -> Option<String> {
        if !self.shields_db.is_enabled("strip_tracking_params", true) {
            return None;
        }
        strip_tracking(raw_url)
    }

    /// Classifies a URL and records what was caught.
    pub fn evaluate_url(&self, raw_url: &str) -> FilterAction {
        let host = match crate::util::host_of(raw_url) {
            Some(h) if crate::util::is_web_url(raw_url) => h,
            _ => return FilterAction::Allow,
        };
        if let Some(category) = self.classify_host(&host) {
            let _ = self.shields_db.record_block(category, &host, "web");
            return FilterAction::Block { category, domain: host };
        }
        if let Some(clean) = self.strip_url(raw_url) {
            let _ = self.shields_db.record_block(BlockCategory::TrackingParam, "param_stripper", &host);
            return FilterAction::SanitizeUrl(clean);
        }
        FilterAction::Allow
    }
}
