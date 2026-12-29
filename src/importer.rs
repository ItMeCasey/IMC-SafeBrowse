//! Local-only browser importer for IMC SafeBrowse:
//! - Bookmarks: Chrome / Edge / Brave / Vivaldi JSON + Netscape HTML (Firefox / any browser)
//! - Passwords: standard CSV export (Chrome/Edge/Brave/Firefox/Bitwarden) encrypted immediately with DPAPI
//! - Autofill: addresses/phones/emails CSV (optionally auto-added to Stream Safe `redact_terms`!)
//! - History: JSON export reader (URL + title + timestamp)
use crate::config_io::app_dir;
use crate::dpapi;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Bookmark {
    #[serde(default)]
    pub id: u64,
    pub title: String,
    pub url: String,
    #[serde(default)]
    pub folder: String,
    #[serde(default)]
    pub created_at: u64,
}

fn default_visit_count() -> u64 { 1 }

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct HistoryEntry {
    pub title: String,
    pub url: String,
    #[serde(default)]
    pub visited_at: u64,
    #[serde(default = "default_visit_count")]
    pub visit_count: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SavedLogin {
    pub name: String,
    pub url: String,
    pub username: String,
    pub password_enc: String, // Windows DPAPI encrypted base64 — never plaintext!
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AutofillProfile {
    #[serde(default)]
    pub id: u64,
    pub name: String,
    pub email: String,
    pub phone: String,
    pub address: String,
    pub city: String,
    #[serde(default)]
    pub state: String,
    pub postal: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct OpenTab {
    pub title: String,
    pub url: String,
}

/// Copies a SQLite file to a temporary path (works even while the browser holds a lock), runs `f`, then deletes the temp copy.
fn with_temp_db<T>(src: &std::path::Path, f: impl FnOnce(&rusqlite::Connection) -> Result<T, rusqlite::Error>) -> Result<T, String> {
    let tmp = std::env::temp_dir().join(format!("imc-sb-import-{}-{}.sqlite", std::process::id(), rand_tag()));
    fs::copy(src, &tmp).map_err(|e| format!("copy db: {e}"))?;
    let res = rusqlite::Connection::open_with_flags(&tmp, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
        .and_then(|conn| f(&conn))
        .map_err(|e| e.to_string());
    let _ = fs::remove_file(&tmp);
    res
}

fn rand_tag() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}

#[derive(Debug, Clone)]
pub struct DetectedBrowser {
    pub name: String,
    pub bookmarks: Option<PathBuf>,
    pub history: Option<PathBuf>,
    pub web_data: Option<PathBuf>,
    pub sessions_dir: Option<PathBuf>,
    pub firefox_places: Option<PathBuf>,
    pub firefox_session: Option<PathBuf>,
}

/// Detects installed Chromium browsers (Chrome, Edge, Brave, Vivaldi) and Firefox default profile.
pub fn detected_browsers() -> Vec<DetectedBrowser> {
    let mut out = Vec::new();
    if let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
        for (name, rel) in [
            ("Chrome", "Google/Chrome/User Data/Default"),
            ("Edge", "Microsoft/Edge/User Data/Default"),
            ("Brave", "BraveSoftware/Brave-Browser/User Data/Default"),
            ("Vivaldi", "Vivaldi/User Data/Default"),
        ] {
            let dir = local.join(rel);
            if !dir.is_dir() {
                continue;
            }
            let bm = {
                let p1 = dir.join("Bookmarks");
                let p2 = dir.join("AccountBookmarks");
                if p1.is_file() { Some(p1) } else if p2.is_file() { Some(p2) } else { None }
            };
            let hi = dir.join("History");
            let wd = dir.join("Web Data");
            let sd = dir.join("Sessions");
            if bm.is_some() || hi.is_file() || wd.is_file() || sd.is_dir() {
                out.push(DetectedBrowser {
                    name: name.to_string(),
                    bookmarks: bm,
                    history: hi.is_file().then_some(hi),
                    web_data: wd.is_file().then_some(wd),
                    sessions_dir: sd.is_dir().then_some(sd),
                    firefox_places: None,
                    firefox_session: None,
                });
            }
        }
    }
    if let Some(roaming) = std::env::var_os("APPDATA").map(PathBuf::from) {
        let prof_dir = roaming.join("Mozilla/Firefox/Profiles");
        if let Ok(entries) = fs::read_dir(prof_dir) {
            for entry in entries.flatten() {
                let places = entry.path().join("places.sqlite");
                let sess1 = entry.path().join("sessionstore-backups/recovery.jsonlz4");
                let sess2 = entry.path().join("sessionstore.jsonlz4");
                let firefox_session = if sess1.is_file() {
                    Some(sess1)
                } else if sess2.is_file() {
                    Some(sess2)
                } else {
                    None
                };
                if places.is_file() || firefox_session.is_some() {
                    out.push(DetectedBrowser {
                        name: "Firefox".to_string(),
                        bookmarks: None,
                        history: None,
                        web_data: None,
                        sessions_dir: None,
                        firefox_places: places.is_file().then_some(places),
                        firefox_session,
                    });
                    break;
                }
            }
        }
    }
    out
}

pub fn import_chromium_history(path: &std::path::Path, limit: usize) -> Result<Vec<HistoryEntry>, String> {
    with_temp_db(path, |conn| {
        let mut stmt = conn.prepare("SELECT title, url, last_visit_time FROM urls WHERE url LIKE 'http%' ORDER BY last_visit_time DESC LIMIT ?1")?;
        let rows = stmt.query_map([limit as i64], |r| {
            Ok(HistoryEntry {
                title: r.get::<_, String>(0).unwrap_or_default(),
                url: r.get::<_, String>(1).unwrap_or_default(),
                visited_at: r.get::<_, i64>(2).unwrap_or(0).max(0) as u64,
                visit_count: 1,
            })
        })?;
        Ok(rows.filter_map(Result::ok).collect())
    })
}

/// Pulls structured autofill profiles (names, emails, phones, street addresses, city, state, postal)
/// directly from Chromium's unencrypted `Web Data` SQLite DB.
/// Returns `(profiles, extracted_sensitive_terms)`.
pub fn import_chromium_autofill_profiles(path: &std::path::Path) -> Result<(Vec<AutofillProfile>, Vec<String>), String> {
    with_temp_db(path, |conn| {
        let mut by_guid: std::collections::BTreeMap<String, AutofillProfile> = std::collections::BTreeMap::new();
        let token_tables = [
            // Modern Chrome (130+ / 159)
            "SELECT guid, type, value FROM address_type_tokens WHERE length(value) >= 1",
            // Mid-generation Chromium
            "SELECT guid, type, value FROM local_addresses_type_tokens WHERE length(value) >= 1",
            "SELECT guid, type, value FROM contact_info_type_tokens WHERE length(value) >= 1",
        ];
        for q in token_tables {
            if let Ok(mut stmt) = conn.prepare(q) {
                if let Ok(rows) = stmt.query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0).unwrap_or_default(),
                        r.get::<_, i64>(1).unwrap_or(-1),
                        r.get::<_, String>(2).unwrap_or_default(),
                    ))
                }) {
                    for (guid, field_type, raw_val) in rows.flatten() {
                        let val = raw_val.trim().to_string();
                        if guid.is_empty() || val.is_empty() {
                            continue;
                        }
                        let p = by_guid.entry(guid).or_insert_with(|| AutofillProfile {
                            id: 0,
                            name: String::new(),
                            email: String::new(),
                            phone: String::new(),
                            address: String::new(),
                            city: String::new(),
                            state: String::new(),
                            postal: String::new(),
                        });
                        match field_type {
                            7 => { if p.name.is_empty() { p.name = val; } }         // NAME_FULL
                            9 => { if p.email.is_empty() { p.email = val; } }       // EMAIL_ADDRESS
                            14 => { if p.phone.is_empty() { p.phone = val; } }      // PHONE_HOME_WHOLE_NUMBER
                            77 | 30 => { if p.address.is_empty() { p.address = val; } } // ADDRESS_HOME_STREET_ADDRESS / LINE1
                            33 => { if p.city.is_empty() { p.city = val; } }        // ADDRESS_HOME_CITY
                            34 => { if p.state.is_empty() { p.state = val; } }      // ADDRESS_HOME_STATE
                            35 => { if p.postal.is_empty() { p.postal = val; } }    // ADDRESS_HOME_ZIP
                            _ => {}
                        }
                    }
                }
            }
        }

        // Legacy table fallback
        if by_guid.is_empty() {
            if let Ok(mut stmt) = conn.prepare("SELECT guid, street_address, city, state, zipcode FROM autofill_profiles") {
                if let Ok(rows) = stmt.query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0).unwrap_or_default(),
                        r.get::<_, String>(1).unwrap_or_default(),
                        r.get::<_, String>(2).unwrap_or_default(),
                        r.get::<_, String>(3).unwrap_or_default(),
                        r.get::<_, String>(4).unwrap_or_default(),
                    ))
                }) {
                    for (guid, address, city, state, postal) in rows.flatten() {
                        if !guid.is_empty() {
                            by_guid.insert(guid, AutofillProfile {
                                id: 0,
                                name: String::new(),
                                email: String::new(),
                                phone: String::new(),
                                address: address.trim().into(),
                                city: city.trim().into(),
                                state: state.trim().into(),
                                postal: postal.trim().into(),
                            });
                        }
                    }
                }
            }
            for (q, field) in [
                ("SELECT guid, full_name FROM autofill_profile_names WHERE length(full_name) >= 2", "name"),
                ("SELECT guid, email FROM autofill_profile_emails WHERE length(email) >= 2", "email"),
                ("SELECT guid, number FROM autofill_profile_phones WHERE length(number) >= 2", "phone"),
            ] {
                if let Ok(mut stmt) = conn.prepare(q) {
                    if let Ok(rows) = stmt.query_map([], |r| {
                        Ok((r.get::<_, String>(0).unwrap_or_default(), r.get::<_, String>(1).unwrap_or_default()))
                    }) {
                        for (guid, val) in rows.flatten() {
                            if let Some(p) = by_guid.get_mut(&guid) {
                                match field {
                                    "name" if p.name.is_empty() => p.name = val.trim().into(),
                                    "email" if p.email.is_empty() => p.email = val.trim().into(),
                                    "phone" if p.phone.is_empty() => p.phone = val.trim().into(),
                                    _ => {}
                                }
                            }
                        }
                    }
                }
            }
        }

        let mut profiles: Vec<AutofillProfile> = by_guid
            .into_values()
            .filter(|p| !p.name.is_empty() || !p.email.is_empty() || !p.phone.is_empty() || !p.address.is_empty())
            .collect();

        // Fallback: if no structured address profile exists, collect sensitive `autofill` form entries
        let mut fallback = AutofillProfile {
            id: 0,
            name: String::new(),
            email: String::new(),
            phone: String::new(),
            address: String::new(),
            city: String::new(),
            state: String::new(),
            postal: String::new(),
        };
        let mut terms: Vec<String> = Vec::new();
        for p in &profiles {
            for field in [&p.name, &p.email, &p.phone, &p.address] {
                if field.len() >= 2 && !terms.iter().any(|x| x.eq_ignore_ascii_case(field)) {
                    terms.push(field.clone());
                }
            }
        }
        if let Ok(mut stmt) = conn.prepare(
            "SELECT lower(name), value FROM autofill WHERE length(value) >= 3 AND (lower(name) LIKE '%email%' OR lower(name) LIKE '%phone%' OR lower(name) LIKE '%tel%' OR lower(name) LIKE '%address%' OR lower(name) LIKE '%street%' OR lower(name) LIKE '%full%name%' OR lower(name) LIKE '%zip%' OR lower(name) LIKE '%postal%' OR lower(name) LIKE '%city%')",
        ) {
            if let Ok(rows) = stmt.query_map([], |r| {
                Ok((r.get::<_, String>(0).unwrap_or_default(), r.get::<_, String>(1).unwrap_or_default()))
            }) {
                for (k, raw_v) in rows.flatten() {
                    let v = raw_v.trim().to_string();
                    if v.len() < 3 { continue; }
                    if !terms.iter().any(|x| x.eq_ignore_ascii_case(&v)) {
                        terms.push(v.clone());
                    }
                    if k.contains("email") && fallback.email.is_empty() { fallback.email = v; }
                    else if (k.contains("phone") || k.contains("tel")) && fallback.phone.is_empty() { fallback.phone = v; }
                    else if (k.contains("address") || k.contains("street")) && fallback.address.is_empty() { fallback.address = v; }
                    else if k.contains("name") && fallback.name.is_empty() { fallback.name = v; }
                    else if k.contains("city") && fallback.city.is_empty() { fallback.city = v; }
                    else if (k.contains("zip") || k.contains("postal")) && fallback.postal.is_empty() { fallback.postal = v; }
                }
            }
        }
        if profiles.is_empty()
            && (!fallback.name.is_empty() || !fallback.email.is_empty() || !fallback.phone.is_empty() || !fallback.address.is_empty())
        {
            profiles.push(fallback);
        }
        Ok((profiles, terms))
    })
}

