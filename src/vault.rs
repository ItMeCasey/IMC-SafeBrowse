//! Encrypted local Autofill & Wallet Vault (`%LOCALAPPDATA%\IMC-SafeBrowse\wallet_vault.json`).
//! Covers Passkeys, Payments (Cards, Pay later, Loyalty), Identity Docs (Driver's licenses,
//! Identity cards, Passports), Travel (Travel info, Vehicles), and Shopping (Orders, Shipments).
//! All secret values are encrypted at rest with Windows DPAPI — never stored plaintext.
use crate::config_io::app_dir;
use crate::dpapi;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct VaultItem {
    pub id: u64,
    pub category: String,
    pub title: String,
    #[serde(default)]
    pub subtitle: String,
    #[serde(default)]
    pub secret_enc: String,
    #[serde(default)]
    pub has_secret: bool,
}

fn vault_path() -> PathBuf {
    app_dir().join("wallet_vault.json")
}

pub fn load_all() -> Vec<VaultItem> {
    fs::read_to_string(vault_path())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save_all(items: &[VaultItem]) {
    let dir = app_dir();
    let _ = fs::create_dir_all(&dir);
    if let Ok(json) = serde_json::to_string_pretty(items) {
        let tmp = dir.join("wallet_vault.json.tmp");
        if fs::write(&tmp, json).is_ok() {
            let _ = fs::rename(&tmp, vault_path());
        }
    }
}

pub fn add_item(
    items: &mut Vec<VaultItem>,
    category: String,
    title: String,
    subtitle: String,
    secret_plain: &str,
) -> VaultItem {
    let next = items.iter().map(|i| i.id).max().unwrap_or(0) + 1;
    let secret = secret_plain.trim();
    let has_secret = !secret.is_empty();
    let secret_enc = if has_secret {
        dpapi::protect_secret(secret)
    } else {
        String::new()
    };
    let item = VaultItem {
        id: next,
        category: category.trim().to_ascii_lowercase(),
        title: title.trim().to_string(),
        subtitle: subtitle.trim().to_string(),
        secret_enc,
        has_secret,
    };
    items.push(item.clone());
    item
}

pub fn delete_item(items: &mut Vec<VaultItem>, id: u64) -> bool {
    let before = items.len();
    items.retain(|i| i.id != id);
    items.len() < before
}

pub fn reveal_secret(item: &VaultItem) -> String {
    if item.secret_enc.is_empty() {
        String::new()
    } else {
        dpapi::unprotect_secret(&item.secret_enc)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vault_encrypts_secret_with_dpapi() {
        let mut items = Vec::new();
        let added = add_item(
            &mut items,
            "cards".into(),
            "Visa •••• 4242".into(),
            "Exp 12/29".into(),
            "4111111111114242",
        );
        assert_eq!(added.id, 1);
        assert!(added.has_secret);
        assert_ne!(added.secret_enc, "4111111111114242");
        assert_eq!(reveal_secret(&added), "4111111111114242");
        assert!(delete_item(&mut items, 1));
        assert!(items.is_empty());
    }
}
