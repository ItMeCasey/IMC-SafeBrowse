//! Downloadable safe JSON Theme Extensions for IMC SafeBrowse.
//! Only allowlisted CSS custom properties and known `tab_shape` values are accepted — zero arbitrary CSS/JS injection.
use crate::config_io::app_dir;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

pub const ALLOWED_VARS: &[&str] = &[
    "--iron",
    "--iron-d",
    "--iron-dd",
    "--aqua",
    "--heat",
    "--rust",
    "--cream",
    "--muted",
    "--line",
];

pub const ALLOWED_SHAPES: &[&str] = &["folder", "pills", "chamfer", "underline"];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ThemePack {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_shape")]
    pub tab_shape: String,
    #[serde(default)]
    pub vars: BTreeMap<String, String>,
    #[serde(default)]
    pub builtin: bool,
}

fn default_shape() -> String {
    "folder".into()
}

pub fn themes_dir() -> PathBuf {
    app_dir().join("themes")
}

pub fn builtin_themes() -> Vec<ThemePack> {
    let mk_vars = |pairs: &[(&str, &str)]| -> BTreeMap<String, String> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    };
    vec![
        ThemePack {
            id: "imc-default".into(),
            name: "IMC Studio (Default)".into(),
            author: "ItMeCasey".into(),
            version: "1.0".into(),
            description: "Connected folder tabs with classic iron, aqua, heat & rust accents.".into(),
            tab_shape: "folder".into(),
            vars: mk_vars(&[
                ("--iron", "#222A2A"),
                ("--iron-d", "#1A2020"),
                ("--iron-dd", "#141919"),
                ("--aqua", "#4FBBBC"),
                ("--heat", "#F39120"),
                ("--rust", "#EC4624"),
                ("--cream", "#E2DAC2"),
                ("--muted", "#9aa39f"),
                ("--line", "#46504f"),
            ]),
            builtin: true,
        },
        ThemePack {
            id: "midnight-pills".into(),
            name: "Midnight Pills".into(),
            author: "ItMeCasey".into(),
            version: "1.0".into(),
            description: "Floating rounded pill tabs on deep obsidian with cyan highlights.".into(),
            tab_shape: "pills".into(),
            vars: mk_vars(&[
                ("--iron", "#181B22"),
                ("--iron-d", "#12151B"),
                ("--iron-dd", "#0D0F14"),
                ("--aqua", "#38BDF8"),
                ("--heat", "#F59E0B"),
                ("--rust", "#F43F5E"),
                ("--cream", "#E5E7EB"),
                ("--muted", "#8B95A5"),
                ("--line", "#2D3542"),
            ]),
            builtin: true,
        },
        ThemePack {
            id: "industrial-chamfer".into(),
            name: "Industrial Chamfer".into(),
            author: "ItMeCasey".into(),
            version: "1.0".into(),
            description: "Angled beveled tabs with dark gunmetal and crisp amber stripes.".into(),
            tab_shape: "chamfer".into(),
            vars: mk_vars(&[
                ("--iron", "#1F2226"),
                ("--iron-d", "#171A1D"),
                ("--iron-dd", "#111316"),
                ("--aqua", "#2DD4BF"),
                ("--heat", "#FB923C"),
                ("--rust", "#EF4444"),
                ("--cream", "#E7E5E4"),
                ("--muted", "#94A3B8"),
                ("--line", "#3B424A"),
            ]),
            builtin: true,
        },
        ThemePack {
            id: "minimal-slate".into(),
            name: "Minimal Slate".into(),
            author: "ItMeCasey".into(),
            version: "1.0".into(),
            description: "Slim underline tabs for maximum space and quiet focus.".into(),
            tab_shape: "underline".into(),
            vars: mk_vars(&[
                ("--iron", "#202124"),
                ("--iron-d", "#191A1D"),
                ("--iron-dd", "#131417"),
                ("--aqua", "#818CF8"),
                ("--heat", "#FBBF24"),
                ("--rust", "#F87171"),
                ("--cream", "#F1F5F9"),
                ("--muted", "#94A3B8"),
                ("--line", "#373A40"),
            ]),
            builtin: true,
        },
        ThemePack {
            id: "catppuccin-mocha".into(),
            name: "Catppuccin Mocha".into(),
            author: "ItMeCasey".into(),
            version: "1.0".into(),
            description: "Soothing pastel dark theme inspired by Catppuccin Mocha.".into(),
            tab_shape: "folder".into(),
            vars: mk_vars(&[
                ("--iron", "#1E1E2E"),
                ("--iron-d", "#181825"),
                ("--iron-dd", "#11111B"),
                ("--aqua", "#89DCEB"),
                ("--heat", "#FAB387"),
                ("--rust", "#F38BA8"),
                ("--cream", "#CDD6F4"),
                ("--muted", "#9399B2"),
                ("--line", "#45475A"),
            ]),
            builtin: true,
        },
        ThemePack {
            id: "dracula".into(),
            name: "Dracula".into(),
            author: "ItMeCasey".into(),
            version: "1.0".into(),
            description: "Classic vampire dark palette with purple, cyan & pink.".into(),
            tab_shape: "folder".into(),
            vars: mk_vars(&[
                ("--iron", "#282A36"),
                ("--iron-d", "#21222C"),
                ("--iron-dd", "#191A21"),
                ("--aqua", "#8BE9FD"),
                ("--heat", "#FFB86C"),
                ("--rust", "#FF5555"),
                ("--cream", "#F8F8F2"),
                ("--muted", "#6272A4"),
                ("--line", "#44475A"),
            ]),
            builtin: true,
        },
        ThemePack {
            id: "nord".into(),
            name: "Nord".into(),
            author: "ItMeCasey".into(),
            version: "1.0".into(),
            description: "Crisp arctic blue-grey palette with frost accents.".into(),
            tab_shape: "pills".into(),
            vars: mk_vars(&[
                ("--iron", "#2E3440"),
                ("--iron-d", "#272C36"),
                ("--iron-dd", "#20242C"),
                ("--aqua", "#88C0D0"),
                ("--heat", "#EBCB8B"),
                ("--rust", "#BF616A"),
                ("--cream", "#ECEFF4"),
                ("--muted", "#8F9BB3"),
                ("--line", "#4C566A"),
            ]),
            builtin: true,
        },
        ThemePack {
            id: "tokyo-night".into(),
            name: "Tokyo Night".into(),
            author: "ItMeCasey".into(),
            version: "1.0".into(),
            description: "Deep indigo night sky with electric blue & coral.".into(),
            tab_shape: "folder".into(),
            vars: mk_vars(&[
                ("--iron", "#1A1B26"),
                ("--iron-d", "#16161E"),
                ("--iron-dd", "#101016"),
                ("--aqua", "#7DCFFF"),
                ("--heat", "#FF9E64"),
                ("--rust", "#F7768E"),
                ("--cream", "#C0CAF5"),
                ("--muted", "#737AA2"),
                ("--line", "#3B4261"),
            ]),
            builtin: true,
        },
        ThemePack {
            id: "gruvbox-dark".into(),
            name: "Gruvbox Dark".into(),
            author: "ItMeCasey".into(),
            version: "1.0".into(),
            description: "Warm retro dark palette with earthy cream & amber.".into(),
            tab_shape: "chamfer".into(),
            vars: mk_vars(&[
                ("--iron", "#282828"),
                ("--iron-d", "#1D2021"),
                ("--iron-dd", "#141617"),
                ("--aqua", "#8EC07C"),
                ("--heat", "#FABD2F"),
                ("--rust", "#FB4934"),
                ("--cream", "#EBDBB2"),
                ("--muted", "#928374"),
                ("--line", "#504945"),
            ]),
            builtin: true,
        },
        ThemePack {
            id: "solarized-dark".into(),
            name: "Solarized Dark".into(),
            author: "ItMeCasey".into(),
            version: "1.0".into(),
            description: "Low-glare precision teal-slate with cyan & orange.".into(),
            tab_shape: "underline".into(),
            vars: mk_vars(&[
                ("--iron", "#073642"),
                ("--iron-d", "#002B36"),
                ("--iron-dd", "#001F27"),
                ("--aqua", "#2AA198"),
                ("--heat", "#CB4B16"),
                ("--rust", "#DC322F"),
                ("--cream", "#EEE8D5"),
                ("--muted", "#839496"),
                ("--line", "#586E75"),
            ]),
            builtin: true,
        },
        ThemePack {
            id: "one-dark-pro".into(),
            name: "One Dark Pro".into(),
            author: "ItMeCasey".into(),
            version: "1.0".into(),
            description: "Beloved VS Code dark theme with balanced blues & amber.".into(),
            tab_shape: "folder".into(),
            vars: mk_vars(&[
                ("--iron", "#282C34"),
                ("--iron-d", "#21252B"),
                ("--iron-dd", "#181A1F"),
                ("--aqua", "#61AFEF"),
                ("--heat", "#E5C07B"),
                ("--rust", "#E06C75"),
                ("--cream", "#ABB2BF"),
                ("--muted", "#7F848E"),
                ("--line", "#3E4451"),
            ]),
            builtin: true,
        },
        ThemePack {
            id: "monokai-pro".into(),
            name: "Monokai Pro".into(),
            author: "ItMeCasey".into(),
            version: "1.0".into(),
            description: "Rich espresso charcoal with vivid gold & coral.".into(),
            tab_shape: "chamfer".into(),
            vars: mk_vars(&[
                ("--iron", "#2D2A2E"),
                ("--iron-d", "#221F22"),
                ("--iron-dd", "#19181A"),
                ("--aqua", "#78DCE8"),
                ("--heat", "#FFD866"),
                ("--rust", "#FF6188"),
                ("--cream", "#FCFCFA"),
                ("--muted", "#939293"),
                ("--line", "#49464B"),
            ]),
            builtin: true,
        },
        ThemePack {
            id: "github-dark".into(),
            name: "GitHub Dark".into(),
            author: "ItMeCasey".into(),
            version: "1.0".into(),
            description: "Clean GitHub Dark Default charcoal with sky blue.".into(),
            tab_shape: "folder".into(),
            vars: mk_vars(&[
                ("--iron", "#161B22"),
                ("--iron-d", "#0D1117"),
                ("--iron-dd", "#090C10"),
                ("--aqua", "#58A6FF"),
                ("--heat", "#D29922"),
                ("--rust", "#F85149"),
                ("--cream", "#E6EDF3"),
                ("--muted", "#8B949E"),
                ("--line", "#30363D"),
            ]),
            builtin: true,
        },
        ThemePack {
            id: "rose-pine".into(),
            name: "Rosé Pine".into(),
            author: "ItMeCasey".into(),
            version: "1.0".into(),
            description: "Muted plum & pine dusk palette with rose & gold.".into(),
            tab_shape: "pills".into(),
            vars: mk_vars(&[
                ("--iron", "#1F1D2E"),
                ("--iron-d", "#191724"),
                ("--iron-dd", "#12101B"),
                ("--aqua", "#9CCFD8"),
                ("--heat", "#F6C177"),
                ("--rust", "#EB6F92"),
                ("--cream", "#E0DEF4"),
                ("--muted", "#908CAA"),
                ("--line", "#403D52"),
            ]),
            builtin: true,
        },
    ]
}