pub fn load_autofill_profiles() -> Vec<AutofillProfile> {
    let mut items: Vec<AutofillProfile> = fs::read_to_string(app_dir().join("autofill.json"))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    let mut next = items.iter().map(|p| p.id).max().unwrap_or(0) + 1;
    for p in &mut items {
        if p.id == 0 {
            p.id = next;
            next += 1;
        }
    }
    items
}

pub fn save_autofill_profiles(items: &[AutofillProfile]) {
    let _ = fs::create_dir_all(app_dir());
    if let Ok(s) = serde_json::to_string_pretty(items) {
        let tmp = app_dir().join("autofill.json.tmp");
        if fs::write(&tmp, s).is_ok() {
            let _ = fs::rename(&tmp, app_dir().join("autofill.json"));
        }
    }
}

pub fn merge_autofill_profiles(into: &mut Vec<AutofillProfile>, incoming: Vec<AutofillProfile>) -> usize {
    let mut next = into.iter().map(|p| p.id).max().unwrap_or(0) + 1;
    let mut added = 0;
    for mut p in incoming {
        let dup = into.iter().any(|x| {
            x.name.eq_ignore_ascii_case(&p.name)
                && x.email.eq_ignore_ascii_case(&p.email)
                && x.address.eq_ignore_ascii_case(&p.address)
                && x.phone == p.phone
        });
        if !dup && (!p.name.is_empty() || !p.email.is_empty() || !p.phone.is_empty() || !p.address.is_empty()) {
            p.id = next;
            next += 1;
            into.push(p);
            added += 1;
        }
    }
    added
}

