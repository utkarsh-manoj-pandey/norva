// ============================================================================
// NORVA: Native Open-source Rust-based Virtual Access
// File: src/privacy/adblocker.rs
// Description: Built-in baseline blocklists, tracking-parameter stripping,
//              custom rule enforcement, and WebKit content-blocker builder
//              combining built-in rules with updatable filter lists.
// ============================================================================

use std::path::Path;
use std::sync::{Arc, RwLock};

use serde_json::{Value, json};
use url::Url;

use super::filter_lists::{self, DomainMatcher};
use crate::db::shields_db::{BlockCategory, FilterListEntry, ShieldsDatabase};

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
    let mut ad_exceptions: Vec<Value> = Vec::new();
    let mut tracker_rules: Vec<Value> = Vec::new();
    let mut tracker_exceptions: Vec<Value> = Vec::new();
    let mut annoyance_rules: Vec<Value> = Vec::new();
    let mut annoyance_exceptions: Vec<Value> = Vec::new();
    let mut global_cosmetic: Vec<String> = Vec::new();
    let mut scoped_cosmetic: Vec<(Vec<String>, String)> = Vec::new();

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
        if config.cosmetic_filtering && (!parsed.global_cosmetic.is_empty() || !parsed.domain_cosmetic.is_empty()) {
            loaded_any_cosmetic = true;
            global_cosmetic.extend(parsed.global_cosmetic);
            scoped_cosmetic.extend(parsed.domain_cosmetic);
        }
        match entry.category.as_str() {
            "tracker" => {
                tracker_rules.extend(parsed.network_rules);
                tracker_exceptions.extend(parsed.exception_rules);
            }
            "annoyance" => {
                annoyance_rules.extend(parsed.network_rules);
                annoyance_exceptions.extend(parsed.exception_rules);
            }
            _ => {
                ad_rules.extend(parsed.network_rules);
                ad_exceptions.extend(parsed.exception_rules);
            }
        }
    }

    for d in &config.custom_blocks {
        if let Some(norm) = filter_lists::normalize_domain(d) {
            matcher.insert(&norm, BlockCategory::Ad);
        }
    }

    // Build shared tail rules appended to every compiled filter object so
    // WebKit's per-filter `ignore-previous-rules` always honors user overrides.
    let mut override_tail: Vec<Value> = Vec::new();
    if !config.custom_allows.is_empty() {
        let patterns: Vec<String> = config
            .custom_allows
            .iter()
            .filter_map(|d| filter_lists::normalize_domain(d))
            .collect();
        for d in &patterns {
            // Allow requests to this domain itself, and disable filtering when visiting it.
            override_tail.push(json!({
                "trigger": { "url-filter": filter_lists::domain_regex(d) },
                "action": { "type": "ignore-previous-rules" },
            }));
        }
        if !patterns.is_empty() {
            let if_domains: Vec<String> = patterns.iter().map(|d| format!("*{d}")).collect();
            override_tail.push(json!({
                "trigger": { "url-filter": ".*", "if-domain": if_domains },
                "action": { "type": "ignore-previous-rules" },
            }));
        }
    }
    if !config.shields_off.is_empty() {
        let domains: Vec<String> = config.shields_off.iter().map(|s| format!("*{s}")).collect();
        override_tail.push(json!({
            "trigger": { "url-filter": ".*", "if-domain": domains },
            "action": { "type": "ignore-previous-rules" },
        }));
    }

    let mut chunks: Vec<(String, String)> = Vec::new();
    let mut push_group = |prefix: &str, mut rules: Vec<Value>, exceptions: Vec<Value>, extra_after: Vec<Value>| {
        if rules.is_empty() && extra_after.is_empty() {
            return;
        }
        rules.extend(exceptions);
        rules.extend(extra_after);
        for (idx, json) in filter_lists::pack_chunks(rules, &override_tail).into_iter().enumerate() {
            chunks.push((format!("shield-{prefix}-{idx}"), json));
        }
    };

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

    push_group("ads", ad_rules, ad_exceptions, custom_block_rules);
    push_group("trackers", tracker_rules, tracker_exceptions, Vec::new());
    push_group("annoyances", annoyance_rules, annoyance_exceptions, Vec::new());

    if config.cosmetic_filtering {
        let mut cosmetic = Vec::new();
        if !loaded_any_cosmetic {
            cosmetic.push(json!({
                "trigger": { "url-filter": ".*" },
                "action": { "type": "css-display-none", "selector": COSMETIC },
            }));
        }
        cosmetic.extend(filter_lists::cosmetic_rules(&global_cosmetic, &scoped_cosmetic));
        for (idx, json) in filter_lists::pack_chunks(cosmetic, &override_tail).into_iter().enumerate() {
            chunks.push((format!("shield-cosmetic-{idx}"), json));
        }
    }

    (chunks, matcher)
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

    /// Looks up the active block category for `host` (respecting toggles and custom rules).
    pub fn classify_host(&self, host: &str) -> Option<BlockCategory> {
        let host = host.to_ascii_lowercase();
        let matcher = self.matcher.read().ok()?.clone();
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
