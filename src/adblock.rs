//! Lock-free, auto-updating ad & tracker blocker (`Arc<AdblockEngine>`) for WebView2 targeted resource filtering.
//! Supports EasyList, EasyPrivacy, uBlock Origin filters/badware, Peter Lowe's hosts, custom URLs,
//! exception rules (`@@||domain^`), per-site allowlist, and background daily auto-updates via Windows `curl.exe`.
use crate::config_io::app_dir;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

/// Update interval: 24 hours.
pub const AUTO_UPDATE_INTERVAL_SECS: u64 = 86_400;

/// Built-in curated filter lists (EasyList, EasyPrivacy, uBlock Origin, Peter Lowe).
pub struct BuiltinList {
    pub id: &'static str,
    pub name: &'static str,
    pub url: &'static str,
}

pub const BUILTIN_LISTS: &[BuiltinList] = &[
    BuiltinList {
        id: "easylist",
        name: "EasyList",
        url: "https://easylist.to/easylist/easylist.txt",
    },
    BuiltinList {
        id: "easyprivacy",
        name: "EasyPrivacy",
        url: "https://easylist.to/easylist/easyprivacy.txt",
    },
    BuiltinList {
        id: "ublock_filters",
        name: "uBlock Origin Filters",
        url: "https://ublockorigin.github.io/uAssets/filters/filters.txt",
    },
    BuiltinList {
        id: "ublock_badware",
        name: "uBlock Badware Risks",
        url: "https://ublockorigin.github.io/uAssets/filters/badware.txt",
    },
    BuiltinList {
        id: "peter_lowe",
        name: "Peter Lowe's Ad Servers",
        url: "https://pgl.yoyo.org/adservers/serverlist.php?hostformat=hosts&showintro=0&mimetype=plaintext",
    },
];