/// Parses Chromium's `Default/Sessions/Session_*` (and `Tabs_*`) SNSS binary files to recover open tabs.
pub fn import_chromium_open_tabs(sessions_dir: &std::path::Path) -> Result<Vec<OpenTab>, String> {
    let entries = fs::read_dir(sessions_dir).map_err(|e| format!("read Sessions dir: {e}"))?;
    let mut session_files: Vec<(std::time::SystemTime, PathBuf, bool)> = Vec::new();
    for e in entries.flatten() {
        let path = e.path();
        if !path.is_file() {
            continue;
        }
        let name = e.file_name().to_string_lossy().to_string();
        let is_session = name.starts_with("Session_");
        let is_tabs = name.starts_with("Tabs_");
        if is_session || is_tabs {
            let mtime = e
                .metadata()
                .and_then(|m| m.modified())
                .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
            session_files.push((mtime, path, is_session));
        }
    }
    // Prefer newest Session_* first, then newest Tabs_*
    session_files.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| b.0.cmp(&a.0)));
    if session_files.is_empty() {
        return Ok(Vec::new());
    }
    let mut tabs: Vec<OpenTab> = Vec::new();
    for (_, path, _) in session_files.into_iter().take(2) {
        let tmp = std::env::temp_dir().join(format!("imc-sb-snss-{}-{}.bin", std::process::id(), rand_tag()));
        if fs::copy(&path, &tmp).is_err() {
            continue;
        }
        let bytes = fs::read(&tmp).unwrap_or_default();
        let _ = fs::remove_file(&tmp);
        if bytes.is_empty() {
            continue;
        }
        let parsed = parse_snss_bytes(&bytes);
        for t in parsed {
            if !tabs.iter().any(|x| x.url == t.url) {
                tabs.push(t);
            }
        }
        if !tabs.is_empty() {
            break;
        }
    }
    Ok(tabs)
}