fn is_safe_color(v: &str) -> bool {
    let s = v.trim();
    if let Some(hex) = s.strip_prefix('#') {
        return matches!(hex.len(), 3 | 4 | 6 | 8) && hex.bytes().all(|b| b.is_ascii_hexdigit());
    }
    if (s.starts_with("rgb(") || s.starts_with("rgba(")) && s.ends_with(')') && s.len() <= 40 {
        return s
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'r' | b'g' | b'b' | b'a' | b'(' | b')' | b',' | b'.' | b' '));
    }
    false
}

fn sanitize_id(raw: &str) -> String {
    let s: String = raw
        .trim()
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '-' })
        .collect();
    let s = s.trim_matches('-').to_string();
    if s.is_empty() { "custom-theme".into() } else { s }
}

/// Validates and sanitizes a raw theme JSON payload.
pub fn parse_and_sanitize(json_text: &str) -> Result<ThemePack, String> {
    let mut t: ThemePack = serde_json::from_str(json_text).map_err(|e| format!("Invalid theme JSON: {e}"))?;
    t.id = sanitize_id(&t.id);
    t.name = t.name.trim().to_string();
    if t.name.is_empty() {
        return Err("Theme must include a non-empty name.".into());
    }
    let shape = t.tab_shape.trim().to_ascii_lowercase();
    t.tab_shape = if ALLOWED_SHAPES.contains(&shape.as_str()) {
        shape
    } else {
        "folder".into()
    };
    t.vars.retain(|k, v| ALLOWED_VARS.contains(&k.as_str()) && is_safe_color(v));
    t.builtin = false;
    Ok(t)
}