/// Baseline ad/tracker domains blocked out of the box even before the first list download.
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

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ListMeta {
    pub id: String,
    pub name: String,
    pub url: String,
    pub rule_count: usize,
    pub last_updated: u64,
    #[serde(default)]
    pub error: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AdblockMeta {
    pub last_updated: u64,
    #[serde(default)]
    pub lists: Vec<ListMeta>,
}

pub fn adblock_dir() -> PathBuf {
    app_dir().join("adblock")
}

pub fn meta_path() -> PathBuf {
    adblock_dir().join("meta.json")
}

pub fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn load_meta() -> AdblockMeta {
    fs::read_to_string(meta_path())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save_meta(meta: &AdblockMeta) {
    let dir = adblock_dir();
    let _ = fs::create_dir_all(&dir);
    if let Ok(json) = serde_json::to_string_pretty(meta) {
        let tmp = dir.join("meta.json.tmp");
        if fs::write(&tmp, json).is_ok() {
            let _ = fs::rename(&tmp, meta_path());
        }
    }
}

pub fn needs_auto_update(meta: &AdblockMeta) -> bool {
    if meta.last_updated == 0 {
        return true;
    }
    now_unix().saturating_sub(meta.last_updated) >= AUTO_UPDATE_INTERVAL_SECS
}

fn custom_list_id(url: &str) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(url.as_bytes());
    let digest = h.finalize();
    format!(
        "custom-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        digest[0], digest[1], digest[2], digest[3], digest[4], digest[5]
    )
}

#[derive(Debug)]
pub struct AdblockEngine {
    blocked_domains: HashSet<String>,
    allow_domains: HashSet<String>,
    domain_path_rules: HashMap<String, Vec<String>>,
    site_allowlist: HashSet<String>,
    blocked_hits: AtomicU64,
    recent_blocked: Mutex<VecDeque<String>>,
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
        Arc::new(Self {
            blocked_domains: set,
            allow_domains: HashSet::new(),
            domain_path_rules: HashMap::new(),
            site_allowlist: HashSet::new(),
            blocked_hits: AtomicU64::new(0),
            recent_blocked: Mutex::new(VecDeque::with_capacity(60)),
        })
    }

    /// Loads baseline + all enabled cached filter lists from disk (no network I/O).
    pub fn from_cache(
        disabled_lists: &[String],
        custom_urls: &[String],
        site_allowlist: &[String],
    ) -> Arc<Self> {
        let mut engine = Self {
            blocked_domains: BASELINE_DOMAINS.iter().map(|s| s.to_string()).collect(),
            allow_domains: HashSet::new(),
            domain_path_rules: HashMap::new(),
            site_allowlist: site_allowlist
                .iter()
                .map(|s| crate::rules::normalize_host(s))
                .filter(|s| !s.is_empty())
                .collect(),
            blocked_hits: AtomicU64::new(0),
            recent_blocked: Mutex::new(VecDeque::with_capacity(60)),
        };
        let dir = adblock_dir();
        for list in BUILTIN_LISTS {
            if disabled_lists.iter().any(|d| d == list.id) {
                continue;
            }
            let path = dir.join(format!("{}.txt", list.id));
            if let Ok(txt) = fs::read_to_string(&path) {
                engine.ingest_list_text(&txt);
            }
        }
        for url in custom_urls {
            let id = custom_list_id(url);
            let path = dir.join(format!("{id}.txt"));
            if let Ok(txt) = fs::read_to_string(&path) {
                engine.ingest_list_text(&txt);
            }
        }
        Arc::new(engine)
    }

    /// Parses EasyList / EasyPrivacy / uBlock Origin / hosts-file lines into the engine.
    pub fn ingest_list_text(&mut self, text: &str) -> usize {
        let mut added = 0usize;
        for raw_line in text.lines() {
            let line = raw_line.trim();
            if line.is_empty()
                || line.starts_with('!')
                || line.starts_with('#')
                || line.starts_with('[')
            {
                continue;
            }
            // Skip cosmetic/element-hiding & scriptlet rules (not applicable to WebResourceRequested)
            if line.contains("##") || line.contains("#@#") || line.contains("#?#") || line.contains("#$#") {
                continue;
            }
            // Hosts file format: `0.0.0.0 ad.example.com` or `127.0.0.1 tracker.example.com`
            if let Some(rest) = line.strip_prefix("0.0.0.0 ").or_else(|| line.strip_prefix("127.0.0.1 ")) {
                let domain_part = rest.split('#').next().unwrap_or("").trim();
                let host = crate::rules::normalize_host(domain_part);
                if is_valid_rule_domain(&host) && host != "localhost" {
                    if self.blocked_domains.insert(host) {
                        added += 1;
                    }
                }
                continue;
            }
            // Exception rule: `@@||domain.com^...`
            if let Some(rest) = line.strip_prefix("@@||") {
                let rule = rest.split('$').next().unwrap_or("");
                if let Some(host_part) = rule.strip_suffix('^').or_else(|| rule.split('^').next()) {
                    if !host_part.contains('/') && !host_part.contains('*') {
                        let host = crate::rules::normalize_host(host_part);
                        if is_valid_rule_domain(&host) {
                            self.allow_domains.insert(host);
                        }
                    }
                }
                continue;
            }
            // Domain-anchored block rule: `||domain.com^` or `||domain.com/path`
            if let Some(rest) = line.strip_prefix("||") {
                let (pattern, opts) = match rest.split_once('$') {
                    Some((p, o)) => (p, o),
                    None => (rest, ""),
                };
                // Skip modifier rules we don't evaluate with full document-context so first-party
                // logins/cookies (e.g. `||google.com/log^$domain=~accounts.google.com`) never break.
                let opts_l = opts.to_ascii_lowercase();
                if opts_l.contains("badfilter")
                    || opts_l.contains("csp=")
                    || opts_l.contains("redirect=")
                    || opts_l.contains("removeparam=")
                    || opts_l.contains("domain=")
                    || opts_l.contains("third-party")
                    || opts_l.contains("3p")
                    || opts_l.contains("popup")
                    || opts_l.contains("document")
                    || opts_l.contains("generichide")
                    || opts_l.contains("elemhide")
                {
                    continue;
                }
                if pattern.contains('*') {
                    continue;
                }
                // Pure domain rule: `||example.com^`
                if let Some(dom) = pattern.strip_suffix('^') {
                    if !dom.contains('/') {
                        let host = crate::rules::normalize_host(dom);
                        if is_valid_rule_domain(&host) && self.blocked_domains.insert(host) {
                            added += 1;
                        }
                        continue;
                    }
                }
                // Domain + path rule: `||example.com/ads/` or `||example.com/ads/banner.js^`
                if let Some((dom, path_raw)) = pattern.split_once('/') {
                    let host = crate::rules::normalize_host(dom);
                    let path = path_raw.trim_end_matches('^').to_ascii_lowercase();
                    if is_valid_rule_domain(&host) && path.len() >= 2 && path.len() <= 120 {
                        let prefix = format!("/{path}");
                        let entry = self.domain_path_rules.entry(host).or_default();
                        if !entry.contains(&prefix) {
                            entry.push(prefix);
                            added += 1;
                        }
                    }
                }
            }
        }
        added
    }

    /// Returns true if the URL's host matches a blocked domain or domain+path rule.
    /// Never blocks localhost/loopback, internal `imc-ui.local`, or allowlisted hosts.
    pub fn should_block(&self, url: &str) -> bool {
        let host = crate::rules::normalize_host(url);
        if host.is_empty()
            || host == "localhost"
            || host == "imc-ui.local"
            || host == "127.0.0.1"
            || host == "accounts.google.com"
            || host == "accounts.youtube.com"
            || host == "oauth2.googleapis.com"
            || host == "myaccount.google.com"
            || host == "apis.google.com"
            || host == "ssl.gstatic.com"
            || host == "www.gstatic.com"
            || host == "fonts.gstatic.com"
        {
            return false;
        }
        // Per-site user allowlist & filter exception rules take precedence
        if self.matches_set(&host, &self.site_allowlist) || self.matches_set(&host, &self.allow_domains) {
            return false;
        }
        if self.matches_set(&host, &self.blocked_domains) {
            self.record_hit(url);
            return true;
        }
        if !self.domain_path_rules.is_empty() {
            let path = url_path_lower(url);
            if !path.is_empty() {
                // Never break first-party auth/cookie checks on google.com/youtube.com
                if (host == "google.com" || host.ends_with(".google.com"))
                    && !path.contains("pagead")
                    && !path.contains("adsense")
                    && !path.contains("/ads/")
                    && !path.contains("analytics")
                {
                    return false;
                }
                let mut cur = host.as_str();
                loop {
                    if let Some(prefixes) = self.domain_path_rules.get(cur) {
                        if prefixes.iter().any(|p| path.starts_with(p.as_str())) {
                            self.record_hit(url);
                            return true;
                        }
                    }
                    match cur.find('.') {
                        Some(idx) => cur = &cur[idx + 1..],
                        None => break,
                    }
                }
            }
        }
        false
    }

    fn record_hit(&self, url: &str) {
        self.blocked_hits.fetch_add(1, Ordering::Relaxed);
        if let Ok(mut q) = self.recent_blocked.try_lock() {
            if q.len() >= 60 {
                q.pop_back();
            }
            q.push_front(url.chars().take(160).collect());
        }
    }

    pub fn recent_blocked(&self) -> Vec<String> {
        self.recent_blocked
            .lock()
            .map(|q| q.iter().cloned().collect())
            .unwrap_or_default()
    }

    fn matches_set(&self, host: &str, set: &HashSet<String>) -> bool {
        if set.is_empty() {
            return false;
        }
        let mut cur = host;
        loop {
            if set.contains(cur) {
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
            + self
                .domain_path_rules
                .values()
                .map(|v| v.len())
                .sum::<usize>()
    }

    pub fn blocked_hits(&self) -> u64 {
        self.blocked_hits.load(Ordering::Relaxed)
    }

    pub fn copy_hits_from(&self, prev: &AdblockEngine) {
        self.blocked_hits
            .store(prev.blocked_hits.load(Ordering::Relaxed), Ordering::Relaxed);
        if let (Ok(mut dst), Ok(src)) = (self.recent_blocked.lock(), prev.recent_blocked.lock()) {
            *dst = src.clone();
        }
    }
}

fn is_valid_rule_domain(host: &str) -> bool {
    !host.is_empty()
        && host.contains('.')
        && !host.contains("..")
        && !host.starts_with('.')
        && !host.ends_with('.')
        && host.len() <= 128
}

fn url_path_lower(url: &str) -> String {
    let without_scheme = url
        .find("://")
        .map(|i| &url[i + 3..])
        .unwrap_or(url);
    match without_scheme.find('/') {
        Some(idx) => {
            let p = &without_scheme[idx..];
            let p = p.split('#').next().unwrap_or(p);
            p.to_ascii_lowercase()
        }
        None => String::new(),
    }
}

fn download_url(url: &str) -> Result<String, String> {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err("Only http/https filter list URLs are allowed".into());
    }
    let output = Command::new("curl.exe")
        .args([
            "-fsSL",
            "--max-time",
            "30",
            "--max-filesize",
            "25165824",
            "-A",
            "IMC-SafeBrowse-Adblock/1.0",
            url,
        ])
        .output()
        .map_err(|e| format!("curl.exe failed: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if stderr.is_empty() {
            format!("download failed ({})", output.status)
        } else {
            stderr
        });
    }
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    if text.len() < 16 {
        return Err("empty or invalid filter list response".into());
    }
    Ok(text)
}