/// Parses raw Chromium SNSS bytes (`UpdateTabNavigation` commands 6 and 1) into unique http/https tabs.
pub fn parse_snss_bytes(bytes: &[u8]) -> Vec<OpenTab> {
    if bytes.len() < 8 || &bytes[0..4] != b"SNSS" {
        return Vec::new();
    }
    let mut by_tab: std::collections::BTreeMap<i32, (i32, OpenTab)> = std::collections::BTreeMap::new();
    let mut pos = 8usize;
    while pos + 3 <= bytes.len() {
        let cmd_size = u16::from_le_bytes([bytes[pos], bytes[pos + 1]]) as usize;
        pos += 2;
        if cmd_size == 0 || pos + cmd_size > bytes.len() {
            break;
        }
        let cmd_id = bytes[pos];
        let payload = &bytes[pos + 1..pos + cmd_size];
        pos += cmd_size;
        // 6 = Session UpdateTabNavigation, 1 = Tabs UpdateTabNavigation
        if (cmd_id == 6 || cmd_id == 1) && payload.len() >= 16 {
            let p_len = u32::from_le_bytes([payload[0], payload[1], payload[2], payload[3]]) as usize;
            if 4 + p_len <= payload.len() && p_len >= 16 {
                let p = &payload[4..4 + p_len];
                let tab_id = i32::from_le_bytes([p[0], p[1], p[2], p[3]]);
                let nav_idx = i32::from_le_bytes([p[4], p[5], p[6], p[7]]);
                let url_len = u32::from_le_bytes([p[8], p[9], p[10], p[11]]) as usize;
                let url_start = 12usize;
                let url_end = url_start.saturating_add(url_len);
                if url_end <= p.len() {
                    let url = String::from_utf8_lossy(&p[url_start..url_end]).trim().to_string();
                    if url.starts_with("http://") || url.starts_with("https://") {
                        // Pickle aligns strings to 4-byte boundary
                        let aligned_after_url = (url_end + 3) & !3;
                        let mut title = String::new();
                        if aligned_after_url + 4 <= p.len() {
                            let title_chars = u32::from_le_bytes([
                                p[aligned_after_url],
                                p[aligned_after_url + 1],
                                p[aligned_after_url + 2],
                                p[aligned_after_url + 3],
                            ]) as usize;
                            let t_start = aligned_after_url + 4;
                            let t_bytes = title_chars.saturating_mul(2);
                            if title_chars <= 512 && t_start + t_bytes <= p.len() {
                                let u16s: Vec<u16> = p[t_start..t_start + t_bytes]
                                    .chunks_exact(2)
                                    .map(|c| u16::from_le_bytes([c[0], c[1]]))
                                    .collect();
                                title = String::from_utf16_lossy(&u16s).trim().to_string();
                            }
                        }
                        let replace = match by_tab.get(&tab_id) {
                            Some((prev_idx, _)) => nav_idx >= *prev_idx,
                            None => true,
                        };
                        if replace {
                            by_tab.insert(tab_id, (nav_idx, OpenTab { title, url }));
                        }
                    }
                }
            }
        }
    }
    let mut out = Vec::new();
    for (_, (_, tab)) in by_tab {
        if !out.iter().any(|x: &OpenTab| x.url == tab.url) {
            out.push(tab);
        }
    }
    out
}

/// Pure-Rust LZ4 block decompressor for Firefox's `mozLz40\0` sessionstore files.
fn moz_lz4_decompress(bytes: &[u8]) -> Option<Vec<u8>> {
    if bytes.len() < 12 || &bytes[0..8] != b"mozLz40\0" {
        return None;
    }
    let expected = u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]) as usize;
    let src = &bytes[12..];
    let mut out = Vec::with_capacity(expected.min(32 * 1024 * 1024));
    let mut i = 0usize;
    while i < src.len() {
        let token = src[i];
        i += 1;
        let mut lit_len = (token >> 4) as usize;
        if lit_len == 15 {
            while i < src.len() {
                let b = src[i];
                i += 1;
                lit_len += b as usize;
                if b != 255 {
                    break;
                }
            }
        }
        if i + lit_len > src.len() {
            break;
        }
        out.extend_from_slice(&src[i..i + lit_len]);
        i += lit_len;
        if i + 2 > src.len() {
            break;
        }
        let offset = u16::from_le_bytes([src[i], src[i + 1]]) as usize;
        i += 2;
        if offset == 0 || offset > out.len() {
            return None;
        }
        let mut match_len = (token & 0x0f) as usize + 4;
        if (token & 0x0f) == 15 {
            while i < src.len() {
                let b = src[i];
                i += 1;
                match_len += b as usize;
                if b != 255 {
                    break;
                }
            }
        }
        for _ in 0..match_len {
            let b = out[out.len() - offset];
            out.push(b);
        }
    }
    Some(out)
}

pub fn import_firefox_open_tabs(session_path: &std::path::Path) -> Result<Vec<OpenTab>, String> {
    let raw = fs::read(session_path).map_err(|e| format!("read firefox session: {e}"))?;
    let json_bytes = if raw.starts_with(b"mozLz40\0") {
        moz_lz4_decompress(&raw).ok_or_else(|| "failed to decompress mozLz40 session".to_string())?
    } else {
        raw
    };
    let text = String::from_utf8_lossy(&json_bytes);
    let val: Value = serde_json::from_str(&text).map_err(|e| format!("parse firefox session: {e}"))?;
    let mut out = Vec::new();
    for win in val["windows"].as_array().into_iter().flatten() {
        for tab in win["tabs"].as_array().into_iter().flatten() {
            let entries = match tab["entries"].as_array() {
                Some(a) if !a.is_empty() => a,
                _ => continue,
            };
            let idx = tab["index"].as_u64().unwrap_or(entries.len() as u64).saturating_sub(1) as usize;
            let entry = entries.get(idx).or_else(|| entries.last());
            if let Some(e) = entry {
                let url = e["url"].as_str().unwrap_or("").trim().to_string();
                let title = e["title"].as_str().unwrap_or("").trim().to_string();
                if (url.starts_with("http://") || url.starts_with("https://"))
                    && !out.iter().any(|x: &OpenTab| x.url == url)
                {
                    out.push(OpenTab { title, url });
                }
            }
        }
    }
    Ok(out)
}

