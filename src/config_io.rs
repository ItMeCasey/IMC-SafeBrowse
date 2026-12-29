//! Atomic local config load/save under %LOCALAPPDATA%\IMC-SafeBrowse\config.json.
use crate::rules::SafeConfig;
use std::fs;
use std::path::PathBuf;

pub fn app_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("IMC-SafeBrowse")
}

pub fn config_path() -> PathBuf {
    app_dir().join("config.json")
}

pub fn load() -> SafeConfig {
    let path = config_path();
    let Ok(txt) = fs::read_to_string(&path) else {
        return SafeConfig::default();
    };
    serde_json::from_str(&txt).unwrap_or_default()
}

pub fn save(cfg: &SafeConfig) {
    let dir = app_dir();
    let _ = fs::create_dir_all(&dir);
    let path = dir.join("config.json");
    let tmp = dir.join("config.json.tmp");
    if let Ok(json) = serde_json::to_string_pretty(cfg) {
        if fs::write(&tmp, json).is_ok() {
            let _ = fs::rename(&tmp, &path);
        }
    }
}