/// Downloads all enabled built-in + custom filter lists, saves them to disk, updates `meta.json`,
/// and returns a freshly compiled `Arc<AdblockEngine>`. Intended to run on a background thread.
pub fn update_all_lists(
    disabled_lists: &[String],
    custom_urls: &[String],
    site_allowlist: &[String],
) -> (Arc<AdblockEngine>, AdblockMeta, String) {
    let dir = adblock_dir();
    let _ = fs::create_dir_all(&dir);
    let now = now_unix();
    let prev = load_meta();
    let mut meta_lists: Vec<ListMeta> = Vec::new();
    let mut ok_count = 0usize;
    let mut err_count = 0usize;

    let mut targets: Vec<(String, String, String)> = Vec::new();
    for list in BUILTIN_LISTS {
        if !disabled_lists.iter().any(|d| d == list.id) {
            targets.push((list.id.to_string(), list.name.to_string(), list.url.to_string()));
        }
    }
    for url in custom_urls {
        let id = custom_list_id(url);
        let label = crate::rules::normalize_host(url);
        let name = if label.is_empty() { "Custom List".into() } else { format!("Custom ({label})") };
        targets.push((id, name, url.clone()));
    }

    for (id, name, url) in targets {
        let cache_path = dir.join(format!("{id}.txt"));
        match download_url(&url) {
            Ok(txt) => {
                let mut probe = AdblockEngine::baseline(&[]);
                let probe_mut = Arc::get_mut(&mut probe).unwrap();
                let before = probe_mut.rule_count();
                probe_mut.ingest_list_text(&txt);
                let parsed = probe_mut.rule_count().saturating_sub(before);
                let _ = fs::write(&cache_path, txt);
                ok_count += 1;
                meta_lists.push(ListMeta {
                    id,
                    name,
                    url,
                    rule_count: parsed,
                    last_updated: now,
                    error: String::new(),
                });
            }
            Err(e) => {
                err_count += 1;
                let prev_entry = prev.lists.iter().find(|l| l.id == id);
                meta_lists.push(ListMeta {
                    id,
                    name,
                    url,
                    rule_count: prev_entry.map(|p| p.rule_count).unwrap_or(0),
                    last_updated: prev_entry.map(|p| p.last_updated).unwrap_or(0),
                    error: e,
                });
            }
        }
    }

    let meta = AdblockMeta {
        last_updated: if ok_count > 0 { now } else { prev.last_updated },
        lists: meta_lists,
    };
    save_meta(&meta);
    let engine = AdblockEngine::from_cache(disabled_lists, custom_urls, site_allowlist);
    let msg = if err_count == 0 {
        format!("Updated {ok_count} lists ({} rules active).", engine.rule_count())
    } else {
        format!("Updated {ok_count} lists, {err_count} failed ({} rules active).", engine.rule_count())
    };
    (engine, meta, msg)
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

    #[test]
    fn parses_easylist_ublock_hosts_and_exceptions() {
        let sample = "\
! Title: Sample EasyList + uBlock
[Adblock Plus 2.0]
||adserver.test^
||cdn.example.org/ads/banner^$image
@@||safe.adserver.test^
0.0.0.0 pixel.hosts.test
example.com##.ad-banner
";
        let mut eng = AdblockEngine {
            blocked_domains: HashSet::new(),
            allow_domains: HashSet::new(),
            domain_path_rules: HashMap::new(),
            site_allowlist: HashSet::new(),
            blocked_hits: AtomicU64::new(0),
            recent_blocked: Mutex::new(VecDeque::new()),
        };
        let added = eng.ingest_list_text(sample);
        assert_eq!(added, 3);
        assert!(eng.should_block("https://x.adserver.test/foo.js"));
        assert!(!eng.should_block("https://safe.adserver.test/player.js"));
        assert!(eng.should_block("https://cdn.example.org/ads/banner.png"));
        assert!(!eng.should_block("https://cdn.example.org/video/stream.mp4"));
        assert!(eng.should_block("https://pixel.hosts.test/p.gif"));
        assert_eq!(eng.blocked_hits(), 3);
    }

    #[test]
    fn site_allowlist_overrides_block_rules() {
        let mut eng = AdblockEngine {
            blocked_domains: ["doubleclick.net".to_string()].into_iter().collect(),
            allow_domains: HashSet::new(),
            domain_path_rules: HashMap::new(),
            site_allowlist: ["doubleclick.net".to_string()].into_iter().collect(),
            blocked_hits: AtomicU64::new(0),
            recent_blocked: Mutex::new(VecDeque::new()),
        };
        assert!(!eng.should_block("https://stats.doubleclick.net/pixel"));
        eng.site_allowlist.clear();
        assert!(eng.should_block("https://stats.doubleclick.net/pixel"));
    }

    #[test]
    fn auto_update_check_respects_24h_interval() {
        let mut meta = AdblockMeta::default();
        assert!(needs_auto_update(&meta));
        meta.last_updated = now_unix();
        assert!(!needs_auto_update(&meta));
        meta.last_updated = now_unix().saturating_sub(AUTO_UPDATE_INTERVAL_SECS + 10);
        assert!(needs_auto_update(&meta));
    }
}
