//! Lock-free, in-memory ad & tracker blocker (`Arc<AdblockEngine>`) for WebView2 targeted resource filtering.
//! Designed for zero-mutex, zero-disk-I/O lookups on the UI STA thread.
use std::collections::HashSet;
use std::sync::Arc;

/// Baseline ad/tracker domains blocked out of the box (mirrors common EasyList/EasyPrivacy hosts).
pub const BASELINE_DOMAINS: &[&str] = &[
    "doubleclick.net",
    "googlesyndication.com",
    "googleadservices.com",
    "google-analytics.com",
    "googletagmanager.com",
    "adservice.google.com",
    "pagead2.googlesyndication.com",
    "connect.facebook.net",
    "pixel.facebook.com",
    "analytics.tiktok.com",
    "ads-twitter.com",
    "static.ads-twitter.com",
    "bat.bing.com",
    "scorecardresearch.com",
    "quantserve.com",
    "taboola.com",
    "outbrain.com",
    "criteo.com",
    "criteo.net",
    "pubmatic.com",
    "rubiconproject.com",
    "openx.net",
    "adnxs.com",
    "casalemedia.com",
    "amazon-adsystem.com",
    "moatads.com",
    "hotjar.com",
    "mixpanel.com",
    "segment.io",
    "amplitude.com",
    "bugsnag.com",
    "nr-data.net",
    "newrelic.com",
    "sentry.io",
];

#[derive(Debug, Clone)]
pub struct AdblockEngine {
    blocked_domains: HashSet<String>,
}

impl AdblockEngine {
    pub fn baseline(extra_domains: &[String]) -> Arc<Self> {
        let mut set: HashSet<String> = BASELINE_DOMAINS.iter().map(|s| s.to_string()).collect();
        for d in extra_domains {
            let clean = crate::rules::normalize_host(d);
            if !clean.is_empty() {
                set.insert(clean);
            }
        }
        Arc::new(Self { blocked_domains: set })
    }

    /// Returns true if the URL's host matches a blocked domain or subdomain.
    /// Never blocks localhost/loopback or internal `imc-ui.local`.
    pub fn should_block(&self, url: &str) -> bool {
        let host = crate::rules::normalize_host(url);
        if host.is_empty() || host == "localhost" || host == "imc-ui.local" || host == "127.0.0.1" {
            return false;
        }
        let mut cur = host.as_str();
        loop {
            if self.blocked_domains.contains(cur) {
                return true;
            }
            match cur.find('.') {
                Some(idx) => cur = &cur[idx + 1..],
                None => return false,
            }
        }
    }

    pub fn rule_count(&self) -> usize {
        self.blocked_domains.len()
    }
}

/// MIME-matched empty response so blocked scripts/CSS/images don't trigger console/CORS layout errors.
pub fn empty_response_for_context(ctx_name: &str) -> (i32, &'static str, &'static [u8]) {
    match ctx_name {
        "script" => (200, "Content-Type: application/javascript; charset=utf-8", b""),
        "stylesheet" => (200, "Content-Type: text/css; charset=utf-8", b""),
        "image" => (
            200,
            "Content-Type: image/gif",
            &[
                71, 73, 70, 56, 57, 97, 1, 0, 1, 0, 128, 0, 0, 0, 0, 0, 255, 255, 255, 33, 249, 4,
                1, 0, 0, 0, 0, 44, 0, 0, 0, 0, 1, 0, 1, 0, 0, 2, 2, 68, 1, 0, 59,
            ],
        ),
        _ => (204, "Content-Type: text/plain", b""),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_baseline_and_subdomains() {
        let eng = AdblockEngine::baseline(&["tracker.example.com".into()]);
        assert!(eng.should_block("https://stats.doubleclick.net/pixel"));
        assert!(eng.should_block("https://sub.tracker.example.com/a.js"));
        assert!(!eng.should_block("https://twitch.tv/directory"));
        assert!(!eng.should_block("https://imc-ui.local/chrome.html"));
        assert!(eng.rule_count() >= BASELINE_DOMAINS.len() + 1);
    }
}