pub fn import_firefox_places(path: &std::path::Path, history_limit: usize) -> Result<(Vec<Bookmark>, Vec<HistoryEntry>), String> {
    with_temp_db(path, |conn| {
        let mut bookmarks = Vec::new();
        if let Ok(mut stmt) = conn.prepare(
            "SELECT COALESCE(b.title, p.title, ''), p.url FROM moz_bookmarks b JOIN moz_places p ON b.fk = p.id WHERE b.type = 1 AND p.url LIKE 'http%'",
        ) {
            if let Ok(rows) = stmt.query_map([], |r| {
                Ok(Bookmark {
                    id: 0,
                    title: r.get::<_, String>(0).unwrap_or_default(),
                    url: r.get::<_, String>(1).unwrap_or_default(),
                    folder: "Firefox".into(),
                    created_at: 0,
                })
            }) {
                bookmarks.extend(rows.filter_map(Result::ok));
            }
        }
        let mut history = Vec::new();
        if let Ok(mut stmt) = conn.prepare(
            "SELECT COALESCE(title, ''), url, COALESCE(last_visit_date, 0) FROM moz_places WHERE url LIKE 'http%' ORDER BY last_visit_date DESC LIMIT ?1",
        ) {
            if let Ok(rows) = stmt.query_map([history_limit as i64], |r| {
                Ok(HistoryEntry {
                    title: r.get::<_, String>(0).unwrap_or_default(),
                    url: r.get::<_, String>(1).unwrap_or_default(),
                    visited_at: r.get::<_, i64>(2).unwrap_or(0).max(0) as u64,
                    visit_count: 1,
                })
            }) {
                history.extend(rows.filter_map(Result::ok));
            }
        }
        Ok((bookmarks, history))
    })
}