pub fn list_all_themes() -> Vec<ThemePack> {
    let mut out = builtin_themes();
    let dir = themes_dir();
    if let Ok(entries) = fs::read_dir(dir) {
        for e in entries.flatten() {
            let p = e.path();
            if p.extension().and_then(|s| s.to_str()) == Some("json") {
                if let Ok(txt) = fs::read_to_string(&p) {
                    if let Ok(t) = parse_and_sanitize(&txt) {
                        if !out.iter().any(|x| x.id == t.id) {
                            out.push(t);
                        }
                    }
                }
            }
        }
    }
    out
}

pub fn get_active_theme(active_id: &str) -> ThemePack {
    let all = list_all_themes();
    all.into_iter()
        .find(|t| t.id == active_id)
        .unwrap_or_else(|| builtin_themes().into_iter().next().unwrap())
}

pub fn install_from_json(json_text: &str) -> Result<ThemePack, String> {
    let t = parse_and_sanitize(json_text)?;
    if builtin_themes().iter().any(|b| b.id == t.id) {
        return Err(format!("Theme ID '{}' conflicts with a built-in theme.", t.id));
    }
    let dir = themes_dir();
    fs::create_dir_all(&dir).map_err(|e| format!("create themes dir: {e}"))?;
    let serialized = serde_json::to_string_pretty(&t).map_err(|e| e.to_string())?;
    fs::write(dir.join(format!("{}.json", t.id)), serialized).map_err(|e| format!("write theme: {e}"))?;
    Ok(t)
}

