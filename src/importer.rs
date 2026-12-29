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
    pub title: String,
    pub url: String,
    #[serde(default)]
    pub folder: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct HistoryEntry {
    pub title: String,
    pub url: String,
    #[serde(default)]
    pub visited_at: u64,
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
    pub name: String,
    pub email: String,
    pub phone: String,
    pub address: String,
    pub city: String,
    pub postal: String,
}

/// Lists installed Chromium browsers whose default Bookmarks file exists.
pub fn detected_bookmark_files() -> Vec<(String, PathBuf)> {
    let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) else {
        return Vec::new();
    };
    [
        ("Chrome", "Google/Chrome/User Data/Default/Bookmarks"),
        ("Edge", "Microsoft/Edge/User Data/Default/Bookmarks"),
        ("Brave", "BraveSoftware/Brave-Browser/User Data/Default/Bookmarks"),
        ("Vivaldi", "Vivaldi/User Data/Default/Bookmarks"),
    ]
    .iter()
    .map(|(n, p)| (n.to_string(), local.join(p)))
    .filter(|(_, p)| p.is_file())
    .collect()
}

pub fn load_bookmarks() -> Vec<Bookmark> {
    fs::read_to_string(app_dir().join("bookmarks.json"))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save_bookmarks(items: &[Bookmark]) {
    let _ = fs::create_dir_all(app_dir());
    if let Ok(s) = serde_json::to_string_pretty(items) {
        let _ = fs::write(app_dir().join("bookmarks.json"), s);
    }
}

pub fn merge_bookmarks(into: &mut Vec<Bookmark>, incoming: Vec<Bookmark>) -> usize {
    let mut added = 0;
    for b in incoming {
        if (b.url.starts_with("http://") || b.url.starts_with("https://"))
            && !into.iter().any(|x| x.url == b.url)
        {
            into.push(b);
            added += 1;
        }
    }
    added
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
                title: v["name"].as_str().unwrap_or("").into(),
                url: v["url"].as_str().unwrap_or("").into(),
                folder: folder.into(),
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
                    title: decode_html(&html[after..end]),
                    url: decode_html(&url),
                    folder,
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
            name: get(c_name),
            email: get(c_email),
            phone: get(c_phone),
            address: get(c_addr),
            city: get(c_city),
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
}
