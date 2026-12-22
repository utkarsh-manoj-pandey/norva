// ============================================================================
// NORVA: Native Open-source Rust-based Virtual Access
// File: src/privacy/adblocker.rs
// Description: Blocklists, tracking-parameter stripping and the WebKit
//              content-rule generator.
// ============================================================================

use crate::db::shields_db::{BlockCategory, ShieldsDatabase};
use serde_json::{Value, json};
use std::sync::Arc;
use url::Url;

/// Outcome of evaluating a destination URL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FilterAction {
    Allow,
    Block { category: BlockCategory, domain: String },
    SanitizeUrl(String),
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

const COSMETIC: &str = ".adsbygoogle, [id^=\"google_ads_\"], [id^=\"div-gpt-ad\"], .ad-container, \
.ad-wrapper, .ad-banner, .advertisement, .taboola-placeholder, .outbrain-placeholder, \
[data-ad-client], [data-ad-slot], .yandex-rtb, .criteo-ad, .ad-unit, #ad-banner, .dfp-ad";

/// Matches `host` or any parent domain against the blocklists.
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

/// Every blocked domain.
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

fn regex_escape(s: &str) -> String {
    s.chars()
        .flat_map(|c| {
            let special = "\\.+*?()|[]{}^$".contains(c);
            special.then_some('\\').into_iter().chain([c])
        })
        .collect()
}

/// WebKit content rules that block third-party requests to listed domains and
/// hide ad placeholders, except on pages whose host is in `allowed_sites`.
pub fn block_rules(allowed_sites: &[String]) -> String {
    let mut rules: Vec<Value> = blocked_domains()
        .map(|domain| {
            json!({
                "trigger": {
                    "url-filter": format!("^[a-z]+://([^/]*\\.)?{}[:/]", regex_escape(domain)),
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
    exempt.extend(insecure_hosts.into_iter().map(|h| format!("{}[:/]", regex_escape(h))));
    rules.extend(exempt.into_iter().map(|pattern| {
        json!({
            "trigger": { "url-filter": format!("^http://{pattern}") },
            "action": { "type": "ignore-previous-rules" },
        })
    }));
    Value::Array(rules).to_string()
}

/// Blocklist evaluation with statistics recorded to the shields database.
#[derive(Clone)]
pub struct AdBlockEngine {
    shields_db: Arc<ShieldsDatabase>,
}

impl AdBlockEngine {
    pub fn new(shields_db: Arc<ShieldsDatabase>) -> Self {
        Self { shields_db }
    }

    /// Classifies a URL and records what was caught.
    pub fn evaluate_url(&self, raw_url: &str) -> FilterAction {
        let host = match crate::util::host_of(raw_url) {
            Some(h) if crate::util::is_web_url(raw_url) => h,
            _ => return FilterAction::Allow,
        };
        if let Some(category) = category_of(&host) {
            let _ = self.shields_db.record_block(category, &host, "web");
            return FilterAction::Block { category, domain: host };
        }
        if let Some(clean) = strip_tracking(raw_url) {
            let _ = self.shields_db.record_block(BlockCategory::TrackingParam, "param_stripper", &host);
            return FilterAction::SanitizeUrl(clean);
        }
        FilterAction::Allow
    }
}
