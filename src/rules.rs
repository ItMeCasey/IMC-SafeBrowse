//! Pure Stream-Safe rule engine (blocklist, allowlist, per-site shield levels, finance host check).
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const DEFAULT_BLOCKLIST: &[&str] = &[
    "mail.google.com",
    "outlook.live.com",
    "outlook.office.com",
    "discord.com",
    "messages.google.com",
    "web.whatsapp.com",
    "web.telegram.org",
    "amazon.com",
    "paypal.com",
    "venmo.com",
    "cash.app",
    "stripe.com",
    "dashboard.stripe.com",
    "chase.com",
    "bankofamerica.com",
    "wellsfargo.com",
    "citi.com",
    "capitalone.com",
    "discover.com",
    "americanexpress.com",
    "usbank.com",
    "pnc.com",
    "td.com",
    "ally.com",
    "sofi.com",
    "chime.com",
    "schwab.com",
    "fidelity.com",
    "vanguard.com",
    "robinhood.com",
    "coinbase.com",
    "console.cloud.google.com",
    "portal.azure.com",
    "console.aws.amazon.com",
    "dash.cloudflare.com",
    "github.com",
    "authors.curseforge.com",
    "addons.mozilla.org",
    "chrome.google.com",
];

pub const DEFAULT_ALLOWLIST: &[&str] = &[
    "youtube.com",
    "twitch.tv",
    "kick.com",
    "wikipedia.org",
    "minecraft.wiki",
    "modrinth.com",
    "curseforge.com",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ShieldLevel {
    #[default]
    Cover,
    Blur,
    Redact,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShieldReason {
    Panic,
    Strict,
    Blocklist,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SafeConfig {
    pub on_air: bool,
    pub strict: bool,
    pub cloak_url: bool,
    pub adblock_enabled: bool,
    pub redact_terms: Vec<String>,
    pub blocklist: Vec<String>,
    pub allowlist: Vec<String>,
    pub site_levels: BTreeMap<String, ShieldLevel>,
    pub obs_enabled: bool,
    pub obs_port: u16,
    pub obs_password_enc: String, // DPAPI base64 — never plaintext
    pub obs_on_stream: bool,
    pub obs_on_record: bool,
}

impl Default for SafeConfig {
    fn default() -> Self {
        Self {
            on_air: false,
            strict: false,
            cloak_url: true,
            adblock_enabled: true,
            redact_terms: Vec::new(),
            blocklist: DEFAULT_BLOCKLIST.iter().map(|s| s.to_string()).collect(),
            allowlist: DEFAULT_ALLOWLIST.iter().map(|s| s.to_string()).collect(),
            site_levels: BTreeMap::new(),
            obs_enabled: false,
            obs_port: 4455,
            obs_password_enc: String::new(),
            obs_on_stream: true,
            obs_on_record: true,
        }
    }
}

pub fn normalize_host(input: &str) -> String {
    let mut s = input.trim().to_ascii_lowercase();
    if let Some(idx) = s.find("://") {
        s = s[idx + 3..].to_string();
    }
    if let Some(idx) = s.find('/') {
        s.truncate(idx);
    }
    if let Some(idx) = s.find(':') {
        s.truncate(idx);
    }
    if let Some(rest) = s.strip_prefix("www.") {
        s = rest.to_string();
    }
    if s == "localhost" || (s.contains('.') && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')) {
        s
    } else {
        String::new()
    }
}

pub fn host_matches(host: &str, pattern: &str) -> bool {
    let h = normalize_host(host);
    let p = normalize_host(pattern);
    if h.is_empty() || p.is_empty() {
        return false;
    }
    h == p || h.ends_with(&format!(".{p}"))
}

pub fn should_shield(cfg: &SafeConfig, url: &str, panic: bool) -> Option<ShieldReason> {
    if panic {
        return Some(ShieldReason::Panic);
    }
    if !cfg.on_air {
        return None;
    }
    let host = normalize_host(url);
    if host.is_empty() {
        return None;
    }
    if cfg.strict {
        if cfg.allowlist.iter().any(|p| host_matches(&host, p)) {
            None
        } else {
            Some(ShieldReason::Strict)
        }
    } else if cfg.blocklist.iter().any(|p| host_matches(&host, p)) {
        Some(ShieldReason::Blocklist)
    } else {
        None
    }
}

pub fn site_level(cfg: &SafeConfig, url: &str, panic: bool) -> ShieldLevel {
    if panic {
        return ShieldLevel::Cover;
    }
    let host = normalize_host(url);
    if let Some(level) = cfg.site_levels.get(&host) {
        return *level;
    }
    for (pattern, level) in &cfg.site_levels {
        if host_matches(&host, pattern) {
            return *level;
        }
    }
    ShieldLevel::Cover
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_normalization_and_matching() {
        assert_eq!(normalize_host("https://www.Mail.Google.com/mail/u/0/#inbox"), "mail.google.com");
        assert_eq!(normalize_host("github.com:443/settings"), "github.com");
        assert!(host_matches("sub.discord.com", "discord.com"));
        assert!(!host_matches("discord.com.evil.test", "discord.com"));
    }

    #[test]
    fn shield_decisions() {
        let mut cfg = SafeConfig::default();
        assert_eq!(should_shield(&cfg, "https://mail.google.com", false), None);
        cfg.on_air = true;
        assert_eq!(should_shield(&cfg, "https://mail.google.com", false), Some(ShieldReason::Blocklist));
        assert_eq!(should_shield(&cfg, "https://sofi.com", false), Some(ShieldReason::Blocklist));
        assert_eq!(should_shield(&cfg, "https://chime.com", false), Some(ShieldReason::Blocklist));
        assert_eq!(should_shield(&cfg, "https://youtube.com", false), None);
        cfg.strict = true;
        assert_eq!(should_shield(&cfg, "https://example.com", false), Some(ShieldReason::Strict));
        assert_eq!(should_shield(&cfg, "https://twitch.tv", false), None);
        assert_eq!(site_level(&cfg, "https://twitch.tv", true), ShieldLevel::Cover);
    }
}