pub fn load_history() -> Vec<HistoryEntry> {
    fs::read_to_string(app_dir().join("history.json"))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save_history(items: &[HistoryEntry]) {
    let _ = fs::create_dir_all(app_dir());
    if let Ok(s) = serde_json::to_string_pretty(items) {
        let _ = fs::write(app_dir().join("history.json"), s);
    }
}

pub fn merge_history(into: &mut Vec<HistoryEntry>, incoming: Vec<HistoryEntry>) -> usize {
    let mut added = 0;
    for h in incoming {
        if (h.url.starts_with("http://") || h.url.starts_with("https://"))
            && !into.iter().any(|x| x.url == h.url)
        {
            into.push(h);
            added += 1;
        }
    }
    added
}

pub fn record_visit(url: &str, title: &str) {
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return;
    }
    if url.starts_with("https://imc-ui.local") {
        return;
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let mut list = load_history();
    if let Some(existing) = list.iter_mut().find(|h| h.url == url) {
        existing.visit_count = existing.visit_count.saturating_add(1);
        existing.visited_at = now;
        if !title.trim().is_empty() {
            existing.title = title.trim().to_string();
        }
    } else {
        list.insert(0, HistoryEntry {
            title: if title.trim().is_empty() { url.to_string() } else { title.trim().to_string() },
            url: url.to_string(),
            visited_at: now,
            visit_count: 1,
        });
        if list.len() > 1000 {
            list.truncate(1000);
        }
    }
    save_history(&list);
}

/// Computes the top `limit` most frequent sites grouped by normalized domain.
pub fn top_sites(limit: usize) -> Vec<(String, String, String, u64)> {
    let history = load_history();
    let mut by_host: std::collections::HashMap<String, (String, String, u64)> = std::collections::HashMap::new();
    for h in history {
        let host = crate::rules::normalize_host(&h.url);
        if host.is_empty() || host == "localhost" || host == "imc-ui.local" || host == "127.0.0.1" {
            continue;
        }
        let count = h.visit_count.max(1);
        let entry = by_host.entry(host.clone()).or_insert_with(|| {
            let label = if h.title.trim().is_empty() { host.clone() } else { h.title.trim().to_string() };
            (label, h.url.clone(), 0)
        });
        entry.2 = entry.2.saturating_add(count);
    }
    let mut ranked: Vec<(String, String, String, u64)> = by_host
        .into_iter()
        .map(|(host, (title, url, count))| (host, title, url, count))
        .collect();
    ranked.sort_by(|a, b| b.3.cmp(&a.3).then_with(|| a.0.cmp(&b.0)));

    let fallbacks = [
        ("twitch.tv", "Twitch", "https://twitch.tv"),
        ("youtube.com", "YouTube", "https://youtube.com"),
        ("kick.com", "Kick", "https://kick.com"),
        ("github.com", "GitHub", "https://github.com"),
        ("reddit.com", "Reddit", "https://reddit.com"),
        ("minecraft.wiki", "Minecraft Wiki", "https://minecraft.wiki"),
        ("modrinth.com", "Modrinth", "https://modrinth.com"),
        ("curseforge.com", "CurseForge", "https://curseforge.com"),
        ("wikipedia.org", "Wikipedia", "https://wikipedia.org"),
        ("obsproject.com", "OBS Studio", "https://obsproject.com"),
    ];
    for (host, title, url) in fallbacks {
        if ranked.len() >= limit {
            break;
        }
        if !ranked.iter().any(|r| r.0 == host) {
            ranked.push((host.into(), title.into(), url.into(), 0));
        }
    }
    ranked.truncate(limit);
    ranked
}

pub fn load_bookmarks() -> Vec<Bookmark> {
    let mut items: Vec<Bookmark> = fs::read_to_string(app_dir().join("bookmarks.json"))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    ensure_bookmark_ids(&mut items);
    items
}

pub fn ensure_bookmark_ids(items: &mut [Bookmark]) {
    let mut next = items.iter().map(|b| b.id).max().unwrap_or(0) + 1;
    for b in items {
        if b.id == 0 {
            b.id = next;
            next += 1;
        }
    }
}

pub fn save_bookmarks(items: &[Bookmark]) {
    let _ = fs::create_dir_all(app_dir());
    if let Ok(s) = serde_json::to_string_pretty(items) {
        let tmp = app_dir().join("bookmarks.json.tmp");
        if fs::write(&tmp, s).is_ok() {
            let _ = fs::rename(&tmp, app_dir().join("bookmarks.json"));
        }
    }
}

pub fn merge_bookmarks(into: &mut Vec<Bookmark>, incoming: Vec<Bookmark>) -> usize {
    ensure_bookmark_ids(into);
    let mut next = into.iter().map(|b| b.id).max().unwrap_or(0) + 1;
    let mut added = 0;
    for mut b in incoming {
        if (b.url.starts_with("http://") || b.url.starts_with("https://"))
            && !into.iter().any(|x| x.url == b.url)
        {
            b.id = next;
            next += 1;
            into.push(b);
            added += 1;
        }
    }
    added
}

pub fn add_bookmark(into: &mut Vec<Bookmark>, title: String, url: String, folder: String) -> Bookmark {
    ensure_bookmark_ids(into);
    let next = into.iter().map(|b| b.id).max().unwrap_or(0) + 1;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let bm = Bookmark {
        id: next,
        title: if title.trim().is_empty() { url.clone() } else { title.trim().to_string() },
        url: url.trim().to_string(),
        folder: folder.trim().trim_matches('/').to_string(),
        created_at: now,
    };
    into.push(bm.clone());
    bm
}

pub fn update_bookmark(into: &mut [Bookmark], id: u64, title: String, url: String, folder: String) -> bool {
    if let Some(b) = into.iter_mut().find(|x| x.id == id) {
        b.title = if title.trim().is_empty() { url.trim().to_string() } else { title.trim().to_string() };
        b.url = url.trim().to_string();
        b.folder = folder.trim().trim_matches('/').to_string();
        true
    } else {
        false
    }
}

pub fn delete_bookmark(into: &mut Vec<Bookmark>, id: u64) -> bool {
    let before = into.len();
    into.retain(|b| b.id != id);
    into.len() < before
}

pub fn move_bookmark(into: &mut [Bookmark], id: u64, delta: i32) -> bool {
    let Some(idx) = into.iter().position(|b| b.id == id) else { return false };
    let target = idx as i32 + delta;
    if target < 0 || target as usize >= into.len() {
        return false;
    }
    into.swap(idx, target as usize);
    true
}

pub fn rename_folder(into: &mut [Bookmark], old_name: &str, new_name: &str) -> usize {
    let old_n = old_name.trim().trim_matches('/');
    let new_n = new_name.trim().trim_matches('/');
    if old_n.is_empty() || new_n.is_empty() || old_n == new_n {
        return 0;
    }
    let prefix = format!("{old_n}/");
    let mut changed = 0;
    for b in into {
        if b.folder == old_n {
            b.folder = new_n.to_string();
            changed += 1;
        } else if let Some(rest) = b.folder.strip_prefix(&prefix) {
            b.folder = format!("{new_n}/{rest}");
            changed += 1;
        }
    }
    changed
}

pub fn delete_folder(into: &mut [Bookmark], folder: &str) -> usize {
    let target = folder.trim().trim_matches('/');
    if target.is_empty() {
        return 0;
    }
    let prefix = format!("{target}/");
    let mut moved = 0;
    for b in into {
        if b.folder == target || b.folder.starts_with(&prefix) {
            b.folder.clear();
            moved += 1;
        }
    }
    moved
}

pub fn export_bookmarks_html(items: &[Bookmark]) -> String {
    let esc = |s: &str| {
        s.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('"', "&quot;")
    };
    let mut groups: std::collections::BTreeMap<String, Vec<&Bookmark>> = std::collections::BTreeMap::new();
    for b in items {
        groups.entry(b.folder.clone()).or_default().push(b);
    }
    let mut out = String::from(
        "<!DOCTYPE NETSCAPE-Bookmark-file-1>\n<META HTTP-EQUIV=\"Content-Type\" CONTENT=\"text/html; charset=UTF-8\">\n<TITLE>IMC SafeBrowse Bookmarks</TITLE>\n<H1>Bookmarks</H1>\n<DL><p>\n",
    );
    if let Some(root) = groups.remove("") {
        for b in root {
            out.push_str(&format!("    <DT><A HREF=\"{}\">{}</A>\n", esc(&b.url), esc(&b.title)));
        }
    }
    for (folder, list) in groups {
        out.push_str(&format!("    <DT><H3>{}</H3>\n    <DL><p>\n", esc(&folder)));
        for b in list {
            out.push_str(&format!("        <DT><A HREF=\"{}\">{}</A>\n", esc(&b.url), esc(&b.title)));
        }
        out.push_str("    </DL><p>\n");
    }
    out.push_str("</DL><p>\n");
    out
}

pub fn parse_bookmarks_auto(text: &str) -> Vec<Bookmark> {
    let t = text.trim_start_matches('\u{feff}').trim_start();
    if t.starts_with('{') {
        parse_chrome_bookmarks_json(t)
    } else {
        parse_netscape_html(t)
    }
}

pub fn parse_chrome_bookmarks_json(text: &str) -> Vec<Bookmark> {
    fn walk(v: &Value, folder: &str, out: &mut Vec<Bookmark>) {
        match v["type"].as_str() {
            Some("url") => out.push(Bookmark {
                id: 0,
                title: v["name"].as_str().unwrap_or("").into(),
                url: v["url"].as_str().unwrap_or("").into(),
                folder: folder.into(),
                created_at: 0,
            }),
            Some("folder") => {
                let name = v["name"].as_str().unwrap_or("");
                let next = if folder.is_empty() {
                    name.to_string()
                } else {
                    format!("{folder}/{name}")
                };
                for c in v["children"].as_array().into_iter().flatten() {
                    walk(c, &next, out);
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    if let Ok(v) = serde_json::from_str::<Value>(text) {
        if let Some(roots) = v["roots"].as_object() {
            for r in roots.values() {
                if r.is_object() {
                    walk(r, "", &mut out);
                }
            }
        }
    }
    out
}

pub fn parse_netscape_html(html: &str) -> Vec<Bookmark> {
    let lower = html.to_ascii_lowercase();
    let mut out = Vec::new();
    let mut stack: Vec<String> = Vec::new();
    let mut pending: Option<String> = None;
    let mut i = 0;
    while let Some(p) = lower[i..].find('<') {
        let s = i + p;
        let Some(e) = lower[s..].find('>') else { break };
        let tag = &lower[s + 1..s + e];
        let after = s + e + 1;
        if tag.starts_with("h3") {
            let end = lower[after..].find("</h3").map_or(lower.len(), |x| after + x);
            pending = Some(decode_html(&html[after..end]));
            i = end;
        } else if tag.starts_with("dl") {
            stack.push(pending.take().unwrap_or_default());
            i = after;
        } else if tag.starts_with("/dl") {
            stack.pop();
            i = after;
        } else if tag.starts_with("a ") {
            let end = lower[after..].find("</a").map_or(lower.len(), |x| after + x);
            if let Some(url) = html_attr(&html[s + 1..s + e], "href") {
                let folder = stack
                    .iter()
                    .filter(|f| !f.is_empty())
                    .cloned()
                    .collect::<Vec<_>>()
                    .join("/");
                out.push(Bookmark {
                    id: 0,
                    title: decode_html(&html[after..end]),
                    url: decode_html(&url),
                    folder,
                    created_at: 0,
                });
            }
            i = end;
        } else {
            i = after;
        }
    }
    out
}

fn html_attr(tag: &str, name: &str) -> Option<String> {
    let l = tag.to_ascii_lowercase();
    let k = l.find(&format!("{name}=\""))? + name.len() + 2;
    let end = tag[k..].find('"')?;
    Some(tag[k..k + end].to_string())
}

fn decode_html(s: &str) -> String {
    s.replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

/// RFC-4180 aware CSV line splitter supporting quoted fields with embedded commas & escaped quotes.
pub fn split_csv_line(line: &str) -> Vec<String> {
    let mut fields = Vec::new();
    let mut cur = String::new();
    let mut chars = line.chars().peekable();
    let mut in_quotes = false;
    while let Some(c) = chars.next() {
        if in_quotes {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    cur.push('"');
                } else {
                    in_quotes = false;
                }
            } else {
                cur.push(c);
            }
        } else if c == '"' {
            in_quotes = true;
        } else if c == ',' {
            fields.push(cur);
            cur = String::new();
        } else {
            cur.push(c);
        }
    }
    fields.push(cur);
    fields
}

/// Imports Chrome/Edge/Brave/Firefox password CSV (`name,url,username,password`) and encrypts passwords with DPAPI.
pub fn parse_passwords_csv(csv: &str) -> Vec<SavedLogin> {
    let mut lines = csv.trim_start_matches('\u{feff}').lines();
    let Some(header_line) = lines.next() else {
        return Vec::new();
    };
    let headers: Vec<String> = split_csv_line(header_line)
        .into_iter()
        .map(|h| h.trim().to_ascii_lowercase())
        .collect();
    let col = |names: &[&str]| headers.iter().position(|h| names.contains(&h.as_str()));
    let c_name = col(&["name", "title"]);
    let c_url = col(&["url", "login_uri"]);
    let c_user = col(&["username", "login_username"]);
    let c_pass = col(&["password", "login_password"]);
    let (Some(i_url), Some(i_user), Some(i_pass)) = (c_url, c_user, c_pass) else {
        return Vec::new();
    };

    let mut out = Vec::new();
    for line in lines {
        if line.trim().is_empty() {
            continue;
        }
        let cols = split_csv_line(line);
        let url = cols.get(i_url).map(|s| s.trim().to_string()).unwrap_or_default();
        let username = cols.get(i_user).map(|s| s.trim().to_string()).unwrap_or_default();
        let password = cols.get(i_pass).map(|s| s.to_string()).unwrap_or_default();
        if url.is_empty() || password.is_empty() {
            continue;
        }
        let name = c_name
            .and_then(|i| cols.get(i))
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| url.clone());
        out.push(SavedLogin {
            name,
            url,
            username,
            password_enc: dpapi::protect_secret(&password),
        });
    }
    out
}

/// Imports autofill profiles CSV and returns extracted sensitive terms suitable for Stream Safe `redact_terms`.
pub fn parse_autofill_csv(csv: &str) -> (Vec<AutofillProfile>, Vec<String>) {
    let mut lines = csv.trim_start_matches('\u{feff}').lines();
    let Some(header_line) = lines.next() else {
        return (Vec::new(), Vec::new());
    };
    let headers: Vec<String> = split_csv_line(header_line)
        .into_iter()
        .map(|h| h.trim().to_ascii_lowercase())
        .collect();
    let col = |names: &[&str]| headers.iter().position(|h| names.contains(&h.as_str()));
    let c_name = col(&["name", "full_name", "fullname"]);
    let c_email = col(&["email", "e-mail"]);
    let c_phone = col(&["phone", "tel", "telephone"]);
    let c_addr = col(&["address", "street", "street_address"]);
    let c_city = col(&["city"]);
    let c_zip = col(&["zip", "postal", "postal_code"]);

    let mut profiles = Vec::new();
    let mut terms = Vec::new();
    for line in lines {
        if line.trim().is_empty() {
            continue;
        }
        let cols = split_csv_line(line);
        let get = |idx: Option<usize>| idx.and_then(|i| cols.get(i)).map(|s| s.trim().to_string()).unwrap_or_default();
        let p = AutofillProfile {
            id: 0,
            name: get(c_name),
            email: get(c_email),
            phone: get(c_phone),
            address: get(c_addr),
            city: get(c_city),
            state: String::new(),
            postal: get(c_zip),
        };
        for field in [&p.name, &p.email, &p.phone, &p.address] {
            if field.len() >= 2 && !terms.iter().any(|t: &String| t.eq_ignore_ascii_case(field)) {
                terms.push(field.clone());
            }
        }
        if !p.name.is_empty() || !p.address.is_empty() || !p.email.is_empty() || !p.phone.is_empty() {
            profiles.push(p);
        }
    }
    (profiles, terms)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imports_chrome_bookmarks_json() {
        let j = r#"{"roots":{"bookmark_bar":{"type":"folder","name":"Bar","children":[{"type":"url","name":"Twitch","url":"https://twitch.tv"}]}}}"#;
        let b = parse_bookmarks_auto(j);
        assert_eq!(b.len(), 1);
        assert_eq!(b[0].folder, "Bar");
    }

    #[test]
    fn imports_netscape_html() {
        let h = r#"<DL><DT><H3>Stream</H3><DL><DT><A HREF="https://obsproject.com">OBS</A></DL></DL>"#;
        let b = parse_bookmarks_auto(h);
        assert_eq!(b.len(), 1);
        assert_eq!(b[0].folder, "Stream");
    }

    #[test]
    fn imports_passwords_csv_dpapi_encrypted() {
        let csv = "name,url,username,password\nTwitch,https://twitch.tv,casey,\"p@ss,word!\"\n";
        let logins = parse_passwords_csv(csv);
        assert_eq!(logins.len(), 1);
        assert_eq!(logins[0].username, "casey");
        assert_ne!(logins[0].password_enc, "p@ss,word!");
        assert_eq!(dpapi::unprotect_secret(&logins[0].password_enc), "p@ss,word!");
    }

    #[test]
    fn imports_autofill_csv_and_redact_terms() {
        let csv = "name,email,phone,address,city,zip\n\"Casey Example\",casey@example.com,(555) 123-4567,\"123 Main St\",Austin,78701\n";
        let (profiles, terms) = parse_autofill_csv(csv);
        assert_eq!(profiles.len(), 1);
        assert!(terms.contains(&"Casey Example".to_string()));
        assert!(terms.contains(&"123 Main St".to_string()));
    }

    #[test]
    fn bookmark_crud_folders_and_html_export() {
        let mut list = Vec::new();
        let a = add_bookmark(&mut list, "Twitch".into(), "https://twitch.tv".into(), "".into());
        let b = add_bookmark(&mut list, "OBS".into(), "https://obsproject.com".into(), "Stream".into());
        assert_eq!(list.len(), 2);
        assert!(update_bookmark(&mut list, b.id, "OBS Studio".into(), "https://obsproject.com".into(), "Stream/Tools".into()));
        assert_eq!(rename_folder(&mut list, "Stream", "Broadcast"), 1);
        assert_eq!(list[1].folder, "Broadcast/Tools");
        assert!(move_bookmark(&mut list, a.id, 1));
        assert_eq!(list[1].id, a.id);
        let html = export_bookmarks_html(&list);
        assert!(html.contains("Broadcast/Tools"));
        assert!(html.contains("https://obsproject.com"));
        assert_eq!(delete_folder(&mut list, "Broadcast"), 1);
        assert_eq!(list[0].folder, "");
        assert!(delete_bookmark(&mut list, a.id));
        assert_eq!(list.len(), 1);
    }

    #[test]
    fn parses_chromium_snss_open_tabs() {
        let mut buf = Vec::new();
        buf.extend_from_slice(b"SNSS");
        buf.extend_from_slice(&3u32.to_le_bytes());

        let url = b"https://example.com/live";
        let title_u16: Vec<u16> = "Example Live".encode_utf16().collect();
        let mut pickle = Vec::new();
        pickle.extend_from_slice(&42i32.to_le_bytes()); // tab_id
        pickle.extend_from_slice(&2i32.to_le_bytes()); // nav_idx
        pickle.extend_from_slice(&(url.len() as u32).to_le_bytes());
        pickle.extend_from_slice(url);
        while pickle.len() % 4 != 0 { pickle.push(0); }
        pickle.extend_from_slice(&(title_u16.len() as u32).to_le_bytes());
        for c in title_u16 { pickle.extend_from_slice(&c.to_le_bytes()); }

        let mut payload = Vec::new();
        payload.extend_from_slice(&(pickle.len() as u32).to_le_bytes());
        payload.extend_from_slice(&pickle);

        let cmd_size = (1 + payload.len()) as u16;
        buf.extend_from_slice(&cmd_size.to_le_bytes());
        buf.push(6u8); // UpdateTabNavigation
        buf.extend_from_slice(&payload);

        let tabs = parse_snss_bytes(&buf);
        assert_eq!(tabs.len(), 1);
        assert_eq!(tabs[0].url, "https://example.com/live");
        assert_eq!(tabs[0].title, "Example Live");
    }

    #[test]
    fn merges_autofill_profiles_without_duplicates() {
        let mut profiles = Vec::new();
        let p = AutofillProfile {
            id: 0,
            name: "Casey".into(),
            email: "casey@example.com".into(),
            phone: "555-0100".into(),
            address: "100 Oak Ln".into(),
            city: "Austin".into(),
            state: "TX".into(),
            postal: "78701".into(),
        };
        assert_eq!(merge_autofill_profiles(&mut profiles, vec![p.clone(), p]), 1);
        assert_eq!(profiles.len(), 1);
        assert_eq!(profiles[0].id, 1);
    }
}