pub fn download_and_install(url: &str) -> Result<ThemePack, String> {
    let u = url.trim();
    if !(u.starts_with("https://") || u.starts_with("http://")) {
        return Err("Only http/https theme URLs are allowed.".into());
    }
    let output = Command::new("curl.exe")
        .args([
            "-fsSL",
            "--max-time",
            "15",
            "--max-filesize",
            "262144",
            "-A",
            "IMC-SafeBrowse-Theme/1.0",
            u,
        ])
        .output()
        .map_err(|e| format!("curl.exe failed: {e}"))?;
    if !output.status.success() {
        return Err("Failed to download theme JSON.".into());
    }
    let text = String::from_utf8_lossy(&output.stdout);
    install_from_json(&text)
}

pub fn remove_theme(id: &str) -> bool {
    if builtin_themes().iter().any(|b| b.id == id) {
        return false;
    }
    let path = themes_dir().join(format!("{}.json", sanitize_id(id)));
    fs::remove_file(path).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_theme_pack_and_drops_unsafe_vars() {
        let j = r##"{
            "id": "My Cool Theme!",
            "name": "Cool Theme",
            "tab_shape": "pills",
            "vars": {
                "--iron": "#101820",
                "--evil": "url(javascript:alert(1))",
                "--aqua": "javascript:bad"
            }
        }"##;
        let t = parse_and_sanitize(j).unwrap();
        assert_eq!(t.id, "my-cool-theme");
        assert_eq!(t.tab_shape, "pills");
        assert_eq!(t.vars.get("--iron").map(String::as_str), Some("#101820"));
        assert!(!t.vars.contains_key("--evil"));
        assert!(!t.vars.contains_key("--aqua"));
    }

    #[test]
    fn builtin_themes_are_present() {
        let list = builtin_themes();
        assert!(list.iter().any(|t| t.id == "imc-default" && t.tab_shape == "folder"));
        assert!(list.iter().any(|t| t.tab_shape == "pills"));
        assert!(list.iter().any(|t| t.tab_shape == "chamfer"));
        assert!(list.iter().any(|t| t.tab_shape == "underline"));
    }
}
