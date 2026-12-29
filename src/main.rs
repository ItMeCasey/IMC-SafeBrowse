#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![recursion_limit = "256"]

mod adblock;
mod bridge;
mod config_io;
mod dpapi;
mod importer;
mod obs;
mod rules;
mod theme;
mod vault;

use rules::{should_shield, site_level, SafeConfig, ShieldLevel};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::platform::windows::WindowExtWindows;
use tao::window::WindowBuilder;
use webview2_com::Microsoft::Web::WebView2::Win32::{
    CreateCoreWebView2EnvironmentWithOptions, GetAvailableCoreWebView2BrowserVersionString,
    ICoreWebView2, ICoreWebView2Controller, ICoreWebView2Environment, ICoreWebView2_13,
    ICoreWebView2_8, ICoreWebView2_15, ICoreWebView2Profile7, COREWEBVIEW2_FAVICON_IMAGE_FORMAT_PNG,
    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_SCRIPT,
    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_STYLESHEET, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_XML_HTTP_REQUEST,
};
use webview2_com::{
    CreateCoreWebView2ControllerCompletedHandler,
    CreateCoreWebView2EnvironmentCompletedHandler, DocumentTitleChangedEventHandler,
    FaviconChangedEventHandler, GetFaviconCompletedHandler,
    IsDocumentPlayingAudioChangedEventHandler, IsMutedChangedEventHandler,
    NavigationCompletedEventHandler, NavigationStartingEventHandler, ProfileAddBrowserExtensionCompletedHandler,
    SourceChangedEventHandler, WebMessageReceivedEventHandler, WebResourceRequestedEventHandler,
    ZoomFactorChangedEventHandler,
};
use windows::core::{w, Interface, HSTRING, PWSTR};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::System::Com::{CoInitializeEx, CoTaskMemFree, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::Win32::UI::HiDpi::{
    GetDpiForWindow, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, MOD_ALT, MOD_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    MessageBoxW, SetWindowTextW, MB_ICONERROR, MB_OK,
};

const CHROME_HTML: &str = include_str!("ui/chrome.html");
const SHIELD_HTML: &str = include_str!("ui/shield.html");
const SETTINGS_HTML: &str = include_str!("ui/settings.html");
const BOOKMARKS_HTML: &str = include_str!("ui/bookmarks.html");
const MENU_HTML: &str = include_str!("ui/menu.html");
const NEWTAB_HTML: &str = include_str!("ui/newtab.html");
const PREVIEW_HTML: &str = include_str!("ui/preview.html");
const ZOOM_HTML: &str = include_str!("ui/zoom.html");
const ADBLOCK_HTML: &str = include_str!("ui/adblock.html");
const MEDIA_HTML: &str = include_str!("ui/media.html");
const REDACT_JS: &str = include_str!("redact.js");
const GESTURES_JS: &str = include_str!("gestures.js");
const AUTOFILL_JS: &str = include_str!("autofill.js");
const AUDIO_ROUTE_JS: &str = include_str!("audio_route.js");
const HK_ON_AIR: i32 = 1;
const HK_PANIC: i32 = 2;
const UI_ORIGIN: &str = "https://imc-ui.local";
const CHROME_URL: &str = "https://imc-ui.local/chrome.html";
const SHIELD_URL: &str = "https://imc-ui.local/shield.html";
const SETTINGS_URL: &str = "https://imc-ui.local/settings.html";
const BOOKMARKS_URL: &str = "https://imc-ui.local/bookmarks.html";
const MENU_URL: &str = "https://imc-ui.local/menu.html";
const NEWTAB_URL: &str = "https://imc-ui.local/newtab.html";
const PREVIEW_URL: &str = "https://imc-ui.local/preview.html";
const ZOOM_URL: &str = "https://imc-ui.local/zoom.html";
const ADBLOCK_URL: &str = "https://imc-ui.local/adblock.html";
const MEDIA_URL: &str = "https://imc-ui.local/media.html";
const PREVIEW_WIDTH_LOGICAL: f64 = 280.0;
const PREVIEW_HEIGHT_LOGICAL: f64 = 96.0;
const ZOOM_WIDTH_LOGICAL: f64 = 136.0;
const ZOOM_HEIGHT_LOGICAL: f64 = 38.0;
const MENU_WIDTH_LOGICAL: f64 = 304.0;
const MENU_HEIGHT_LOGICAL: f64 = 610.0;

struct AdblockUpdateMsg {
    engine: std::sync::Arc<adblock::AdblockEngine>,
    meta: adblock::AdblockMeta,
    msg: String,
}

#[derive(Debug)]
enum AppEvent {
    EnvReady(ICoreWebView2Environment),
    GhostEnvReady(ICoreWebView2Environment),
    UiReady(ICoreWebView2Controller),
    ShieldReady(ICoreWebView2Controller),
    SettingsReady(ICoreWebView2Controller),
    BookmarksReady(ICoreWebView2Controller),
    MenuReady(ICoreWebView2Controller),
    PreviewReady(ICoreWebView2Controller),
    ZoomReady(ICoreWebView2Controller),
    ZoomIpc(String),
    TabZoomChanged(f64),
    TabReady { id: u64, controller: ICoreWebView2Controller },
    UiIpc(String),
    ShieldIpc(String),
    SettingsIpc(String),
    BookmarksIpc(String),
    MenuIpc(String),
    ExtLoaded(String),
    TabTitle { id: u64, title: String },
    TabUrl { id: u64, url: String },
    TabNavDone { id: u64 },
    TabFavicon { id: u64, png: Vec<u8> },
    TabAudio { id: u64, playing: bool },
    TabMuted { id: u64, muted: bool },
}

#[derive(serde::Serialize, serde::Deserialize)]
struct TabGroup {
    name: String,
    color: String,
    collapsed: bool,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct SessionTab {
    url: String,
    title: String,
    #[serde(default)]
    group: String,
    #[serde(default)]
    muted: bool,
}

#[derive(serde::Serialize, serde::Deserialize, Default, Clone)]
struct WindowPlacement {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    maximized: bool,
}

#[derive(serde::Serialize, serde::Deserialize, Default)]
struct SavedSession {
    tabs: Vec<SessionTab>,
    #[serde(default)]
    groups: Vec<TabGroup>,
    #[serde(default)]
    active_index: usize,
    #[serde(default)]
    window: Option<WindowPlacement>,
}

fn session_path() -> PathBuf {
    config_io::app_dir().join("session.json")
}

fn load_session() -> Option<SavedSession> {
    let txt = std::fs::read_to_string(session_path()).ok()?;
    let s: SavedSession = serde_json::from_str(&txt).ok()?;
    if s.tabs.is_empty() { None } else { Some(s) }
}

const GROUP_COLORS: &[&str] = &[
    "#4FBBBC", // aqua
    "#F39120", // heat
    "#EC4624", // rust
    "#A78BFA", // violet
    "#34D399", // emerald
    "#60A5FA", // blue
    "#F472B6", // pink
    "#FACC15", // amber
];

struct Tab {
    id: u64,
    url: String,
    title: String,
    muted: bool,
    playing: bool,
    panic: bool,
    ghost: bool,
    peeking: bool,
    peek_until: Option<std::time::Instant>,
    last_active: std::time::Instant,
    sleeping: bool,
    group: String,
    favicon_png: Vec<u8>,
    controller: Option<ICoreWebView2Controller>,
}

struct AppState {
    hwnd: HWND,
    cfg: SafeConfig,
    on_air_by_obs: bool,
    obs_status: (bool, bool, bool, String),
    env: Option<ICoreWebView2Environment>,
    ghost_env: Option<ICoreWebView2Environment>,
    adblock: std::sync::Arc<adblock::AdblockEngine>,
    adblock_meta: adblock::AdblockMeta,
    adblock_msg: String,
    adblock_updating: bool,
    theme_msg: String,
    ui: Option<ICoreWebView2Controller>,
    shield: Option<ICoreWebView2Controller>,
    settings_ctrl: Option<ICoreWebView2Controller>,
    settings_open: bool,
    bookmarks_ctrl: Option<ICoreWebView2Controller>,
    bookmarks_open: bool,
    bookmarks_folder: String,
    bookmarks_msg: String,
    menu_ctrl: Option<ICoreWebView2Controller>,
    menu_open: bool,
    preview_ctrl: Option<ICoreWebView2Controller>,
    zoom_ctrl: Option<ICoreWebView2Controller>,
    zoom_hide_at: Option<std::time::Instant>,
    customize_open: bool,
    zoom: f64,
    fullscreen: bool,
    import_msg: String,
    ext_msg: String,
    bridge_status: String,
    tabs: Vec<Tab>,
    tab_groups: Vec<TabGroup>,
    active_id: Option<u64>,
    next_id: u64,
    proxy: EventLoopProxy<AppEvent>,
}

impl AppState {
    fn scale(&self) -> f64 {
        let dpi = unsafe { GetDpiForWindow(self.hwnd) };
        if dpi == 0 { 1.0 } else { dpi as f64 / 96.0 }
    }

    fn client_size(&self) -> (i32, i32) {
        let mut r = RECT::default();
        let _ = unsafe { windows::Win32::UI::WindowsAndMessaging::GetClientRect(self.hwnd, &mut r) };
        (r.right - r.left, r.bottom - r.top)
    }

    fn chrome_height_logical(&self) -> f64 {
        let tb_count = self.cfg.toolbars.len().max(1) as f64;
        38.0 + tb_count * 44.0
            + if self.cfg.show_bookmarks_bar { 28.0 } else { 0.0 }
            + if self.customize_open { 176.0 } else { 0.0 }
    }

    fn layout(&self) {
        let (w, h) = self.client_size();
        let ch = (self.chrome_height_logical() * self.scale()).round() as i32;
        if let Some(ui) = &self.ui {
            let _ = unsafe { ui.SetBounds(RECT { left: 0, top: 0, right: w, bottom: ch }) };
            let _ = unsafe { ui.SetIsVisible(true) };
        }
        let content_rect = RECT { left: 0, top: ch, right: w, bottom: h.max(ch) };
        let mut active_covered = false;
        for t in &self.tabs {
            let is_active = Some(t.id) == self.active_id;
            let shielded = should_shield(&self.cfg, &t.url, t.panic).is_some() && !t.peeking;
            let covered = shielded && site_level(&self.cfg, &t.url, t.panic) == ShieldLevel::Cover;
            if is_active && covered {
                active_covered = true;
            }
            if let Some(c) = &t.controller {
                let _ = unsafe { c.SetBounds(content_rect) };
                let _ = unsafe { c.SetIsVisible(is_active && !covered && !self.settings_open && !self.bookmarks_open) };
            }
        }
        if let Some(sh) = &self.shield {
            let _ = unsafe { sh.SetBounds(content_rect) };
            let _ = unsafe { sh.SetIsVisible(active_covered && !self.settings_open && !self.bookmarks_open) };
            if active_covered {
                if let Ok(wv) = unsafe { sh.CoreWebView2() } {
                    let host = self
                        .tabs
                        .iter()
                        .find(|t| Some(t.id) == self.active_id)
                        .map(|t| rules::normalize_host(&t.url))
                        .unwrap_or_default();
                    let js = format!("window.__applyShield && window.__applyShield({});", serde_json::json!({ "host": host }));
                    let _ = unsafe { wv.ExecuteScript(&HSTRING::from(js), None) };
                }
            }
        }
        if let Some(sc) = &self.settings_ctrl {
            let _ = unsafe { sc.SetBounds(content_rect) };
            let _ = unsafe { sc.SetIsVisible(self.settings_open && !self.bookmarks_open) };
        }
        if let Some(bc) = &self.bookmarks_ctrl {
            let _ = unsafe { bc.SetBounds(content_rect) };
            let _ = unsafe { bc.SetIsVisible(self.bookmarks_open) };
        }
        let active_protected = self.tabs.iter().any(|t| {
            Some(t.id) == self.active_id && (t.ghost || should_shield(&self.cfg, &t.url, t.panic).is_some())
        });
        let win_title = if (self.cfg.on_air || active_protected) && self.cfg.cloak_tab_titles {
            "IMC SafeBrowse — Protected"
        } else {
            self.tabs
                .iter()
                .find(|t| Some(t.id) == self.active_id)
                .map(|t| if t.title.is_empty() { "IMC SafeBrowse" } else { t.title.as_str() })
                .unwrap_or("IMC SafeBrowse")
        };
        let _ = unsafe { SetWindowTextW(self.hwnd, &HSTRING::from(win_title)) };
        if let Some(tab) = self.tabs.iter().find(|t| Some(t.id) == self.active_id) {
            let shielded = should_shield(&self.cfg, &tab.url, tab.panic).is_some();
            if !(shielded && self.cfg.cloak_tab_titles) && !tab.favicon_png.is_empty() {
                set_window_icon_from_png(self.hwnd, &tab.favicon_png);
            }
        }
    }

    fn push_ui_state(&self) {
        let Some(ui) = &self.ui else { return };
        let Ok(wv) = (unsafe { ui.CoreWebView2() }) else { return };
        let tabs_json: Vec<serde_json::Value> = self
            .tabs
            .iter()
            .map(|t| {
                let shielded = should_shield(&self.cfg, &t.url, t.panic).is_some();
                serde_json::json!({
                    "id": t.id,
                    "url": t.url,
                    "title": t.title,
                    "muted": t.muted,
                    "playing": t.playing,
                    "ghost": t.ghost,
                    "shielded": shielded,
                    "sleeping": t.sleeping,
                    "group": t.group,
                })
            })
            .collect();
        let groups_json: Vec<serde_json::Value> = self
            .tab_groups
            .iter()
            .map(|g| serde_json::json!({ "name": g.name, "color": g.color, "collapsed": g.collapsed }))
            .collect();
        let bookmarks_json: Vec<serde_json::Value> = importer::load_bookmarks()
            .into_iter()
            .map(|b| serde_json::json!({ "id": b.id, "title": b.title, "url": b.url, "folder": b.folder }))
            .collect();
        let (connected, streaming, recording, ref error) = self.obs_status;
        let maximized = unsafe { windows::Win32::UI::WindowsAndMessaging::IsZoomed(self.hwnd).as_bool() };
        let active_theme = theme::get_active_theme(&self.cfg.active_theme);
        let payload = serde_json::json!({
            "tabs": tabs_json,
            "tabGroups": groups_json,
            "bookmarks": bookmarks_json,
            "activeId": self.active_id,
            "onAir": self.cfg.on_air,
            "cloakUrl": self.cfg.cloak_url,
            "cloakTabTitles": self.cfg.cloak_tab_titles,
            "searchEngine": self.cfg.search_engine,
            "zoom": self.zoom,
            "adblockEnabled": self.cfg.adblock_enabled,
            "showBookmarksBar": self.cfg.show_bookmarks_bar,
            "customizeOpen": self.customize_open,
            "toolbars": self.cfg.toolbars,
            "extensions": self.cfg.extensions,
            "maximized": maximized,
            "activeTheme": {
                "id": active_theme.id,
                "name": active_theme.name,
                "tabShape": active_theme.tab_shape,
                "vars": active_theme.vars,
            },
            "obs": {
                "connected": connected,
                "streaming": streaming,
                "recording": recording,
                "error": error,
            }
        });
        let js = format!("window.__applyState && window.__applyState({});", payload);
        let _ = unsafe { wv.ExecuteScript(&HSTRING::from(js), None) };
    }

    fn push_menu_state(&self) {
        let Some(mc) = &self.menu_ctrl else { return };
        let Ok(wv) = (unsafe { mc.CoreWebView2() }) else { return };
        let th = theme::get_active_theme(&self.cfg.active_theme);
        let payload = serde_json::json!({
            "zoom": self.zoom,
            "adblockEnabled": self.cfg.adblock_enabled,
            "adblockCount": self.adblock.rule_count(),
            "showBookmarksBar": self.cfg.show_bookmarks_bar,
            "onAir": self.cfg.on_air,
            "activeThemeVars": th.vars,
        });
        let js = format!("window.__applyMenu && window.__applyMenu({});", payload);
        let _ = unsafe { wv.ExecuteScript(&HSTRING::from(js), None) };
    }

    fn scroll_settings_to(&self, section: &str) {
        if section.is_empty() { return; }
        let Some(sc) = &self.settings_ctrl else { return };
        let Ok(wv) = (unsafe { sc.CoreWebView2() }) else { return };
        let js = format!(
            "window.__scrollToSection && window.__scrollToSection({});",
            serde_json::json!(section)
        );
        let _ = unsafe { wv.ExecuteScript(&HSTRING::from(js), None) };
    }

    fn push_bookmarks_state(&mut self) {
        let Some(bc) = &self.bookmarks_ctrl else { return };
        let Ok(wv) = (unsafe { bc.CoreWebView2() }) else { return };
        let list = importer::load_bookmarks();
        let th = theme::get_active_theme(&self.cfg.active_theme);
        let mut payload = serde_json::json!({
            "bookmarks": list,
            "msg": self.bookmarks_msg,
            "activeThemeVars": th.vars,
        });
        if !self.bookmarks_folder.is_empty() {
            payload["selectFolder"] = serde_json::json!(self.bookmarks_folder);
            self.bookmarks_folder.clear();
        }
        let js = format!("window.__applyBookmarks && window.__applyBookmarks({});", payload);
        let _ = unsafe { wv.ExecuteScript(&HSTRING::from(js), None) };
    }

    fn reload_adblock_from_cache(&mut self) {
        let next = adblock::AdblockEngine::from_cache(
            &self.cfg.adblock_disabled_lists,
            &self.cfg.adblock_custom_urls,
            &self.cfg.adblock_allowlist,
        );
        next.copy_hits_from(&self.adblock);
        self.adblock = next;
    }

    fn push_settings_state(&self) {
        let Some(sc) = &self.settings_ctrl else { return };
        let Ok(wv) = (unsafe { sc.CoreWebView2() }) else { return };
        let browsers: Vec<String> = importer::detected_browsers()
            .into_iter()
            .map(|b| b.name)
            .collect();
        let (connected, streaming, recording, ref error) = self.obs_status;
        let history_json: Vec<serde_json::Value> = importer::load_history()
            .into_iter()
            .take(80)
            .map(|h| serde_json::json!({ "title": h.title, "url": h.url }))
            .collect();
        let vault_json: Vec<serde_json::Value> = load_vault()
            .into_iter()
            .map(|l| serde_json::json!({ "name": l.name, "username": l.username }))
            .collect();
        let autofill_json = importer::load_autofill_profiles();
        let adblock_lists: Vec<serde_json::Value> = adblock::BUILTIN_LISTS
            .iter()
            .map(|l| {
                let enabled = !self.cfg.adblock_disabled_lists.iter().any(|d| d == l.id);
                let meta = self.adblock_meta.lists.iter().find(|m| m.id == l.id);
                serde_json::json!({
                    "id": l.id,
                    "name": l.name,
                    "url": l.url,
                    "enabled": enabled,
                    "ruleCount": meta.map(|m| m.rule_count).unwrap_or(0),
                    "error": meta.map(|m| m.error.as_str()).unwrap_or(""),
                })
            })
            .collect();
        let last_label = format_relative_time(self.adblock_meta.last_updated);
        let payload = serde_json::json!({
            "obsEnabled": self.cfg.obs_enabled,
            "obsOnStream": self.cfg.obs_on_stream,
            "obsOnRecord": self.cfg.obs_on_record,
            "obsPort": self.cfg.obs_port,
            "strict": self.cfg.strict,
            "cloakUrl": self.cfg.cloak_url,
            "cloakTabTitles": self.cfg.cloak_tab_titles,
            "mouseGestures": self.cfg.mouse_gestures,
            "searchEngine": self.cfg.search_engine,
            "tabSleepMinutes": self.cfg.tab_sleep_minutes,
            "allowlist": self.cfg.allowlist,
            "adblockEnabled": self.cfg.adblock_enabled,
            "adblockAutoUpdate": self.cfg.adblock_auto_update,
            "adblockCount": self.adblock.rule_count(),
            "adblockHits": self.adblock.blocked_hits(),
            "adblockMsg": self.adblock_msg,
            "adblockLastUpdatedLabel": last_label,
            "adblockLists": adblock_lists,
            "adblockCustomUrls": self.cfg.adblock_custom_urls,
            "adblockAllowlist": self.cfg.adblock_allowlist,
            "blocklist": self.cfg.blocklist,
            "siteLevels": self.cfg.site_levels,
            "obs": {
                "connected": connected,
                "streaming": streaming,
                "recording": recording,
                "error": error,
            },
            "browsers": browsers,
            "redactTerms": self.cfg.redact_terms,
            "autofill": autofill_json,
            "themes": theme::list_all_themes(),
            "activeTheme": self.cfg.active_theme,
            "activeThemeVars": theme::get_active_theme(&self.cfg.active_theme).vars,
            "themeMsg": self.theme_msg,
            "importMsg": self.import_msg,
            "extMsg": self.ext_msg,
            "extensions": self.cfg.extensions,
            "bridgeEnabled": self.cfg.bridge_enabled,
            "bridgePort": self.cfg.bridge_port,
            "bridgeStatus": self.bridge_status,
            "startupMode": self.cfg.startup_mode,
            "startupUrl": self.cfg.startup_url,
            "clearHistoryOnExit": self.cfg.clear_history_on_exit,
            "showBookmarksBar": self.cfg.show_bookmarks_bar,
            "zoom": self.zoom,
            "version": env!("CARGO_PKG_VERSION"),
            "history": history_json,
            "vault": vault_json,
            "vaultItems": vault::load_all(),
        });
        let js = format!("window.__applySettings && window.__applySettings({});", payload);
        let _ = unsafe { wv.ExecuteScript(&HSTRING::from(js), None) };
    }

    fn save_session(&self) {
        let mut out_tabs = Vec::new();
        let mut active_index = 0usize;
        for t in &self.tabs {
            if t.ghost {
                continue;
            }
            if Some(t.id) == self.active_id {
                active_index = out_tabs.len();
            }
            out_tabs.push(SessionTab {
                url: t.url.clone(),
                title: t.title.clone(),
                group: t.group.clone(),
                muted: t.muted,
            });
        }
        let groups: Vec<TabGroup> = self
            .tab_groups
            .iter()
            .filter(|g| out_tabs.iter().any(|t| t.group == g.name))
            .map(|g| TabGroup {
                name: g.name.clone(),
                color: g.color.clone(),
                collapsed: g.collapsed,
            })
            .collect();
        let win_place = unsafe {
            let mut r = RECT::default();
            let zoomed = windows::Win32::UI::WindowsAndMessaging::IsZoomed(self.hwnd).as_bool();
            let iconic = windows::Win32::UI::WindowsAndMessaging::IsIconic(self.hwnd).as_bool();
            if !iconic && !zoomed && windows::Win32::UI::WindowsAndMessaging::GetWindowRect(self.hwnd, &mut r).is_ok() {
                let w = r.right - r.left;
                let h = r.bottom - r.top;
                if w >= 300 && h >= 200 && r.left > -10_000 && r.top > -10_000 {
                    Some(WindowPlacement { x: r.left, y: r.top, w, h, maximized: false })
                } else {
                    None
                }
            } else if zoomed {
                load_session().and_then(|s| s.window).map(|mut p| { p.maximized = true; p })
                    .or(Some(WindowPlacement { x: 0, y: 0, w: 1280, h: 820, maximized: true }))
            } else {
                load_session().and_then(|s| s.window)
            }
        };
        let s = SavedSession {
            tabs: out_tabs,
            groups,
            active_index,
            window: win_place,
        };
        let dir = config_io::app_dir();
        let _ = std::fs::create_dir_all(&dir);
        if let Ok(json) = serde_json::to_string_pretty(&s) {
            let tmp = dir.join("session.json.tmp");
            if std::fs::write(&tmp, json).is_ok() {
                let _ = std::fs::rename(&tmp, session_path());
            }
        }
    }

    fn wake_tab(&mut self, id: u64) {
        let Some((url, ghost)) = self.tabs.iter().find(|t| t.id == id && t.sleeping).map(|t| (t.url.clone(), t.ghost)) else { return };
        let Some(env) = (if ghost { self.ghost_env.clone().or_else(|| self.env.clone()) } else { self.env.clone() }) else { return };
        if let Some(t) = self.tabs.iter_mut().find(|t| t.id == id) {
            t.sleeping = false;
            t.last_active = std::time::Instant::now();
            t.url = url;
        }
        let proxy = self.proxy.clone();
        let handler = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(
            move |hr, ctrl| {
                if hr.is_ok() {
                    if let Some(c) = ctrl {
                        let _ = proxy.send_event(AppEvent::TabReady { id, controller: c });
                    }
                }
                Ok(())
            },
        ));
        let _ = unsafe { env.CreateCoreWebView2Controller(self.hwnd, &handler) };
    }

    fn create_tab(&mut self, url: String, ghost: bool) {
        let Some(env) = (if ghost { self.ghost_env.clone().or_else(|| self.env.clone()) } else { self.env.clone() }) else { return };
        let id = self.next_id;
        self.next_id += 1;
        self.tabs.push(Tab {
            id,
            url,
            title: if ghost { "Ghost Tab".into() } else { "Loading...".into() },
            muted: false,
            playing: false,
            panic: false,
            ghost,
            peeking: false,
            peek_until: None,
            last_active: std::time::Instant::now(),
            sleeping: false,
            group: String::new(),
            favicon_png: Vec::new(),
            controller: None,
        });
        self.active_id = Some(id);
        let proxy = self.proxy.clone();
        let handler = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(
            move |hr, ctrl| {
                if hr.is_ok() {
                    if let Some(c) = ctrl {
                        let _ = proxy.send_event(AppEvent::TabReady { id, controller: c });
                    }
                }
                Ok(())
            },
        ));
        let _ = unsafe { env.CreateCoreWebView2Controller(self.hwnd, &handler) };
        self.layout();
        self.push_ui_state();
    }

    fn active_webview(&self) -> Option<ICoreWebView2> {
        let aid = self.active_id?;
        let tab = self.tabs.iter().find(|t| t.id == aid)?;
        unsafe { tab.controller.as_ref()?.CoreWebView2().ok() }
    }

    fn sync_tab_redaction(&self, tab: &Tab) {
        let Some(c) = &tab.controller else { return };
        let Ok(wv) = (unsafe { c.CoreWebView2() }) else { return };
        let shielded = should_shield(&self.cfg, &tab.url, tab.panic).is_some();
        let mode = if !shielded {
            "off"
        } else {
            match site_level(&self.cfg, &tab.url, tab.panic) {
                ShieldLevel::Cover => "off", // page controller is hidden anyway
                ShieldLevel::Blur => "blur",
                ShieldLevel::Redact => "redact",
            }
        };
        let host = rules::normalize_host(&tab.url);
        let finance = rules::DEFAULT_BLOCKLIST.iter().any(|p| {
            let p = *p;
            (p.contains("bank") || p.contains("chase") || p.contains("wells") || p.contains("citi")
                || p.contains("capitalone") || p.contains("discover") || p.contains("americanexpress")
                || p.contains("sofi") || p.contains("chime") || p.contains("paypal") || p.contains("venmo")
                || p.contains("cash.app") || p.contains("stripe") || p.contains("amazon") || p.contains("schwab")
                || p.contains("fidelity") || p.contains("vanguard") || p.contains("robinhood") || p.contains("coinbase"))
                && rules::host_matches(&host, p)
        });
        let payload = serde_json::json!({
            "mode": mode,
            "terms": self.cfg.redact_terms,
            "finance": finance,
        });
        let js = format!("window.__imcSafeApply && window.__imcSafeApply({});", payload);
        let _ = unsafe { wv.ExecuteScript(&HSTRING::from(js), None) };
        let gjs = format!("window.__imcSetGestures && window.__imcSetGestures({});", self.cfg.mouse_gestures);
        let _ = unsafe { wv.ExecuteScript(&HSTRING::from(gjs), None) };
        self.sync_tab_autofill(tab);
    }

    fn sync_tab_autofill(&self, tab: &Tab) {
        if tab.ghost || self.cfg.on_air {
            return;
        }
        let Some(c) = &tab.controller else { return };
        let Ok(wv) = (unsafe { c.CoreWebView2() }) else { return };
        let host = rules::normalize_host(&tab.url);
        if host.is_empty() || host == "imc-ui.local" || host == "localhost" {
            return;
        }
        let matches: Vec<serde_json::Value> = load_vault()
            .into_iter()
            .filter(|l| rules::host_matches(&host, &l.url))
            .take(5)
            .map(|l| {
                let pw = dpapi::unprotect_secret(&l.password_enc);
                serde_json::json!({
                    "name": l.name,
                    "username": l.username,
                    "password": pw,
                })
            })
            .filter(|v| !v["password"].as_str().unwrap_or("").is_empty())
            .collect();
        if !matches.is_empty() {
            let js = format!("window.__imcAutofillOffer && window.__imcAutofillOffer({});", serde_json::json!(matches));
            let _ = unsafe { wv.ExecuteScript(&HSTRING::from(js), None) };
        }
    }

    fn sync_all_redactions(&self) {
        for t in &self.tabs {
            self.sync_tab_redaction(t);
        }
    }
}

fn memory_response_bytes(
    env: &ICoreWebView2Environment,
    status: i32,
    bytes: &'static [u8],
    headers: &str,
) -> Option<webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2WebResourceResponse> {
    let stream = unsafe { SHCreateMemStream(Some(bytes)) }?;
    let reason = if status == 204 { w!("No Content") } else { w!("OK") };
    unsafe {
        env.CreateWebResourceResponse(&stream, status, reason, &HSTRING::from(headers)).ok()
    }
}

fn memory_response(
    env: &ICoreWebView2Environment,
    html: &'static str,
    headers: &str,
) -> Option<webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2WebResourceResponse> {
    memory_response_bytes(env, 200, html.as_bytes(), headers)
}

fn set_window_icon_from_png(hwnd: HWND, png: &[u8]) {
    if png.len() < 24 || png.len() > 262_144 {
        return;
    }
    unsafe {
        use windows::Win32::Foundation::{LPARAM, WPARAM};
        use windows::Win32::UI::WindowsAndMessaging::{
            CreateIconFromResourceEx, SendMessageW, ICON_BIG, ICON_SMALL, LR_DEFAULTCOLOR, WM_SETICON,
        };
        if let Ok(hicon) = CreateIconFromResourceEx(png, true, 0x0003_0000, 32, 32, LR_DEFAULTCOLOR) {
            if !hicon.is_invalid() {
                let _ = SendMessageW(hwnd, WM_SETICON, Some(WPARAM(ICON_SMALL as usize)), Some(LPARAM(hicon.0 as isize)));
                let _ = SendMessageW(hwnd, WM_SETICON, Some(WPARAM(ICON_BIG as usize)), Some(LPARAM(hicon.0 as isize)));
            }
        }
    }
}

fn query_tab_ram_mb(ctrl: Option<&ICoreWebView2Controller>, active_tabs: usize) -> u64 {
    let Some(c) = ctrl else { return 0 };
    let Ok(wv) = (unsafe { c.CoreWebView2() }) else { return 0 };
    let mut pid = 0u32;
    if unsafe { wv.BrowserProcessId(&mut pid) }.is_err() || pid == 0 {
        return 0;
    }
    unsafe {
        use windows::Win32::Foundation::CloseHandle;
        use windows::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
        use windows::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_VM_READ};
        let Ok(hproc) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ, false, pid) else {
            return 0;
        };
        let mut pmc = PROCESS_MEMORY_COUNTERS::default();
        let ok = K32GetProcessMemoryInfo(hproc, &mut pmc, std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32);
        let _ = CloseHandle(hproc);
        if ok.as_bool() {
            let total_mb = pmc.WorkingSetSize as u64 / (1024 * 1024);
            (total_mb / (active_tabs.max(1) as u64)).max(1)
        } else {
            0
        }
    }
}

fn format_relative_time(ts: u64) -> String {
    if ts == 0 {
        return "Never updated (using baseline)".into();
    }
    let diff = adblock::now_unix().saturating_sub(ts);
    if diff < 60 {
        "Last updated: just now".into()
    } else if diff < 3600 {
        format!("Last updated: {}m ago", diff / 60)
    } else if diff < 86400 {
        format!("Last updated: {}h ago", diff / 3600)
    } else {
        format!("Last updated: {}d ago", diff / 86400)
    }
}

fn spawn_adblock_update(
    cfg: &SafeConfig,
    tx: std::sync::mpsc::Sender<AdblockUpdateMsg>,
) {
    let disabled = cfg.adblock_disabled_lists.clone();
    let custom = cfg.adblock_custom_urls.clone();
    let allow = cfg.adblock_allowlist.clone();
    std::thread::spawn(move || {
        let (engine, meta, msg) = adblock::update_all_lists(&disabled, &custom, &allow);
        let _ = tx.send(AdblockUpdateMsg { engine, meta, msg });
    });
}

fn render_adblock_html(cfg: &SafeConfig, eng: &adblock::AdblockEngine, meta: &adblock::AdblockMeta) -> String {
    let lists: Vec<serde_json::Value> = adblock::BUILTIN_LISTS
        .iter()
        .map(|l| {
            let enabled = !cfg.adblock_disabled_lists.iter().any(|d| d == l.id);
            let m = meta.lists.iter().find(|x| x.id == l.id);
            serde_json::json!({
                "name": l.name,
                "enabled": enabled,
                "rules": m.map(|x| x.rule_count).unwrap_or(0),
            })
        })
        .collect();
    let payload = serde_json::json!({
        "enabled": cfg.adblock_enabled,
        "blocked": eng.blocked_hits(),
        "rules": eng.rule_count(),
        "updated": format_relative_time(meta.last_updated),
        "lists": lists,
        "recent": eng.recent_blocked(),
    });
    ADBLOCK_HTML.replace(
        r#"/*__ADBLOCK_DATA__*/{"enabled":true,"blocked":0,"rules":0,"updated":"","lists":[],"recent":[]}"#,
        &payload.to_string(),
    )
}

fn render_newtab_html(engine: &str) -> String {
    let (engine_name, search_prefix) = match engine.to_ascii_lowercase().as_str() {
        "google" => ("Google", "https://www.google.com/search?q="),
        "brave" => ("Brave Search", "https://search.brave.com/search?q="),
        "bing" => ("Bing", "https://www.bing.com/search?q="),
        "startpage" => ("Startpage", "https://www.startpage.com/do/search?query="),
        "youtube" => ("YouTube", "https://www.youtube.com/results?search_query="),
        _ => ("DuckDuckGo", "https://duckduckgo.com/?q="),
    };
    let sites: Vec<serde_json::Value> = importer::top_sites(10)
        .into_iter()
        .map(|(host, title, url, count)| {
            serde_json::json!({ "host": host, "title": title, "url": url, "count": count })
        })
        .collect();
    let payload = serde_json::json!({
        "engine": engine,
        "engineName": engine_name,
        "searchUrl": search_prefix,
        "sites": sites,
    });
    NEWTAB_HTML.replace(
        r#"/*__NEWTAB_DATA__*/{"engine":"duckduckgo","engineName":"DuckDuckGo","searchUrl":"https://duckduckgo.com/?q=","sites":[]}"#,
        &payload.to_string(),
    )
}

fn memory_response_owned(
    env: &ICoreWebView2Environment,
    html: String,
    headers: &str,
) -> Option<webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2WebResourceResponse> {
    let bytes = html.into_bytes();
    let stream = unsafe { SHCreateMemStream(Some(&bytes)) }?;
    unsafe {
        env.CreateWebResourceResponse(&stream, 200, w!("OK"), &HSTRING::from(headers)).ok()
    }
}

fn load_vault() -> Vec<importer::SavedLogin> {
    std::fs::read_to_string(config_io::app_dir().join("passwords.json"))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn sweep_stale_ghost_dirs() {
    let dir = config_io::app_dir();
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if name.starts_with("ghost-") {
                let _ = std::fs::remove_dir_all(e.path());
            }
        }
    }
}

fn copy_to_clipboard(text: &str) {
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData};
        use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
        if OpenClipboard(None).is_ok() {
            let _ = EmptyClipboard();
            if let Ok(hmem) = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2) {
                let ptr = GlobalLock(hmem) as *mut u16;
                if !ptr.is_null() {
                    std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
                    let _ = GlobalUnlock(hmem);
                    let _ = SetClipboardData(13u32 /* CF_UNICODETEXT */, Some(windows::Win32::Foundation::HANDLE(hmem.0)));
                }
            }
            let _ = CloseClipboard();
        }
    }
}

fn normalize_input_url_with(raw: &str, engine: &str) -> String {
    let s = raw.trim();
    if s.is_empty() {
        return "https://twitch.tv".into();
    }
    if s.starts_with("http://") || s.starts_with("https://") {
        s.into()
    } else if s.contains('.') && !s.contains(' ') {
        format!("https://{s}")
    } else {
        rules::search_url(engine, s)
    }
}

fn normalize_input_url(raw: &str) -> String {
    normalize_input_url_with(raw, "duckduckgo")
}

fn profile_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("IMC-SafeBrowse").join("wv2-profile")
}

fn check_webview2_runtime() -> bool {
    let mut ver = PWSTR::null();
    let hr = unsafe { GetAvailableCoreWebView2BrowserVersionString(PWSTR::null(), &mut ver) };
    if hr.is_ok() && !ver.is_null() {
        unsafe { CoTaskMemFree(Some(ver.0 as *const _)) };
        true
    } else {
        unsafe {
            MessageBoxW(
                None,
                w!("Microsoft Edge WebView2 Runtime is not installed.\n\nPlease install the Evergreen WebView2 Runtime from Microsoft to run IMC SafeBrowse."),
                w!("IMC SafeBrowse — WebView2 Required"),
                MB_OK | MB_ICONERROR,
            );
        }
        false
    }
}

fn pwstr_to_string(p: PWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    unsafe { p.to_string().unwrap_or_default() }
}

fn main() {
    std::panic::set_hook(Box::new(|info| {
        let dir = config_io::app_dir();
        let _ = std::fs::create_dir_all(&dir);
        let msg = format!("{info}\n");
        let _ = std::fs::write(dir.join("crash.log"), msg);
    }));
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    if !check_webview2_runtime() {
        return;
    }

    let event_loop = EventLoopBuilder::<AppEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();

    let window = WindowBuilder::new()
        .with_title("IMC SafeBrowse")
        .with_decorations(false)
        .with_inner_size(LogicalSize::new(1280.0, 820.0))
        .build(&event_loop)
        .expect("window");
    let hwnd = HWND(window.hwnd() as *mut _);
    let main_win_id = window.id();

    if let Some(wp) = load_session().and_then(|s| s.window) {
        if wp.w >= 300 && wp.h >= 200 && wp.x > -10_000 && wp.y > -10_000 {
            window.set_outer_position(tao::dpi::PhysicalPosition::new(wp.x, wp.y));
            unsafe {
                use windows::Win32::UI::WindowsAndMessaging::{SetWindowPos, SWP_NOACTIVATE, SWP_NOZORDER};
                let _ = SetWindowPos(hwnd, None, wp.x, wp.y, wp.w, wp.h, SWP_NOZORDER | SWP_NOACTIVATE);
            }
        }
        if wp.maximized {
            window.set_maximized(true);
        }
    }

    let menu_win = WindowBuilder::new()
        .with_title("")
        .with_decorations(false)
        .with_resizable(false)
        .with_always_on_top(true)
        .with_visible(false)
        .with_inner_size(LogicalSize::new(MENU_WIDTH_LOGICAL, MENU_HEIGHT_LOGICAL))
        .build(&event_loop)
        .expect("menu window");
    let menu_hwnd = HWND(menu_win.hwnd() as *mut _);
    let menu_win_id = menu_win.id();

    let preview_win = WindowBuilder::new()
        .with_title("")
        .with_decorations(false)
        .with_resizable(false)
        .with_always_on_top(true)
        .with_visible(false)
        .with_inner_size(LogicalSize::new(PREVIEW_WIDTH_LOGICAL, PREVIEW_HEIGHT_LOGICAL))
        .build(&event_loop)
        .expect("preview window");
    let preview_hwnd = HWND(preview_win.hwnd() as *mut _);

    let zoom_win = WindowBuilder::new()
        .with_title("")
        .with_decorations(false)
        .with_resizable(false)
        .with_always_on_top(true)
        .with_visible(false)
        .with_inner_size(LogicalSize::new(ZOOM_WIDTH_LOGICAL, ZOOM_HEIGHT_LOGICAL))
        .build(&event_loop)
        .expect("zoom window");
    let zoom_hwnd = HWND(zoom_win.hwnd() as *mut _);

    sweep_stale_ghost_dirs();
    let loaded_cfg = config_io::load();
    let adblock_meta = adblock::load_meta();
    let adblock_eng = adblock::AdblockEngine::from_cache(
        &loaded_cfg.adblock_disabled_lists,
        &loaded_cfg.adblock_custom_urls,
        &loaded_cfg.adblock_allowlist,
    );
    let (adblock_tx, adblock_rx) = std::sync::mpsc::channel::<AdblockUpdateMsg>();
    let should_auto_update = loaded_cfg.adblock_enabled
        && loaded_cfg.adblock_auto_update
        && adblock::needs_auto_update(&adblock_meta);
    if should_auto_update {
        spawn_adblock_update(&loaded_cfg, adblock_tx.clone());
    }
    let state = Rc::new(RefCell::new(AppState {
        hwnd,
        cfg: loaded_cfg.clone(),
        on_air_by_obs: false,
        obs_status: (false, false, false, if loaded_cfg.obs_enabled { "Waiting for OBS...".into() } else { "OBS off".into() }),
        env: None,
        ghost_env: None,
        adblock: adblock_eng,
        adblock_meta,
        adblock_msg: if should_auto_update { "Updating EasyList, EasyPrivacy & uBlock lists...".into() } else { String::new() },
        adblock_updating: should_auto_update,
        theme_msg: String::new(),
        ui: None,
        shield: None,
        settings_ctrl: None,
        settings_open: false,
        bookmarks_ctrl: None,
        bookmarks_open: false,
        bookmarks_folder: String::new(),
        bookmarks_msg: String::new(),
        menu_ctrl: None,
        menu_open: false,
        preview_ctrl: None,
        zoom_ctrl: None,
        zoom_hide_at: None,
        customize_open: false,
        zoom: 1.0,
        fullscreen: false,
        import_msg: String::new(),
        ext_msg: String::new(),
        bridge_status: if loaded_cfg.bridge_enabled { "Waiting for bridge...".into() } else { "Bridge off".into() },
        tabs: Vec::new(),
        tab_groups: Vec::new(),
        active_id: None,
        next_id: 1,
        proxy: proxy.clone(),
    }));

    // Register global hotkeys (Alt+Shift+S = On Air, Alt+Shift+X = Panic current tab)
    unsafe {
        let _ = RegisterHotKey(Some(hwnd), HK_ON_AIR, MOD_ALT | MOD_SHIFT, b'S' as u32);
        let _ = RegisterHotKey(Some(hwnd), HK_PANIC, MOD_ALT | MOD_SHIFT, b'X' as u32);
    }

    // Start OBS WebSocket v5 auto-sync if enabled (bridges via Send-safe mpsc channel to STA thread)
    let (obs_tx, obs_rx) = std::sync::mpsc::channel::<obs::ObsEvent>();
    let obs_handle: Rc<RefCell<Option<obs::ObsHandle>>> = Rc::new(RefCell::new(None));
    if loaded_cfg.obs_enabled {
        let pw = dpapi::unprotect_obs_password(&loaded_cfg.obs_password_enc);
        let tx = obs_tx.clone();
        *obs_handle.borrow_mut() = Some(obs::spawn(loaded_cfg.obs_port, pw, move |ev| {
            let _ = tx.send(ev);
        }));
    }

    // Start native loopback AGY SafeBrowse Bridge if enabled in Settings
    let (bridge_tx, bridge_rx) = std::sync::mpsc::channel::<bridge::BridgeEvent>();
    let bridge_handle: Rc<RefCell<Option<bridge::BridgeHandle>>> = Rc::new(RefCell::new(None));
    if loaded_cfg.bridge_enabled {
        let tx = bridge_tx.clone();
        *bridge_handle.borrow_mut() = Some(bridge::spawn(loaded_cfg.bridge_port, move |ev| {
            let _ = tx.send(ev);
        }));
    }

    // Create WebView2 environments asynchronously: normal profile (MV3 extensions ON) + isolated Ghost profile (extensions OFF)
    let data_dir = profile_dir();
    let _ = std::fs::create_dir_all(&data_dir);
    let env_opts = webview2_com::CoreWebView2EnvironmentOptions::default();
    unsafe { env_opts.set_are_browser_extensions_enabled(true) };
    let env_opts_iface: webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2EnvironmentOptions = env_opts.into();
    let env_proxy = proxy.clone();
    let env_handler = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |hr, env| {
        if hr.is_ok() {
            if let Some(e) = env {
                let _ = env_proxy.send_event(AppEvent::EnvReady(e));
            }
        }
        Ok(())
    }));
    let _ = unsafe {
        CreateCoreWebView2EnvironmentWithOptions(
            PWSTR::null(),
            &HSTRING::from(data_dir.to_string_lossy().as_ref()),
            &env_opts_iface,
            &env_handler,
        )
    };

    let ghost_dir = config_io::app_dir().join(format!("ghost-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&ghost_dir);
    let ghost_opts = webview2_com::CoreWebView2EnvironmentOptions::default();
    unsafe { ghost_opts.set_are_browser_extensions_enabled(false) };
    let ghost_opts_iface: webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2EnvironmentOptions = ghost_opts.into();
    let g_proxy = proxy.clone();
    let g_handler = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |hr, env| {
        if hr.is_ok() {
            if let Some(e) = env {
                let _ = g_proxy.send_event(AppEvent::GhostEnvReady(e));
            }
        }
        Ok(())
    }));
    let _ = unsafe {
        CreateCoreWebView2EnvironmentWithOptions(
            PWSTR::null(),
            &HSTRING::from(ghost_dir.to_string_lossy().as_ref()),
            &ghost_opts_iface,
            &g_handler,
        )
    };

    let obs_handle_loop = obs_handle.clone();
    let bridge_handle_loop = bridge_handle.clone();
    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        match event {
            Event::MainEventsCleared => {
                while let Ok(ev) = obs_rx.try_recv() {
                    let mut st = state.borrow_mut();
                    match ev {
                        obs::ObsEvent::Status { connected, streaming, recording, error } => {
                            st.obs_status = (connected, streaming, recording, error);
                        }
                        obs::ObsEvent::State { streaming, recording, initial } => {
                            let should_on = (st.cfg.obs_on_stream && streaming) || (st.cfg.obs_on_record && recording);
                            if should_on && !st.cfg.on_air {
                                st.cfg.on_air = true;
                                st.on_air_by_obs = true;
                                config_io::save(&st.cfg);
                            } else if !should_on && st.cfg.on_air && !initial && st.on_air_by_obs {
                                st.cfg.on_air = false;
                                st.on_air_by_obs = false;
                                config_io::save(&st.cfg);
                            }
                        }
                    }
                    st.sync_all_redactions();
                    st.layout();
                    st.push_ui_state();
                    st.push_settings_state();
                }
                while let Ok(upd) = adblock_rx.try_recv() {
                    let mut st = state.borrow_mut();
                    upd.engine.copy_hits_from(&st.adblock);
                    st.adblock = upd.engine;
                    st.adblock_meta = upd.meta;
                    st.adblock_msg = upd.msg;
                    st.adblock_updating = false;
                    st.push_settings_state();
                }
                while let Ok(bev) = bridge_rx.try_recv() {
                    match bev {
                        bridge::BridgeEvent::Status { detail, .. } => {
                            let mut st = state.borrow_mut();
                            st.bridge_status = detail;
                            st.push_settings_state();
                        }
                        bridge::BridgeEvent::Command { raw, reply } => {
                            let cmd = raw.get("cmd").and_then(|x| x.as_str()).unwrap_or("");
                            let resp = match cmd {
                                "list_tabs" => {
                                    let st = state.borrow();
                                    let list: Vec<serde_json::Value> = st.tabs.iter().filter(|t| !t.ghost).map(|t| {
                                        let shielded = should_shield(&st.cfg, &t.url, t.panic).is_some();
                                        serde_json::json!({
                                            "id": t.id,
                                            "title": if shielded { "Protected Tab" } else { t.title.as_str() },
                                            "url": if shielded { "" } else { t.url.as_str() },
                                            "muted": t.muted,
                                            "playing": t.playing,
                                            "sleeping": t.sleeping,
                                        })
                                    }).collect();
                                    serde_json::json!({ "ok": true, "tabs": list })
                                }
                                "open_tab" => {
                                    let url = raw.get("url").and_then(|x| x.as_str()).unwrap_or(NEWTAB_URL);
                                    let eng = state.borrow().cfg.search_engine.clone();
                                    let norm = normalize_input_url_with(url, &eng);
                                    state.borrow_mut().create_tab(norm, false);
                                    serde_json::json!({ "ok": true })
                                }
                                "close_tab" => {
                                    let id = raw.get("id").and_then(|x| x.as_u64()).unwrap_or(0);
                                    let mut st = state.borrow_mut();
                                    if let Some(pos) = st.tabs.iter().position(|t| t.id == id) {
                                        let rem = st.tabs.remove(pos);
                                        if let Some(c) = rem.controller { let _ = unsafe { c.Close() }; }
                                        if st.active_id == Some(id) { st.active_id = st.tabs.last().map(|t| t.id); }
                                        st.layout();
                                        st.push_ui_state();
                                    }
                                    serde_json::json!({ "ok": true })
                                }
                                "toggle_mute" => {
                                    let id = raw.get("id").and_then(|x| x.as_u64()).unwrap_or(0);
                                    let mut st = state.borrow_mut();
                                    if let Some(t) = st.tabs.iter_mut().find(|t| t.id == id) {
                                        let next = !t.muted;
                                        t.muted = next;
                                        if let Some(c) = &t.controller {
                                            if let Ok(wv) = unsafe { c.CoreWebView2() } {
                                                if let Ok(wv15) = wv.cast::<ICoreWebView2_15>() {
                            let p = proxy.clone();
                            let mut f_tok = 0i64;
                            let _ = unsafe {
                                wv15.add_FaviconChanged(
                                    &FaviconChangedEventHandler::create(Box::new(move |sender, _| {
                                        if let Some(s) = sender {
                                            if let Ok(s15) = s.cast::<ICoreWebView2_15>() {
                                                let p2 = p.clone();
                                                let handler = GetFaviconCompletedHandler::create(Box::new(move |hr, stream| {
                                                    if hr.is_ok() {
                                                        if let Some(st) = stream {
                                                            let mut buf = Vec::new();
                                                            let mut chunk = [0u8; 4096];
                                                            loop {
                                                                let mut read = 0u32;
                                                                let hr_r = st.Read(
                                                                    chunk.as_mut_ptr() as *mut _,
                                                                    chunk.len() as u32,
                                                                    Some(&mut read),
                                                                );
                                                                if hr_r.is_err() || read == 0 {
                                                                    break;
                                                                }
                                                                buf.extend_from_slice(&chunk[..read as usize]);
                                                                if buf.len() > 262_144 {
                                                                    break;
                                                                }
                                                            }
                                                            if !buf.is_empty() {
                                                                let _ = p2.send_event(AppEvent::TabFavicon { id, png: buf });
                                                            }
                                                        }
                                                    }
                                                    Ok(())
                                                }));
                                                let _ = s15.GetFavicon(COREWEBVIEW2_FAVICON_IMAGE_FORMAT_PNG, &handler);
                                            }
                                        }
                                        Ok(())
                                    })),
                                    &mut f_tok,
                                )
                            };
                        }
                        if let Ok(wv8) = wv.cast::<ICoreWebView2_8>() {
                                                    let _ = unsafe { wv8.SetIsMuted(next) };
                                                }
                                            }
                                        }
                                    }
                                    st.push_ui_state();
                                    serde_json::json!({ "ok": true })
                                }
                                "toggle_on_air" => {
                                    let mut st = state.borrow_mut();
                                    st.cfg.on_air = !st.cfg.on_air;
                                    let on = st.cfg.on_air;
                                    config_io::save(&st.cfg);
                                    st.sync_all_redactions();
                                    st.layout();
                                    st.push_ui_state();
                                    serde_json::json!({ "ok": true, "onAir": on })
                                }
                                _ => serde_json::json!({ "ok": false, "error": format!("unknown cmd: {cmd}") }),
                            };
                            let _ = reply.send(resp);
                        }
                    }
                }
                // Auto-re-shield tabs whose 5-second Peek window expired
                let now_inst = std::time::Instant::now();
                let mut re_shielded = false;
                let mut next_wake: Option<std::time::Instant> = None;
                {
                    let mut st = state.borrow_mut();
                    for t in &mut st.tabs {
                        if let Some(until) = t.peek_until {
                            if now_inst >= until {
                                t.peeking = false;
                                t.peek_until = None;
                                re_shielded = true;
                            } else {
                                next_wake = Some(next_wake.map_or(until, |w| w.min(until)));
                            }
                        }
                    }
                    if re_shielded {
                        st.sync_all_redactions();
                        st.layout();
                        st.push_ui_state();
                    }
                }
                if let Some(wake) = next_wake {
                    *control_flow = ControlFlow::WaitUntil(wake);
                }
                // Auto-hide floating centered Zoom pill after 2.5s
                if let Some(hide_at) = state.borrow().zoom_hide_at {
                    if std::time::Instant::now() >= hide_at {
                        zoom_win.set_visible(false);
                        state.borrow_mut().zoom_hide_at = None;
                    } else {
                        *control_flow = match *control_flow {
                            ControlFlow::WaitUntil(w) => ControlFlow::WaitUntil(w.min(hide_at)),
                            _ => ControlFlow::WaitUntil(hide_at),
                        };
                    }
                }
                // Auto-sleep idle background tabs to free renderer RAM
                let sleep_mins = state.borrow().cfg.tab_sleep_minutes;
                if sleep_mins > 0 {
                    let max_idle = std::time::Duration::from_secs(sleep_mins * 60);
                    let now_s = std::time::Instant::now();
                    let mut slept_any = false;
                    {
                        let mut st = state.borrow_mut();
                        let aid = st.active_id;
                        for t in &mut st.tabs {
                            if Some(t.id) != aid
                                && !t.sleeping
                                && !t.playing
                                && !t.url.starts_with(UI_ORIGIN)
                                && now_s.saturating_duration_since(t.last_active) >= max_idle
                            {
                                if let Some(c) = t.controller.take() {
                                    let _ = unsafe { c.Close() };
                                }
                                t.sleeping = true;
                                slept_any = true;
                            }
                        }
                        if slept_any {
                            st.push_ui_state();
                        }
                    }
                    let next_sweep = now_s + std::time::Duration::from_secs(60);
                    *control_flow = match *control_flow {
                        ControlFlow::WaitUntil(w) => ControlFlow::WaitUntil(w.min(next_sweep)),
                        _ => ControlFlow::WaitUntil(next_sweep),
                    };
                }
            }
            Event::WindowEvent { window_id, event: WindowEvent::CloseRequested, .. } if window_id == main_win_id => {
                unsafe {
                    let _ = UnregisterHotKey(Some(hwnd), HK_ON_AIR);
                    let _ = UnregisterHotKey(Some(hwnd), HK_PANIC);
                }
                if let Some(h) = obs_handle_loop.borrow_mut().take() {
                    h.stop();
                }
                let st = state.borrow();
                if st.cfg.clear_history_on_exit {
                    importer::save_history(&[]);
                }
                st.save_session();
                config_io::save(&st.cfg);
                *control_flow = ControlFlow::Exit;
            }
            Event::WindowEvent { window_id, event: WindowEvent::Focused(false), .. } if window_id == menu_win_id => {
                menu_win.set_visible(false);
                state.borrow_mut().menu_open = false;
            }
            Event::WindowEvent { window_id, event: WindowEvent::Resized(_), .. } if window_id == main_win_id => {
                let st = state.borrow();
                st.layout();
                st.push_ui_state();
            }
            Event::UserEvent(ev) => match ev {
                AppEvent::GhostEnvReady(env) => {
                    state.borrow_mut().ghost_env = Some(env);
                }
                AppEvent::EnvReady(env) => {
                    state.borrow_mut().env = Some(env.clone());
                    let p1 = proxy.clone();
                    let ui_h = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(
                        move |hr, ctrl| {
                            if hr.is_ok() {
                                if let Some(c) = ctrl {
                                    let _ = p1.send_event(AppEvent::UiReady(c));
                                }
                            }
                            Ok(())
                        },
                    ));
                    let _ = unsafe { env.CreateCoreWebView2Controller(hwnd, &ui_h) };

                    let p2 = proxy.clone();
                    let sh_h = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(
                        move |hr, ctrl| {
                            if hr.is_ok() {
                                if let Some(c) = ctrl {
                                    let _ = p2.send_event(AppEvent::ShieldReady(c));
                                }
                            }
                            Ok(())
                        },
                    ));
                    let _ = unsafe { env.CreateCoreWebView2Controller(hwnd, &sh_h) };

                    let p3 = proxy.clone();
                    let st_h = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(
                        move |hr, ctrl| {
                            if hr.is_ok() {
                                if let Some(c) = ctrl {
                                    let _ = p3.send_event(AppEvent::SettingsReady(c));
                                }
                            }
                            Ok(())
                        },
                    ));
                    let _ = unsafe { env.CreateCoreWebView2Controller(hwnd, &st_h) };

                    let p4 = proxy.clone();
                    let bm_h = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(
                        move |hr, ctrl| {
                            if hr.is_ok() {
                                if let Some(c) = ctrl {
                                    let _ = p4.send_event(AppEvent::BookmarksReady(c));
                                }
                            }
                            Ok(())
                        },
                    ));
                    let _ = unsafe { env.CreateCoreWebView2Controller(hwnd, &bm_h) };

                    let p5 = proxy.clone();
                    let mn_h = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(
                        move |hr, ctrl| {
                            if hr.is_ok() {
                                if let Some(c) = ctrl {
                                    let _ = p5.send_event(AppEvent::MenuReady(c));
                                }
                            }
                            Ok(())
                        },
                    ));
                    let _ = unsafe { env.CreateCoreWebView2Controller(menu_hwnd, &mn_h) };

                    let p6 = proxy.clone();
                    let pv_h = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(
                        move |hr, ctrl| {
                            if hr.is_ok() {
                                if let Some(c) = ctrl {
                                    let _ = p6.send_event(AppEvent::PreviewReady(c));
                                }
                            }
                            Ok(())
                        },
                    ));
                    let _ = unsafe { env.CreateCoreWebView2Controller(preview_hwnd, &pv_h) };

                    let p7 = proxy.clone();
                    let zm_h = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(
                        move |hr, ctrl| {
                            if hr.is_ok() {
                                if let Some(c) = ctrl {
                                    let _ = p7.send_event(AppEvent::ZoomReady(c));
                                }
                            }
                            Ok(())
                        },
                    ));
                    let _ = unsafe { env.CreateCoreWebView2Controller(zoom_hwnd, &zm_h) };
                }
                AppEvent::UiReady(ctrl) => {
                    let env = state.borrow().env.clone().unwrap();
                    if let Ok(wv) = unsafe { ctrl.CoreWebView2() } {
                        if let Ok(settings) = unsafe { wv.Settings() } {
                            let _ = unsafe { settings.SetAreDevToolsEnabled(false) };
                            let _ = unsafe { settings.SetIsStatusBarEnabled(false) };
                            let _ = unsafe { settings.SetAreHostObjectsAllowed(false) };
                            let _ = unsafe { settings.SetIsWebMessageEnabled(true) };
                        }
                        let filter = HSTRING::from(format!("{UI_ORIGIN}/*"));
                        let _ = unsafe {
                            wv.AddWebResourceRequestedFilter(&filter, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL)
                        };
                        let env_res = env.clone();
                        let mut tok = 0i64;
                        let _ = unsafe {
                            wv.add_WebResourceRequested(
                                &WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
                                    if let Some(args) = args {
                                        if let Ok(req) = args.Request() {
                                            let mut uri = PWSTR::null();
                                            let _ = req.Uri(&mut uri);
                                            let u = pwstr_to_string(uri);
                                            if !uri.is_null() {
                                                CoTaskMemFree(Some(uri.0 as *const _));
                                            }
                                            if u.starts_with(CHROME_URL) {
                                                let hdr = "Content-Type: text/html; charset=utf-8\r\nContent-Security-Policy: default-src 'self'; img-src 'self' https://www.google.com https://*.gstatic.com data:; script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; object-src 'none'; frame-src 'none'";
                                                if let Some(resp) = memory_response(&env_res, CHROME_HTML, hdr) {
                                                    let _ = args.SetResponse(&resp);
                                                }
                                            }
                                        }
                                    }
                                    Ok(())
                                })),
                                &mut tok,
                            )
                        };
                        // Block navigating UI controller off chrome.html
                        let mut nav_tok = 0i64;
                        let _ = unsafe {
                            wv.add_NavigationStarting(
                                &NavigationStartingEventHandler::create(Box::new(|_, args| {
                                    if let Some(args) = args {
                                        let mut uri = PWSTR::null();
                                        let _ = args.Uri(&mut uri);
                                        let u = pwstr_to_string(uri);
                                        if !uri.is_null() {
                                            CoTaskMemFree(Some(uri.0 as *const _));
                                        }
                                        if !u.starts_with(CHROME_URL) {
                                            let _ = args.SetCancel(true);
                                        }
                                    }
                                    Ok(())
                                })),
                                &mut nav_tok,
                            )
                        };
                        let p = proxy.clone();
                        let mut msg_tok = 0i64;
                        let _ = unsafe {
                            wv.add_WebMessageReceived(
                                &WebMessageReceivedEventHandler::create(Box::new(move |_, args| {
                                    if let Some(args) = args {
                                        let mut src = PWSTR::null();
                                        let _ = args.Source(&mut src);
                                        let s = pwstr_to_string(src);
                                        if !src.is_null() {
                                            CoTaskMemFree(Some(src.0 as *const _));
                                        }
                                        if s != CHROME_URL {
                                            return Ok(());
                                        }
                                        let mut json = PWSTR::null();
                                        if args.WebMessageAsJson(&mut json).is_ok() {
                                            let txt = pwstr_to_string(json);
                                            if !json.is_null() {
                                                CoTaskMemFree(Some(json.0 as *const _));
                                            }
                                            let _ = p.send_event(AppEvent::UiIpc(txt));
                                        }
                                    }
                                    Ok(())
                                })),
                                &mut msg_tok,
                            )
                        };
                        let _ = unsafe { wv.Navigate(&HSTRING::from(CHROME_URL)) };
                    }
                    let mut st = state.borrow_mut();
                    st.ui = Some(ctrl);
                    if st.cfg.startup_mode == "url" && !st.cfg.startup_url.trim().is_empty() {
                        let u = normalize_input_url_with(&st.cfg.startup_url, &st.cfg.search_engine);
                        st.create_tab(u, false);
                    } else if st.cfg.startup_mode == "newtab" {
                        st.create_tab(NEWTAB_URL.into(), false);
                    } else if let Some(sess) = load_session() {
                        st.tab_groups = sess.groups;
                        let target_idx = sess.active_index.min(sess.tabs.len().saturating_sub(1));
                        let mut target_id = None;
                        for (idx, item) in sess.tabs.into_iter().enumerate() {
                            st.create_tab(item.url, false);
                            if let Some(t) = st.tabs.last_mut() {
                                t.title = item.title;
                                t.group = item.group;
                                t.muted = item.muted;
                                if idx == target_idx {
                                    target_id = Some(t.id);
                                }
                            }
                        }
                        if target_id.is_some() {
                            st.active_id = target_id;
                        }
                    } else {
                        st.create_tab(NEWTAB_URL.into(), false);
                    }
                    st.layout();
                    st.push_ui_state();
                }
                AppEvent::ShieldReady(ctrl) => {
                    let env = state.borrow().env.clone().unwrap();
                    if let Ok(wv) = unsafe { ctrl.CoreWebView2() } {
                        if let Ok(settings) = unsafe { wv.Settings() } {
                            let _ = unsafe { settings.SetAreDevToolsEnabled(false) };
                            let _ = unsafe { settings.SetIsStatusBarEnabled(false) };
                            let _ = unsafe { settings.SetAreHostObjectsAllowed(false) };
                            let _ = unsafe { settings.SetIsWebMessageEnabled(true) };
                        }
                        let filter = HSTRING::from(format!("{UI_ORIGIN}/*"));
                        let _ = unsafe {
                            wv.AddWebResourceRequestedFilter(&filter, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL)
                        };
                        let mut tok = 0i64;
                        let _ = unsafe {
                            wv.add_WebResourceRequested(
                                &WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
                                    if let Some(args) = args {
                                        if let Some(resp) = memory_response(&env, SHIELD_HTML, "Content-Type: text/html; charset=utf-8") {
                                            let _ = args.SetResponse(&resp);
                                        }
                                    }
                                    Ok(())
                                })),
                                &mut tok,
                            )
                        };
                        let p = proxy.clone();
                        let mut msg_tok = 0i64;
                        let _ = unsafe {
                            wv.add_WebMessageReceived(
                                &WebMessageReceivedEventHandler::create(Box::new(move |_, args| {
                                    if let Some(args) = args {
                                        let mut src = PWSTR::null();
                                        let _ = args.Source(&mut src);
                                        let s = pwstr_to_string(src);
                                        if !src.is_null() { CoTaskMemFree(Some(src.0 as *const _)); }
                                        if s != SHIELD_URL { return Ok(()); }
                                        let mut json = PWSTR::null();
                                        if args.WebMessageAsJson(&mut json).is_ok() {
                                            let txt = pwstr_to_string(json);
                                            if !json.is_null() { CoTaskMemFree(Some(json.0 as *const _)); }
                                            let _ = p.send_event(AppEvent::ShieldIpc(txt));
                                        }
                                    }
                                    Ok(())
                                })),
                                &mut msg_tok,
                            )
                        };
                        let _ = unsafe { wv.Navigate(&HSTRING::from(SHIELD_URL)) };
                    }
                    let _ = unsafe { ctrl.SetIsVisible(false) };
                    let mut st = state.borrow_mut();
                    st.shield = Some(ctrl);
                    st.layout();
                }
                AppEvent::ShieldIpc(json) => {
                    let Ok(v) = serde_json::from_str::<serde_json::Value>(&json) else { return };
                    let cmd = v.get("cmd").and_then(|x| x.as_str()).unwrap_or("");
                    let mut st = state.borrow_mut();
                    let aid = st.active_id;
                    match cmd {
                        "peek" => {
                            if let Some(t) = st.tabs.iter_mut().find(|t| Some(t.id) == aid) {
                                t.peeking = true;
                                t.peek_until = Some(std::time::Instant::now() + std::time::Duration::from_secs(5));
                            }
                            st.layout();
                            st.push_ui_state();
                        }
                        "setLevel" => {
                            let lvl = match v.get("level").and_then(|x| x.as_str()).unwrap_or("cover") {
                                "blur" => ShieldLevel::Blur,
                                "redact" => ShieldLevel::Redact,
                                _ => ShieldLevel::Cover,
                            };
                            if let Some(host) = st.tabs.iter().find(|t| Some(t.id) == aid).map(|t| rules::normalize_host(&t.url)) {
                                if !host.is_empty() {
                                    if lvl == ShieldLevel::Cover { st.cfg.site_levels.remove(&host); }
                                    else { st.cfg.site_levels.insert(host, lvl); }
                                    config_io::save(&st.cfg);
                                }
                            }
                            st.sync_all_redactions();
                            st.layout();
                            st.push_ui_state();
                            st.push_settings_state();
                        }
                        "markSafe" => {
                            if let Some(host) = st.tabs.iter().find(|t| Some(t.id) == aid).map(|t| rules::normalize_host(&t.url)) {
                                if !host.is_empty() {
                                    if st.cfg.strict {
                                        if !st.cfg.allowlist.contains(&host) { st.cfg.allowlist.push(host.clone()); }
                                    } else {
                                        st.cfg.blocklist.retain(|x| x != &host);
                                    }
                                    config_io::save(&st.cfg);
                                }
                            }
                            if let Some(t) = st.tabs.iter_mut().find(|t| Some(t.id) == aid) {
                                t.panic = false;
                            }
                            st.sync_all_redactions();
                            st.layout();
                            st.push_ui_state();
                            st.push_settings_state();
                        }
                        "turnOffOnAir" => {
                            st.cfg.on_air = false;
                            st.on_air_by_obs = false;
                            config_io::save(&st.cfg);
                            st.sync_all_redactions();
                            st.layout();
                            st.push_ui_state();
                        }
                        _ => {}
                    }
                }
                AppEvent::ExtLoaded(msg) => {
                    let mut st = state.borrow_mut();
                    st.ext_msg = msg;
                    st.push_settings_state();
                }
                AppEvent::SettingsReady(ctrl) => {
                    let env = state.borrow().env.clone().unwrap();
                    if let Ok(wv) = unsafe { ctrl.CoreWebView2() } {
                        if let Ok(settings) = unsafe { wv.Settings() } {
                            let _ = unsafe { settings.SetAreDevToolsEnabled(false) };
                            let _ = unsafe { settings.SetIsStatusBarEnabled(false) };
                            let _ = unsafe { settings.SetAreHostObjectsAllowed(false) };
                            let _ = unsafe { settings.SetIsWebMessageEnabled(true) };
                        }
                        let filter = HSTRING::from(format!("{UI_ORIGIN}/*"));
                        let _ = unsafe {
                            wv.AddWebResourceRequestedFilter(&filter, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL)
                        };
                        let mut tok = 0i64;
                        let _ = unsafe {
                            wv.add_WebResourceRequested(
                                &WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
                                    if let Some(args) = args {
                                        let hdr = "Content-Type: text/html; charset=utf-8\r\nContent-Security-Policy: default-src 'self'; script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; object-src 'none'; frame-src 'none'";
                                        if let Some(resp) = memory_response(&env, SETTINGS_HTML, hdr) {
                                            let _ = args.SetResponse(&resp);
                                        }
                                    }
                                    Ok(())
                                })),
                                &mut tok,
                            )
                        };
                        let mut nav_tok = 0i64;
                        let _ = unsafe {
                            wv.add_NavigationStarting(
                                &NavigationStartingEventHandler::create(Box::new(|_, args| {
                                    if let Some(args) = args {
                                        let mut uri = PWSTR::null();
                                        let _ = args.Uri(&mut uri);
                                        let u = pwstr_to_string(uri);
                                        if !uri.is_null() {
                                            CoTaskMemFree(Some(uri.0 as *const _));
                                        }
                                        if !u.starts_with(SETTINGS_URL) {
                                            let _ = args.SetCancel(true);
                                        }
                                    }
                                    Ok(())
                                })),
                                &mut nav_tok,
                            )
                        };
                        let p = proxy.clone();
                        let mut msg_tok = 0i64;
                        let _ = unsafe {
                            wv.add_WebMessageReceived(
                                &WebMessageReceivedEventHandler::create(Box::new(move |_, args| {
                                    if let Some(args) = args {
                                        let mut src = PWSTR::null();
                                        let _ = args.Source(&mut src);
                                        let s = pwstr_to_string(src);
                                        if !src.is_null() {
                                            CoTaskMemFree(Some(src.0 as *const _));
                                        }
                                        if s != SETTINGS_URL {
                                            return Ok(());
                                        }
                                        let mut json = PWSTR::null();
                                        if args.WebMessageAsJson(&mut json).is_ok() {
                                            let txt = pwstr_to_string(json);
                                            if !json.is_null() {
                                                CoTaskMemFree(Some(json.0 as *const _));
                                            }
                                            let _ = p.send_event(AppEvent::SettingsIpc(txt));
                                        }
                                    }
                                    Ok(())
                                })),
                                &mut msg_tok,
                            )
                        };
                        let _ = unsafe { wv.Navigate(&HSTRING::from(SETTINGS_URL)) };
                    }
                    let _ = unsafe { ctrl.SetIsVisible(false) };
                    let mut st = state.borrow_mut();
                    st.settings_ctrl = Some(ctrl);
                    st.push_settings_state();
                }
                AppEvent::BookmarksReady(ctrl) => {
                    let env = state.borrow().env.clone().unwrap();
                    if let Ok(wv) = unsafe { ctrl.CoreWebView2() } {
                        if let Ok(settings) = unsafe { wv.Settings() } {
                            let _ = unsafe { settings.SetAreDevToolsEnabled(false) };
                            let _ = unsafe { settings.SetIsStatusBarEnabled(false) };
                            let _ = unsafe { settings.SetAreHostObjectsAllowed(false) };
                            let _ = unsafe { settings.SetIsWebMessageEnabled(true) };
                        }
                        let filter = HSTRING::from(format!("{UI_ORIGIN}/*"));
                        let _ = unsafe {
                            wv.AddWebResourceRequestedFilter(&filter, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL)
                        };
                        let mut tok = 0i64;
                        let _ = unsafe {
                            wv.add_WebResourceRequested(
                                &WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
                                    if let Some(args) = args {
                                        let hdr = "Content-Type: text/html; charset=utf-8\r\nContent-Security-Policy: default-src 'self'; script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; object-src 'none'; frame-src 'none'";
                                        if let Some(resp) = memory_response(&env, BOOKMARKS_HTML, hdr) {
                                            let _ = args.SetResponse(&resp);
                                        }
                                    }
                                    Ok(())
                                })),
                                &mut tok,
                            )
                        };
                        let mut nav_tok = 0i64;
                        let _ = unsafe {
                            wv.add_NavigationStarting(
                                &NavigationStartingEventHandler::create(Box::new(|_, args| {
                                    if let Some(args) = args {
                                        let mut uri = PWSTR::null();
                                        let _ = args.Uri(&mut uri);
                                        let u = pwstr_to_string(uri);
                                        if !uri.is_null() {
                                            CoTaskMemFree(Some(uri.0 as *const _));
                                        }
                                        if !u.starts_with(BOOKMARKS_URL) {
                                            let _ = args.SetCancel(true);
                                        }
                                    }
                                    Ok(())
                                })),
                                &mut nav_tok,
                            )
                        };
                        let p = proxy.clone();
                        let mut msg_tok = 0i64;
                        let _ = unsafe {
                            wv.add_WebMessageReceived(
                                &WebMessageReceivedEventHandler::create(Box::new(move |_, args| {
                                    if let Some(args) = args {
                                        let mut src = PWSTR::null();
                                        let _ = args.Source(&mut src);
                                        let s = pwstr_to_string(src);
                                        if !src.is_null() {
                                            CoTaskMemFree(Some(src.0 as *const _));
                                        }
                                        if s != BOOKMARKS_URL {
                                            return Ok(());
                                        }
                                        let mut json = PWSTR::null();
                                        if args.WebMessageAsJson(&mut json).is_ok() {
                                            let txt = pwstr_to_string(json);
                                            if !json.is_null() {
                                                CoTaskMemFree(Some(json.0 as *const _));
                                            }
                                            let _ = p.send_event(AppEvent::BookmarksIpc(txt));
                                        }
                                    }
                                    Ok(())
                                })),
                                &mut msg_tok,
                            )
                        };
                        let _ = unsafe { wv.Navigate(&HSTRING::from(BOOKMARKS_URL)) };
                    }
                    let _ = unsafe { ctrl.SetIsVisible(false) };
                    let mut st = state.borrow_mut();
                    st.bookmarks_ctrl = Some(ctrl);
                    st.push_bookmarks_state();
                }
                AppEvent::MenuReady(ctrl) => {
                    let env = state.borrow().env.clone().unwrap();
                    if let Ok(wv) = unsafe { ctrl.CoreWebView2() } {
                        if let Ok(settings) = unsafe { wv.Settings() } {
                            let _ = unsafe { settings.SetAreDevToolsEnabled(false) };
                            let _ = unsafe { settings.SetIsStatusBarEnabled(false) };
                            let _ = unsafe { settings.SetAreHostObjectsAllowed(false) };
                            let _ = unsafe { settings.SetIsWebMessageEnabled(true) };
                        }
                        let filter = HSTRING::from(format!("{UI_ORIGIN}/*"));
                        let _ = unsafe {
                            wv.AddWebResourceRequestedFilter(&filter, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL)
                        };
                        let mut tok = 0i64;
                        let _ = unsafe {
                            wv.add_WebResourceRequested(
                                &WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
                                    if let Some(args) = args {
                                        let hdr = "Content-Type: text/html; charset=utf-8\r\nContent-Security-Policy: default-src 'self'; script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; object-src 'none'; frame-src 'none'";
                                        if let Some(resp) = memory_response(&env, MENU_HTML, hdr) {
                                            let _ = args.SetResponse(&resp);
                                        }
                                    }
                                    Ok(())
                                })),
                                &mut tok,
                            )
                        };
                        let mut nav_tok = 0i64;
                        let _ = unsafe {
                            wv.add_NavigationStarting(
                                &NavigationStartingEventHandler::create(Box::new(|_, args| {
                                    if let Some(args) = args {
                                        let mut uri = PWSTR::null();
                                        let _ = args.Uri(&mut uri);
                                        let u = pwstr_to_string(uri);
                                        if !uri.is_null() { CoTaskMemFree(Some(uri.0 as *const _)); }
                                        if !u.starts_with(MENU_URL) {
                                            let _ = args.SetCancel(true);
                                        }
                                    }
                                    Ok(())
                                })),
                                &mut nav_tok,
                            )
                        };
                        let p = proxy.clone();
                        let mut msg_tok = 0i64;
                        let _ = unsafe {
                            wv.add_WebMessageReceived(
                                &WebMessageReceivedEventHandler::create(Box::new(move |_, args| {
                                    if let Some(args) = args {
                                        let mut src = PWSTR::null();
                                        let _ = args.Source(&mut src);
                                        let s = pwstr_to_string(src);
                                        if !src.is_null() { CoTaskMemFree(Some(src.0 as *const _)); }
                                        if s != MENU_URL { return Ok(()); }
                                        let mut json = PWSTR::null();
                                        if args.WebMessageAsJson(&mut json).is_ok() {
                                            let txt = pwstr_to_string(json);
                                            if !json.is_null() { CoTaskMemFree(Some(json.0 as *const _)); }
                                            let _ = p.send_event(AppEvent::MenuIpc(txt));
                                        }
                                    }
                                    Ok(())
                                })),
                                &mut msg_tok,
                            )
                        };
                        let _ = unsafe { wv.Navigate(&HSTRING::from(MENU_URL)) };
                    }
                    let mut r = RECT::default();
                    let _ = unsafe { windows::Win32::UI::WindowsAndMessaging::GetClientRect(menu_hwnd, &mut r) };
                    let _ = unsafe { ctrl.SetBounds(r) };
                    let _ = unsafe { ctrl.SetIsVisible(true) };
                    let mut st = state.borrow_mut();
                    st.menu_ctrl = Some(ctrl);
                    st.push_menu_state();
                }
                AppEvent::PreviewReady(ctrl) => {
                    let env = state.borrow().env.clone().unwrap();
                    if let Ok(wv) = unsafe { ctrl.CoreWebView2() } {
                        if let Ok(settings) = unsafe { wv.Settings() } {
                            let _ = unsafe { settings.SetAreDevToolsEnabled(false) };
                            let _ = unsafe { settings.SetIsStatusBarEnabled(false) };
                            let _ = unsafe { settings.SetAreHostObjectsAllowed(false) };
                            let _ = unsafe { settings.SetIsWebMessageEnabled(false) };
                        }
                        let filter = HSTRING::from(format!("{UI_ORIGIN}/*"));
                        let _ = unsafe {
                            wv.AddWebResourceRequestedFilter(&filter, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL)
                        };
                        let mut tok = 0i64;
                        let _ = unsafe {
                            wv.add_WebResourceRequested(
                                &WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
                                    if let Some(args) = args {
                                        let hdr = "Content-Type: text/html; charset=utf-8\r\nContent-Security-Policy: default-src 'self'; img-src 'self' https://www.google.com https://*.gstatic.com data:; script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; object-src 'none'; frame-src 'none'";
                                        if let Some(resp) = memory_response(&env, PREVIEW_HTML, hdr) {
                                            let _ = args.SetResponse(&resp);
                                        }
                                    }
                                    Ok(())
                                })),
                                &mut tok,
                            )
                        };
                        let _ = unsafe { wv.Navigate(&HSTRING::from(PREVIEW_URL)) };
                    }
                    let mut r = RECT::default();
                    let _ = unsafe { windows::Win32::UI::WindowsAndMessaging::GetClientRect(preview_hwnd, &mut r) };
                    let _ = unsafe { ctrl.SetBounds(r) };
                    let _ = unsafe { ctrl.SetIsVisible(true) };
                    state.borrow_mut().preview_ctrl = Some(ctrl);
                }
                AppEvent::ZoomReady(ctrl) => {
                    let env = state.borrow().env.clone().unwrap();
                    if let Ok(wv) = unsafe { ctrl.CoreWebView2() } {
                        if let Ok(settings) = unsafe { wv.Settings() } {
                            let _ = unsafe { settings.SetAreDevToolsEnabled(false) };
                            let _ = unsafe { settings.SetIsStatusBarEnabled(false) };
                            let _ = unsafe { settings.SetAreHostObjectsAllowed(false) };
                            let _ = unsafe { settings.SetIsWebMessageEnabled(true) };
                        }
                        let filter = HSTRING::from(format!("{UI_ORIGIN}/*"));
                        let _ = unsafe {
                            wv.AddWebResourceRequestedFilter(&filter, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL)
                        };
                        let mut tok = 0i64;
                        let _ = unsafe {
                            wv.add_WebResourceRequested(
                                &WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
                                    if let Some(args) = args {
                                        let hdr = "Content-Type: text/html; charset=utf-8\r\nContent-Security-Policy: default-src 'self'; script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; object-src 'none'; frame-src 'none'";
                                        if let Some(resp) = memory_response(&env, ZOOM_HTML, hdr) {
                                            let _ = args.SetResponse(&resp);
                                        }
                                    }
                                    Ok(())
                                })),
                                &mut tok,
                            )
                        };
                        let p = proxy.clone();
                        let mut msg_tok = 0i64;
                        let _ = unsafe {
                            wv.add_WebMessageReceived(
                                &WebMessageReceivedEventHandler::create(Box::new(move |_, args| {
                                    if let Some(args) = args {
                                        let mut json = PWSTR::null();
                                        if args.WebMessageAsJson(&mut json).is_ok() {
                                            let txt = pwstr_to_string(json);
                                            if !json.is_null() { CoTaskMemFree(Some(json.0 as *const _)); }
                                            let _ = p.send_event(AppEvent::ZoomIpc(txt));
                                        }
                                    }
                                    Ok(())
                                })),
                                &mut msg_tok,
                            )
                        };
                        let _ = unsafe { wv.Navigate(&HSTRING::from(ZOOM_URL)) };
                    }
                    let mut r = RECT::default();
                    let _ = unsafe { windows::Win32::UI::WindowsAndMessaging::GetClientRect(zoom_hwnd, &mut r) };
                    let _ = unsafe { ctrl.SetBounds(r) };
                    let _ = unsafe { ctrl.SetIsVisible(true) };
                    state.borrow_mut().zoom_ctrl = Some(ctrl);
                }
                AppEvent::ZoomIpc(json) => {
                    let Ok(v) = serde_json::from_str::<serde_json::Value>(&json) else { return };
                    let cmd = v.get("cmd").and_then(|x| x.as_str()).unwrap_or("");
                    let mut st = state.borrow_mut();
                    match cmd {
                        "zoom" => {
                            let delta = v.get("delta").and_then(|x| x.as_f64()).unwrap_or(0.0);
                            st.zoom = (st.zoom + delta).clamp(0.5, 2.5);
                        }
                        "zoomReset" => {
                            st.zoom = 1.0;
                        }
                        _ => return,
                    }
                    let z = st.zoom;
                    st.zoom_hide_at = Some(std::time::Instant::now() + std::time::Duration::from_millis(2500));
                    if let Some(aid) = st.active_id {
                        if let Some(c) = st.tabs.iter().find(|t| t.id == aid).and_then(|t| t.controller.as_ref()) {
                            let _ = unsafe { c.SetZoomFactor(z) };
                        }
                    }
                    if let Some(zc) = &st.zoom_ctrl {
                        if let Ok(wv) = unsafe { zc.CoreWebView2() } {
                            let js = format!("window.__applyZoom && window.__applyZoom({z});");
                            let _ = unsafe { wv.ExecuteScript(&HSTRING::from(js), None) };
                        }
                    }
                    st.push_ui_state();
                    st.push_menu_state();
                }
                AppEvent::TabZoomChanged(z) => {
                    let mut st = state.borrow_mut();
                    st.zoom = z.clamp(0.5, 2.5);
                    let zc_val = st.zoom;
                    let scale = st.scale();
                    let (cw, _) = st.client_size();
                    let zw = (ZOOM_WIDTH_LOGICAL * scale).round() as i32;
                    let zh = (ZOOM_HEIGHT_LOGICAL * scale).round() as i32;
                    let ch = (st.chrome_height_logical() * scale).round() as i32;
                    let mut pt = windows::Win32::Foundation::POINT {
                        x: ((cw - zw) / 2).max(4),
                        y: ch + (12.0 * scale).round() as i32,
                    };
                    unsafe { let _ = windows::Win32::Graphics::Gdi::ClientToScreen(hwnd, &mut pt); }
                    st.zoom_hide_at = Some(std::time::Instant::now() + std::time::Duration::from_millis(2500));
                    if let Some(zc) = &st.zoom_ctrl {
                        if let Ok(wv) = unsafe { zc.CoreWebView2() } {
                            let js = format!("window.__applyZoom && window.__applyZoom({zc_val});");
                            let _ = unsafe { wv.ExecuteScript(&HSTRING::from(js), None) };
                        }
                        let _ = unsafe { zc.SetBounds(RECT { left: 0, top: 0, right: zw, bottom: zh }) };
                    }
                    st.push_ui_state();
                    st.push_menu_state();
                    drop(st);
                    zoom_win.set_outer_position(tao::dpi::PhysicalPosition::new(pt.x, pt.y));
                    zoom_win.set_inner_size(tao::dpi::PhysicalSize::new(zw as u32, zh as u32));
                    zoom_win.set_visible(true);
                }
                AppEvent::MenuIpc(json) => {
                    let Ok(v) = serde_json::from_str::<serde_json::Value>(&json) else { return };
                    let cmd = v.get("cmd").and_then(|x| x.as_str()).unwrap_or("");
                    let hide_menu = || {
                        menu_win.set_visible(false);
                        state.borrow_mut().menu_open = false;
                    };
                    match cmd {
                        "menuReady" => state.borrow().push_menu_state(),
                        "closeMenu" => hide_menu(),
                        "newTab" => {
                            hide_menu();
                            state.borrow_mut().create_tab(NEWTAB_URL.into(), false);
                        }
                        "newGhostTab" => {
                            hide_menu();
                            state.borrow_mut().create_tab(NEWTAB_URL.into(), true);
                        }
                        "newWindow" => {
                            hide_menu();
                            if let Ok(exe) = std::env::current_exe() {
                                let _ = std::process::Command::new(exe).spawn();
                            }
                        }
                        "openBookmarks" => {
                            hide_menu();
                            let mut st = state.borrow_mut();
                            st.settings_open = false;
                            st.bookmarks_open = true;
                            st.layout();
                            st.push_bookmarks_state();
                        }
                        "toggleBookmarksBar" => {
                            hide_menu();
                            let mut st = state.borrow_mut();
                            st.cfg.show_bookmarks_bar = !st.cfg.show_bookmarks_bar;
                            config_io::save(&st.cfg);
                            st.layout();
                            st.push_ui_state();
                            st.push_menu_state();
                        }
                        "cast" => {
                            hide_menu();
                            let _ = std::process::Command::new("explorer.exe")
                                .arg("ms-settings-connectabledevices:devicediscovery")
                                .spawn();
                        }
                        "openCustomize" => {
                            hide_menu();
                            let mut st = state.borrow_mut();
                            st.customize_open = !st.customize_open;
                            st.layout();
                            st.push_ui_state();
                        }
                        "closeCustomize" => {
                            let mut st = state.borrow_mut();
                            st.customize_open = false;
                            st.layout();
                            st.push_ui_state();
                        }
                        "saveToolbars" => {
                            if let Some(arr) = v.get("toolbars") {
                                if let Ok(mut tbs) = serde_json::from_value::<Vec<rules::ToolbarConfig>>(arr.clone()) {
                                    if tbs.is_empty() {
                                        tbs = rules::default_toolbars();
                                    }
                                    let mut st = state.borrow_mut();
                                    st.cfg.toolbars = tbs;
                                    config_io::save(&st.cfg);
                                    st.layout();
                                    st.push_ui_state();
                                }
                            }
                        }
                        "resetToolbars" => {
                            let mut st = state.borrow_mut();
                            st.cfg.toolbars = rules::default_toolbars();
                            st.cfg.show_bookmarks_bar = true;
                            config_io::save(&st.cfg);
                            st.layout();
                            st.push_ui_state();
                        }
                        "toggleAdblock" => {
                            let mut st = state.borrow_mut();
                            st.cfg.adblock_enabled = !st.cfg.adblock_enabled;
                            config_io::save(&st.cfg);
                            st.push_ui_state();
                            st.push_settings_state();
                        }
                        "openExtensions" => {
                            let mut st = state.borrow_mut();
                            st.bookmarks_open = false;
                            st.settings_open = true;
                            st.layout();
                            st.push_settings_state();
                            st.scroll_settings_to("extSec");
                        }
                        "openSettings" => {
                            hide_menu();
                            let mut st = state.borrow_mut();
                            st.bookmarks_open = false;
                            st.settings_open = true;
                            st.layout();
                            st.push_settings_state();
                        }
                        "openSection" => {
                            let sec = v.get("section").and_then(|x| x.as_str()).unwrap_or("").to_string();
                            hide_menu();
                            let mut st = state.borrow_mut();
                            st.bookmarks_open = false;
                            st.settings_open = true;
                            st.layout();
                            st.push_settings_state();
                            st.scroll_settings_to(&sec);
                        }
                        "openDownloads" => {
                            hide_menu();
                            if let Some(profile) = std::env::var_os("USERPROFILE") {
                                let dl = PathBuf::from(profile).join("Downloads");
                                let _ = std::process::Command::new("explorer.exe").arg(dl).spawn();
                            }
                        }
                        "deleteData" => {
                            hide_menu();
                            importer::save_history(&[]);
                            let mut st = state.borrow_mut();
                            st.import_msg = "Browsing history cleared.".into();
                            st.bookmarks_open = false;
                            st.settings_open = true;
                            st.layout();
                            st.push_settings_state();
                        }
                        "zoom" => {
                            let delta = v.get("delta").and_then(|x| x.as_f64()).unwrap_or(0.0);
                            let mut st = state.borrow_mut();
                            st.zoom = (st.zoom + delta).clamp(0.5, 2.5);
                            let z = st.zoom;
                            if let Some(aid) = st.active_id {
                                if let Some(c) = st.tabs.iter().find(|t| t.id == aid).and_then(|t| t.controller.as_ref()) {
                                    let _ = unsafe { c.SetZoomFactor(z) };
                                }
                            }
                            st.push_menu_state();
                        }
                        "toggleFullscreen" => {
                            hide_menu();
                            let mut st = state.borrow_mut();
                            st.fullscreen = !st.fullscreen;
                            let fs = st.fullscreen;
                            drop(st);
                            window.set_fullscreen(if fs { Some(tao::window::Fullscreen::Borderless(None)) } else { None });
                        }
                        "print" => {
                            hide_menu();
                            if let Some(wv) = state.borrow().active_webview() {
                                let _ = unsafe { wv.ExecuteScript(w!("window.print();"), None) };
                            }
                        }
                        "openMedia" => {
                            hide_menu();
                            let mut st = state.borrow_mut();
                            st.settings_open = false;
                            st.bookmarks_open = false;
                            st.create_tab(MEDIA_URL.into(), false);
                        }
                        "exit" => {
                            hide_menu();
                            unsafe {
                                let _ = UnregisterHotKey(Some(hwnd), HK_ON_AIR);
                                let _ = UnregisterHotKey(Some(hwnd), HK_PANIC);
                            }
                            if let Some(h) = obs_handle_loop.borrow_mut().take() {
                                h.stop();
                            }
                            let st = state.borrow();
                            st.save_session();
                            config_io::save(&st.cfg);
                            *control_flow = ControlFlow::Exit;
                        }
                        _ => {}
                    }
                }
                AppEvent::BookmarksIpc(json) => {
                    let Ok(v) = serde_json::from_str::<serde_json::Value>(&json) else { return };
                    let cmd = v.get("cmd").and_then(|x| x.as_str()).unwrap_or("");
                    match cmd {
                        "bookmarksReady" => state.borrow_mut().push_bookmarks_state(),
                        "closeBookmarks" => {
                            let mut st = state.borrow_mut();
                            st.bookmarks_open = false;
                            st.layout();
                        }
                        "openBookmark" => {
                            let url = normalize_input_url(v.get("url").and_then(|x| x.as_str()).unwrap_or(""));
                            let new_tab = v.get("newTab").and_then(|x| x.as_bool()).unwrap_or(false);
                            let ghost = v.get("ghost").and_then(|x| x.as_bool()).unwrap_or(false);
                            let mut st = state.borrow_mut();
                            st.bookmarks_open = false;
                            if new_tab || ghost {
                                st.create_tab(url, ghost);
                            } else if let Some(wv) = st.active_webview() {
                                let _ = unsafe { wv.Navigate(&HSTRING::from(url)) };
                            } else {
                                st.create_tab(url, false);
                            }
                            st.layout();
                        }
                        "addBookmark" => {
                            let title = v.get("title").and_then(|x| x.as_str()).unwrap_or("").to_string();
                            let url = normalize_input_url(v.get("url").and_then(|x| x.as_str()).unwrap_or(""));
                            let folder = v.get("folder").and_then(|x| x.as_str()).unwrap_or("").to_string();
                            let mut list = importer::load_bookmarks();
                            importer::add_bookmark(&mut list, title, url, folder);
                            importer::save_bookmarks(&list);
                            let mut st = state.borrow_mut();
                            st.bookmarks_msg = "Bookmark saved.".into();
                            st.push_ui_state();
                            st.push_bookmarks_state();
                        }
                        "updateBookmark" => {
                            let id = v.get("id").and_then(|x| x.as_u64()).unwrap_or(0);
                            let title = v.get("title").and_then(|x| x.as_str()).unwrap_or("").to_string();
                            let url = normalize_input_url(v.get("url").and_then(|x| x.as_str()).unwrap_or(""));
                            let folder = v.get("folder").and_then(|x| x.as_str()).unwrap_or("").to_string();
                            let mut list = importer::load_bookmarks();
                            let ok = importer::update_bookmark(&mut list, id, title, url, folder);
                            if ok { importer::save_bookmarks(&list); }
                            let mut st = state.borrow_mut();
                            st.bookmarks_msg = if ok { "Bookmark updated.".into() } else { "Bookmark not found.".into() };
                            st.push_ui_state();
                            st.push_bookmarks_state();
                        }
                        "deleteBookmark" => {
                            let id = v.get("id").and_then(|x| x.as_u64()).unwrap_or(0);
                            let mut list = importer::load_bookmarks();
                            if importer::delete_bookmark(&mut list, id) {
                                importer::save_bookmarks(&list);
                            }
                            let mut st = state.borrow_mut();
                            st.bookmarks_msg = "Bookmark deleted.".into();
                            st.push_ui_state();
                            st.push_bookmarks_state();
                        }
                        "moveBookmark" => {
                            let id = v.get("id").and_then(|x| x.as_u64()).unwrap_or(0);
                            let delta = v.get("delta").and_then(|x| x.as_i64()).unwrap_or(0) as i32;
                            let mut list = importer::load_bookmarks();
                            if importer::move_bookmark(&mut list, id, delta) {
                                importer::save_bookmarks(&list);
                            }
                            let mut st = state.borrow_mut();
                            st.push_ui_state();
                            st.push_bookmarks_state();
                        }
                        "renameFolder" => {
                            let old_n = v.get("oldName").and_then(|x| x.as_str()).unwrap_or("");
                            let new_n = v.get("newName").and_then(|x| x.as_str()).unwrap_or("");
                            let mut list = importer::load_bookmarks();
                            let n = importer::rename_folder(&mut list, old_n, new_n);
                            if n > 0 { importer::save_bookmarks(&list); }
                            let mut st = state.borrow_mut();
                            st.bookmarks_msg = format!("Renamed folder ({n} bookmarks updated).");
                            st.push_ui_state();
                            st.push_bookmarks_state();
                        }
                        "deleteFolder" => {
                            let folder = v.get("folder").and_then(|x| x.as_str()).unwrap_or("");
                            let mut list = importer::load_bookmarks();
                            let n = importer::delete_folder(&mut list, folder);
                            if n > 0 { importer::save_bookmarks(&list); }
                            let mut st = state.borrow_mut();
                            st.bookmarks_msg = format!("Moved {n} bookmarks to Bookmarks Bar.");
                            st.push_ui_state();
                            st.push_bookmarks_state();
                        }
                        "exportBookmarks" => {
                            let list = importer::load_bookmarks();
                            let html = importer::export_bookmarks_html(&list);
                            let exp_dir = config_io::app_dir().join("exports");
                            let _ = std::fs::create_dir_all(&exp_dir);
                            let out_path = exp_dir.join("bookmarks-export.html");
                            let msg = if std::fs::write(&out_path, html).is_ok() {
                                format!("Exported {} bookmarks to {}", list.len(), out_path.display())
                            } else {
                                "Failed to write bookmarks export file.".into()
                            };
                            let mut st = state.borrow_mut();
                            st.bookmarks_msg = msg;
                            st.push_bookmarks_state();
                        }
                        _ => {}
                    }
                }
                AppEvent::SettingsIpc(json) => {
                    let Ok(v) = serde_json::from_str::<serde_json::Value>(&json) else { return };
                    let cmd = v.get("cmd").and_then(|x| x.as_str()).unwrap_or("");
                    match cmd {
                        "settingsReady" => state.borrow().push_settings_state(),
                        "closeSettings" => {
                            let mut st = state.borrow_mut();
                            st.settings_open = false;
                            st.layout();
                        }
                        "saveObs" => {
                            let enabled = v.get("enabled").and_then(|x| x.as_bool()).unwrap_or(false);
                            let on_stream = v.get("onStream").and_then(|x| x.as_bool()).unwrap_or(true);
                            let on_record = v.get("onRecord").and_then(|x| x.as_bool()).unwrap_or(true);
                            let port = v.get("port").and_then(|x| x.as_u64()).unwrap_or(4455).clamp(1, 65535) as u16;
                            let pw_in = v.get("password").and_then(|x| x.as_str()).unwrap_or("");
                            let mut st = state.borrow_mut();
                            st.cfg.obs_enabled = enabled;
                            st.cfg.obs_on_stream = on_stream;
                            st.cfg.obs_on_record = on_record;
                            st.cfg.obs_port = port;
                            if !pw_in.is_empty() {
                                st.cfg.obs_password_enc = dpapi::protect_obs_password(pw_in);
                            }
                            config_io::save(&st.cfg);
                            if let Some(h) = obs_handle_loop.borrow_mut().take() {
                                h.stop();
                            }
                            if enabled {
                                let pw = dpapi::unprotect_obs_password(&st.cfg.obs_password_enc);
                                let tx = obs_tx.clone();
                                *obs_handle_loop.borrow_mut() = Some(obs::spawn(port, pw, move |ev| {
                                    let _ = tx.send(ev);
                                }));
                                st.obs_status = (false, false, false, "Connecting to OBS...".into());
                            } else {
                                st.obs_status = (false, false, false, "OBS off".into());
                            }
                            st.push_ui_state();
                            st.push_settings_state();
                        }
                        "openBookmarks" => {
                            let mut st = state.borrow_mut();
                            st.settings_open = false;
                            st.bookmarks_open = true;
                            st.bookmarks_folder = String::new();
                            st.layout();
                            st.push_bookmarks_state();
                        }
                        "openCustomize" => {
                            let mut st = state.borrow_mut();
                            st.settings_open = false;
                            st.customize_open = true;
                            st.layout();
                            st.push_ui_state();
                        }
                        "openMedia" => {
                            let mut st = state.borrow_mut();
                            st.settings_open = false;
                            st.create_tab(MEDIA_URL.into(), false);
                        }
                        "openUrl" => {
                            let url = v.get("url").and_then(|x| x.as_str()).unwrap_or("");
                            if !url.is_empty() {
                                let mut st = state.borrow_mut();
                                st.settings_open = false;
                                st.create_tab(normalize_input_url(url), false);
                            }
                        }
                        "setFlag" => {
                            let key = v.get("key").and_then(|x| x.as_str()).unwrap_or("");
                            let val = v.get("value").and_then(|x| x.as_bool()).unwrap_or(false);
                            let mut st = state.borrow_mut();
                            match key {
                                "strict" => st.cfg.strict = val,
                                "cloak_url" => st.cfg.cloak_url = val,
                                "cloak_tab_titles" => st.cfg.cloak_tab_titles = val,
                                "mouse_gestures" => st.cfg.mouse_gestures = val,
                                "clear_history_on_exit" => st.cfg.clear_history_on_exit = val,
                                "show_bookmarks_bar" => st.cfg.show_bookmarks_bar = val,
                                "adblock_enabled" => st.cfg.adblock_enabled = val,
                                "adblock_auto_update" => st.cfg.adblock_auto_update = val,
                                _ => {}
                            }
                            config_io::save(&st.cfg);
                            st.sync_all_redactions();
                            st.layout();
                            st.push_ui_state();
                            st.push_settings_state();
                        }
                        "setSearchEngine" => {
                            let eng = v.get("engine").and_then(|x| x.as_str()).unwrap_or("duckduckgo").to_string();
                            let mut st = state.borrow_mut();
                            st.cfg.search_engine = eng;
                            config_io::save(&st.cfg);
                            st.push_ui_state();
                            st.push_settings_state();
                        }
                        "zoomReset" => {
                            let mut st = state.borrow_mut();
                            st.zoom = 1.0;
                            if let Some(aid) = st.active_id {
                                if let Some(c) = st.tabs.iter().find(|t| t.id == aid).and_then(|t| t.controller.as_ref()) {
                                    let _ = unsafe { c.SetZoomFactor(1.0) };
                                }
                            }
                            st.push_ui_state();
                            st.push_menu_state();
                        }
                        "saveStartup" => {
                            let mode = v.get("mode").and_then(|x| x.as_str()).unwrap_or("restore").to_string();
                            let url = v.get("url").and_then(|x| x.as_str()).unwrap_or("").trim().to_string();
                            let mut st = state.borrow_mut();
                            st.cfg.startup_mode = mode;
                            st.cfg.startup_url = url;
                            config_io::save(&st.cfg);
                            st.push_settings_state();
                        }
                        "openDownloads" => {
                            if let Some(profile) = std::env::var_os("USERPROFILE") {
                                let dl = PathBuf::from(profile).join("Downloads");
                                let _ = std::process::Command::new("explorer.exe").arg(dl).spawn();
                            }
                        }
                        "resetAllSettings" => {
                            let mut st = state.borrow_mut();
                            st.cfg = SafeConfig::default();
                            config_io::save(&st.cfg);
                            st.reload_adblock_from_cache();
                            st.sync_all_redactions();
                            st.layout();
                            st.push_ui_state();
                            st.push_settings_state();
                        }
                        "setTabSleep" => {
                            let mins = v.get("minutes").and_then(|x| x.as_u64()).unwrap_or(30);
                            let mut st = state.borrow_mut();
                            st.cfg.tab_sleep_minutes = mins;
                            config_io::save(&st.cfg);
                            st.push_settings_state();
                        }
                        "addAllowHost" => {
                            let h = rules::normalize_host(v.get("host").and_then(|x| x.as_str()).unwrap_or(""));
                            if !h.is_empty() {
                                let mut st = state.borrow_mut();
                                if !st.cfg.allowlist.contains(&h) {
                                    st.cfg.allowlist.push(h);
                                    config_io::save(&st.cfg);
                                }
                                st.sync_all_redactions();
                                st.layout();
                                st.push_ui_state();
                                st.push_settings_state();
                            }
                        }
                        "removeAllowHost" => {
                            let h = rules::normalize_host(v.get("host").and_then(|x| x.as_str()).unwrap_or(""));
                            let mut st = state.borrow_mut();
                            st.cfg.allowlist.retain(|x| x != &h);
                            config_io::save(&st.cfg);
                            st.sync_all_redactions();
                            st.layout();
                            st.push_ui_state();
                            st.push_settings_state();
                        }
                        "cast" => {
                            let _ = std::process::Command::new("explorer.exe")
                                .arg("ms-settings-connectabledevices:devicediscovery")
                                .spawn();
                        }
                        "exportBackup" => {
                            let st_ref = state.borrow();
                            let exp_dir = config_io::app_dir().join("exports");
                            let _ = std::fs::create_dir_all(&exp_dir);
                            let out_path = exp_dir.join("safebrowse-backup.json");
                            let msg = match serde_json::to_string_pretty(&st_ref.cfg) {
                                Ok(j) if std::fs::write(&out_path, &j).is_ok() => {
                                    format!("Exported config backup to {}", out_path.display())
                                }
                                _ => "Failed to export backup JSON.".into(),
                            };
                            drop(st_ref);
                            let mut st = state.borrow_mut();
                            st.import_msg = msg;
                            st.push_settings_state();
                        }
                        "updateAdblockNow" => {
                            let mut st = state.borrow_mut();
                            if !st.adblock_updating {
                                st.adblock_updating = true;
                                st.adblock_msg = "Downloading EasyList, EasyPrivacy & uBlock lists...".into();
                                spawn_adblock_update(&st.cfg, adblock_tx.clone());
                            }
                            st.push_settings_state();
                        }
                        "toggleAdblockList" => {
                            let id = v.get("id").and_then(|x| x.as_str()).unwrap_or("").to_string();
                            let enabled = v.get("enabled").and_then(|x| x.as_bool()).unwrap_or(true);
                            let mut st = state.borrow_mut();
                            if enabled {
                                st.cfg.adblock_disabled_lists.retain(|x| x != &id);
                            } else if !st.cfg.adblock_disabled_lists.contains(&id) {
                                st.cfg.adblock_disabled_lists.push(id);
                            }
                            config_io::save(&st.cfg);
                            st.reload_adblock_from_cache();
                            st.adblock_msg = format!("Filter lists updated ({} rules active).", st.adblock.rule_count());
                            st.push_settings_state();
                        }
                        "addAdblockCustomUrl" => {
                            let url = v.get("url").and_then(|x| x.as_str()).unwrap_or("").trim().to_string();
                            if url.starts_with("https://") || url.starts_with("http://") {
                                let mut st = state.borrow_mut();
                                if !st.cfg.adblock_custom_urls.contains(&url) {
                                    st.cfg.adblock_custom_urls.push(url);
                                    config_io::save(&st.cfg);
                                }
                                if !st.adblock_updating {
                                    st.adblock_updating = true;
                                    st.adblock_msg = "Downloading custom filter list...".into();
                                    spawn_adblock_update(&st.cfg, adblock_tx.clone());
                                }
                                st.push_settings_state();
                            }
                        }
                        "removeAdblockCustomUrl" => {
                            let url = v.get("url").and_then(|x| x.as_str()).unwrap_or("");
                            let mut st = state.borrow_mut();
                            st.cfg.adblock_custom_urls.retain(|x| x != url);
                            config_io::save(&st.cfg);
                            st.reload_adblock_from_cache();
                            st.push_settings_state();
                        }
                        "addAdblockAllow" => {
                            let host = rules::normalize_host(v.get("host").and_then(|x| x.as_str()).unwrap_or(""));
                            if !host.is_empty() {
                                let mut st = state.borrow_mut();
                                if !st.cfg.adblock_allowlist.contains(&host) {
                                    st.cfg.adblock_allowlist.push(host);
                                    config_io::save(&st.cfg);
                                }
                                st.reload_adblock_from_cache();
                                st.push_settings_state();
                            }
                        }
                        "removeAdblockAllow" => {
                            let host = rules::normalize_host(v.get("host").and_then(|x| x.as_str()).unwrap_or(""));
                            let mut st = state.borrow_mut();
                            st.cfg.adblock_allowlist.retain(|x| x != &host);
                            config_io::save(&st.cfg);
                            st.reload_adblock_from_cache();
                            st.push_settings_state();
                        }
                        "addAutofill" => {
                            if let Some(p) = v.get("profile") {
                                let prof = importer::AutofillProfile {
                                    id: 0,
                                    name: p.get("name").and_then(|x| x.as_str()).unwrap_or("").trim().into(),
                                    email: p.get("email").and_then(|x| x.as_str()).unwrap_or("").trim().into(),
                                    phone: p.get("phone").and_then(|x| x.as_str()).unwrap_or("").trim().into(),
                                    address: p.get("address").and_then(|x| x.as_str()).unwrap_or("").trim().into(),
                                    city: p.get("city").and_then(|x| x.as_str()).unwrap_or("").trim().into(),
                                    state: p.get("state").and_then(|x| x.as_str()).unwrap_or("").trim().into(),
                                    postal: p.get("postal").and_then(|x| x.as_str()).unwrap_or("").trim().into(),
                                };
                                let mut list = importer::load_autofill_profiles();
                                importer::merge_autofill_profiles(&mut list, vec![prof]);
                                importer::save_autofill_profiles(&list);
                                let mut st = state.borrow_mut();
                                st.import_msg = "Autofill profile saved.".into();
                                st.push_settings_state();
                            }
                        }
                        "deleteAutofill" => {
                            let id = v.get("id").and_then(|x| x.as_u64()).unwrap_or(0);
                            let mut list = importer::load_autofill_profiles();
                            list.retain(|x| x.id != id);
                            importer::save_autofill_profiles(&list);
                            state.borrow().push_settings_state();
                        }
                        "copyAutofill" => {
                            let id = v.get("id").and_then(|x| x.as_u64()).unwrap_or(0);
                            let list = importer::load_autofill_profiles();
                            if let Some(p) = list.iter().find(|x| x.id == id) {
                                let text = [
                                    p.name.as_str(),
                                    p.email.as_str(),
                                    p.phone.as_str(),
                                    p.address.as_str(),
                                    p.city.as_str(),
                                    p.state.as_str(),
                                    p.postal.as_str(),
                                ]
                                .into_iter()
                                .filter(|s| !s.is_empty())
                                .collect::<Vec<_>>()
                                .join("\n");
                                copy_to_clipboard(&text);
                                let mut st = state.borrow_mut();
                                st.import_msg = "Copied autofill profile to clipboard.".into();
                                st.push_settings_state();
                            }
                        }
                        "blurAutofill" => {
                            let id = v.get("id").and_then(|x| x.as_u64()).unwrap_or(0);
                            let list = importer::load_autofill_profiles();
                            let mut added = 0usize;
                            if let Some(p) = list.iter().find(|x| x.id == id) {
                                let mut st = state.borrow_mut();
                                for field in [&p.name, &p.email, &p.phone, &p.address] {
                                    if field.len() >= 2 && !st.cfg.redact_terms.iter().any(|x| x.eq_ignore_ascii_case(field)) {
                                        st.cfg.redact_terms.push(field.clone());
                                        added += 1;
                                    }
                                }
                                if added > 0 {
                                    config_io::save(&st.cfg);
                                    st.sync_all_redactions();
                                }
                                st.import_msg = format!("Added {added} field(s) from autofill profile to Stream Safe blur list.");
                                st.push_settings_state();
                            }
                        }
                        "addHost" => {
                            let h = rules::normalize_host(v.get("host").and_then(|x| x.as_str()).unwrap_or(""));
                            if !h.is_empty() {
                                let mut st = state.borrow_mut();
                                if !st.cfg.blocklist.contains(&h) {
                                    st.cfg.blocklist.push(h);
                                    config_io::save(&st.cfg);
                                }
                                st.sync_all_redactions();
                                st.layout();
                                st.push_ui_state();
                                st.push_settings_state();
                            }
                        }
                        "removeHost" => {
                            let h = rules::normalize_host(v.get("host").and_then(|x| x.as_str()).unwrap_or(""));
                            let mut st = state.borrow_mut();
                            st.cfg.blocklist.retain(|x| x != &h);
                            st.cfg.site_levels.remove(&h);
                            config_io::save(&st.cfg);
                            st.sync_all_redactions();
                            st.layout();
                            st.push_ui_state();
                            st.push_settings_state();
                        }
                        "setSiteLevel" => {
                            let h = rules::normalize_host(v.get("host").and_then(|x| x.as_str()).unwrap_or(""));
                            let lvl = match v.get("level").and_then(|x| x.as_str()).unwrap_or("cover") {
                                "blur" => ShieldLevel::Blur,
                                "redact" => ShieldLevel::Redact,
                                _ => ShieldLevel::Cover,
                            };
                            if !h.is_empty() {
                                let mut st = state.borrow_mut();
                                if lvl == ShieldLevel::Cover { st.cfg.site_levels.remove(&h); }
                                else { st.cfg.site_levels.insert(h, lvl); }
                                config_io::save(&st.cfg);
                                st.sync_all_redactions();
                                st.layout();
                                st.push_ui_state();
                                st.push_settings_state();
                            }
                        }
                        "clearHistory" => {
                            importer::save_history(&[]);
                            let mut st = state.borrow_mut();
                            st.import_msg = "History cleared.".into();
                            st.push_settings_state();
                        }
                        "addVaultItem" => {
                            let cat = v.get("category").and_then(|x| x.as_str()).unwrap_or("").to_string();
                            let title = v.get("title").and_then(|x| x.as_str()).unwrap_or("").to_string();
                            let sub = v.get("subtitle").and_then(|x| x.as_str()).unwrap_or("").to_string();
                            let sec = v.get("secret").and_then(|x| x.as_str()).unwrap_or("");
                            if !cat.is_empty() && !title.is_empty() {
                                let mut items = vault::load_all();
                                vault::add_item(&mut items, cat, title, sub, sec);
                                vault::save_all(&items);
                                state.borrow().push_settings_state();
                            }
                        }
                        "deleteVaultItem" => {
                            let id = v.get("id").and_then(|x| x.as_u64()).unwrap_or(0);
                            let mut items = vault::load_all();
                            if vault::delete_item(&mut items, id) {
                                vault::save_all(&items);
                            }
                            state.borrow().push_settings_state();
                        }
                        "copyVaultItem" => {
                            let id = v.get("id").and_then(|x| x.as_u64()).unwrap_or(0);
                            let items = vault::load_all();
                            if let Some(item) = items.iter().find(|x| x.id == id) {
                                let secret = vault::reveal_secret(item);
                                if !secret.is_empty() {
                                    copy_to_clipboard(&secret);
                                }
                            }
                        }
                        "copyVaultPw" => {
                            if let Some(idx) = v.get("index").and_then(|x| x.as_u64()) {
                                let vault = load_vault();
                                if let Some(item) = vault.get(idx as usize) {
                                    let pw = dpapi::unprotect_secret(&item.password_enc);
                                    if !pw.is_empty() {
                                        copy_to_clipboard(&pw);
                                        let mut st = state.borrow_mut();
                                        st.import_msg = format!("Copied password for {} to clipboard.", item.name);
                                        st.push_settings_state();
                                    }
                                }
                            }
                        }
                        "setTheme" => {
                            let id = v.get("id").and_then(|x| x.as_str()).unwrap_or("imc-default").to_string();
                            let mut st = state.borrow_mut();
                            st.cfg.active_theme = id;
                            config_io::save(&st.cfg);
                            st.theme_msg = "Theme applied.".into();
                            st.push_ui_state();
                            st.push_settings_state();
                            st.push_bookmarks_state();
                            st.push_menu_state();
                        }
                        "downloadTheme" => {
                            let url = v.get("url").and_then(|x| x.as_str()).unwrap_or("").trim().to_string();
                            let mut st = state.borrow_mut();
                            match theme::download_and_install(&url) {
                                Ok(t) => {
                                    st.cfg.active_theme = t.id.clone();
                                    config_io::save(&st.cfg);
                                    st.theme_msg = format!("Installed & applied theme '{}'.", t.name);
                                }
                                Err(e) => {
                                    st.theme_msg = e;
                                }
                            }
                            st.push_ui_state();
                            st.push_settings_state();
                        }
                        "removeTheme" => {
                            let id = v.get("id").and_then(|x| x.as_str()).unwrap_or("");
                            let mut st = state.borrow_mut();
                            if theme::remove_theme(id) {
                                if st.cfg.active_theme == id {
                                    st.cfg.active_theme = "imc-default".into();
                                    config_io::save(&st.cfg);
                                }
                                st.theme_msg = "Theme removed.".into();
                            }
                            st.push_ui_state();
                            st.push_settings_state();
                        }
                        "saveBridge" => {
                            let enabled = v.get("enabled").and_then(|x| x.as_bool()).unwrap_or(false);
                            let port = v.get("port").and_then(|x| x.as_u64()).unwrap_or(8829).clamp(1, 65535) as u16;
                            let mut st = state.borrow_mut();
                            st.cfg.bridge_enabled = enabled;
                            st.cfg.bridge_port = port;
                            config_io::save(&st.cfg);
                            if let Some(h) = bridge_handle_loop.borrow_mut().take() {
                                h.stop();
                            }
                            if enabled {
                                let tx = bridge_tx.clone();
                                *bridge_handle_loop.borrow_mut() = Some(bridge::spawn(port, move |ev| {
                                    let _ = tx.send(ev);
                                }));
                                st.bridge_status = format!("Waiting for bridge on 127.0.0.1:{port}...");
                            } else {
                                st.bridge_status = "Bridge off".into();
                            }
                            st.push_settings_state();
                        }
                        "pinExtension" => {
                            let id = v.get("id").and_then(|x| x.as_str()).unwrap_or("");
                            let key = format!("ext:{id}");
                            let mut st = state.borrow_mut();
                            if !id.is_empty() {
                                if st.cfg.toolbars.is_empty() {
                                    st.cfg.toolbars = rules::default_toolbars();
                                }
                                if !st.cfg.toolbars[0].items.contains(&key) {
                                    st.cfg.toolbars[0].items.push(key);
                                    config_io::save(&st.cfg);
                                    st.ext_msg = "Extension pinned to toolbar!".into();
                                } else {
                                    st.ext_msg = "Extension is already on the toolbar.".into();
                                }
                                st.push_ui_state();
                                st.push_settings_state();
                            }
                        }
                        "removeExtension" => {
                            let id = v.get("id").and_then(|x| x.as_str()).unwrap_or("");
                            let key = format!("ext:{id}");
                            let mut st = state.borrow_mut();
                            st.cfg.extensions.retain(|e| e.id != id);
                            for tb in &mut st.cfg.toolbars {
                                tb.items.retain(|it| it != &key);
                            }
                            config_io::save(&st.cfg);
                            st.ext_msg = "Extension removed from toolbar list.".into();
                            st.push_ui_state();
                            st.push_settings_state();
                        }
                        "loadExtension" => {
                            let path = v.get("path").and_then(|x| x.as_str()).unwrap_or("").trim().to_string();
                            let ext_name = std::fs::read_to_string(PathBuf::from(&path).join("manifest.json"))
                                .ok()
                                .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
                                .and_then(|j| j.get("name").and_then(|n| n.as_str()).map(String::from))
                                .filter(|s| !s.trim().is_empty())
                                .unwrap_or_else(|| {
                                    PathBuf::from(&path)
                                        .file_name()
                                        .map(|n| n.to_string_lossy().to_string())
                                        .unwrap_or_else(|| "Extension".into())
                                });
                            let ext_id: String = ext_name
                                .to_ascii_lowercase()
                                .chars()
                                .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
                                .collect::<String>()
                                .trim_matches('-')
                                .to_string();
                            let ext_id = if ext_id.is_empty() { "ext".into() } else { ext_id };
                            {
                                let mut st = state.borrow_mut();
                                if !st.cfg.extensions.iter().any(|e| e.path == path || e.id == ext_id) {
                                    st.cfg.extensions.push(rules::ExtensionEntry {
                                        id: ext_id.clone(),
                                        name: ext_name.clone(),
                                        path: path.clone(),
                                    });
                                    config_io::save(&st.cfg);
                                }
                                st.push_ui_state();
                                st.push_settings_state();
                            }
                            let ui_opt = state.borrow().ui.clone();
                            let p = proxy.clone();
                            if let Some(ui) = ui_opt {
                                if let Ok(wv) = unsafe { ui.CoreWebView2() } {
                                    if let Ok(wv13) = wv.cast::<ICoreWebView2_13>() {
                                        if let Ok(prof) = unsafe { wv13.Profile() } {
                                            if let Ok(prof7) = prof.cast::<ICoreWebView2Profile7>() {
                                                let handler = ProfileAddBrowserExtensionCompletedHandler::create(Box::new(move |hr, _ext| {
                                                    let msg = if hr.is_ok() {
                                                        "MV3 extension loaded into WebView2 profile.".to_string()
                                                    } else {
                                                        format!("Failed to load extension (ensure WebView2 browser extensions are enabled): {hr:?}")
                                                    };
                                                    let _ = p.send_event(AppEvent::ExtLoaded(msg));
                                                    Ok(())
                                                }));
                                                let _ = unsafe { prof7.AddBrowserExtension(&HSTRING::from(path), &handler) };
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        "addTerm" => {
                            let t = v.get("term").and_then(|x| x.as_str()).unwrap_or("").trim().to_string();
                            if t.len() >= 2 {
                                let mut st = state.borrow_mut();
                                if !st.cfg.redact_terms.iter().any(|x| x.eq_ignore_ascii_case(&t)) {
                                    st.cfg.redact_terms.push(t);
                                    config_io::save(&st.cfg);
                                    st.sync_all_redactions();
                                }
                                st.push_settings_state();
                            }
                        }
                        "removeTerm" => {
                            let target = v.get("term").and_then(|x| x.as_str()).unwrap_or("").to_ascii_lowercase();
                            let mut st = state.borrow_mut();
                            st.cfg.redact_terms.retain(|x| x.to_ascii_lowercase() != target);
                            config_io::save(&st.cfg);
                            st.sync_all_redactions();
                            st.push_settings_state();
                        }
                        "importBrowserOpenTabs" => {
                            let want = v.get("browser").and_then(|x| x.as_str()).unwrap_or("");
                            let found = importer::detected_browsers().into_iter().find(|b| b.name == want);
                            let mut st = state.borrow_mut();
                            let mut tabs: Vec<importer::OpenTab> = Vec::new();
                            if let Some(b) = found {
                                if let Some(sd) = b.sessions_dir {
                                    if let Ok(t) = importer::import_chromium_open_tabs(&sd) {
                                        tabs.extend(t);
                                    }
                                }
                                if let Some(fs_path) = b.firefox_session {
                                    if let Ok(t) = importer::import_firefox_open_tabs(&fs_path) {
                                        tabs.extend(t);
                                    }
                                }
                                if !tabs.is_empty() {
                                    let mut cur_bm = importer::load_bookmarks();
                                    let incoming_bm: Vec<importer::Bookmark> = tabs
                                        .iter()
                                        .map(|t| importer::Bookmark {
                                            id: 0,
                                            title: if t.title.is_empty() { t.url.clone() } else { t.title.clone() },
                                            url: t.url.clone(),
                                            folder: format!("Open Tabs ({want})"),
                                            created_at: 0,
                                        })
                                        .collect();
                                    importer::merge_bookmarks(&mut cur_bm, incoming_bm);
                                    importer::save_bookmarks(&cur_bm);
                                    let count = tabs.len();
                                    for t in tabs.into_iter().take(25) {
                                        st.create_tab(t.url, false);
                                    }
                                    st.import_msg = format!("Imported & opened {count} open tab(s) from {want} (also saved in Bookmarks folder).");
                                } else {
                                    st.import_msg = format!("No saved open tabs found in {want}.");
                                }
                            } else {
                                st.import_msg = format!("{want} profile not found.");
                            }
                            st.push_ui_state();
                            st.push_bookmarks_state();
                            st.push_settings_state();
                        }
                        "importBrowserAll" | "importBrowserBookmarks" => {
                            let want = v.get("browser").and_then(|x| x.as_str()).unwrap_or("");
                            let found = importer::detected_browsers().into_iter().find(|b| b.name == want);
                            let mut st = state.borrow_mut();
                            st.import_msg = if let Some(b) = found {
                                let mut bm_added = 0usize;
                                let mut hist_added = 0usize;
                                let mut af_added = 0usize;
                                let mut tabs_added = 0usize;

                                if let Some(bm_path) = b.bookmarks {
                                    if let Ok(txt) = std::fs::read_to_string(&bm_path) {
                                        let parsed = importer::parse_bookmarks_auto(&txt);
                                        let mut cur = importer::load_bookmarks();
                                        bm_added += importer::merge_bookmarks(&mut cur, parsed);
                                        importer::save_bookmarks(&cur);
                                    }
                                }
                                if let Some(hi_path) = b.history {
                                    if let Ok(parsed) = importer::import_chromium_history(&hi_path, 500) {
                                        let mut cur = importer::load_history();
                                        hist_added += importer::merge_history(&mut cur, parsed);
                                        importer::save_history(&cur);
                                    }
                                }
                                if let Some(wd_path) = b.web_data {
                                    if let Ok((profiles, _terms)) = importer::import_chromium_autofill_profiles(&wd_path) {
                                        let mut cur = importer::load_autofill_profiles();
                                        af_added += importer::merge_autofill_profiles(&mut cur, profiles);
                                        importer::save_autofill_profiles(&cur);
                                    }
                                }
                                if let Some(sd) = b.sessions_dir {
                                    if let Ok(tabs) = importer::import_chromium_open_tabs(&sd) {
                                        tabs_added = tabs.len();
                                        if tabs_added > 0 {
                                            let mut cur_bm = importer::load_bookmarks();
                                            let incoming: Vec<importer::Bookmark> = tabs
                                                .into_iter()
                                                .map(|t| importer::Bookmark {
                                                    id: 0,
                                                    title: if t.title.is_empty() { t.url.clone() } else { t.title },
                                                    url: t.url,
                                                    folder: format!("Open Tabs ({want})"),
                                                    created_at: 0,
                                                })
                                                .collect();
                                            bm_added += importer::merge_bookmarks(&mut cur_bm, incoming);
                                            importer::save_bookmarks(&cur_bm);
                                        }
                                    }
                                }
                                if let Some(places) = b.firefox_places {
                                    if let Ok((bms, hist)) = importer::import_firefox_places(&places, 500) {
                                        let mut cur_bm = importer::load_bookmarks();
                                        bm_added += importer::merge_bookmarks(&mut cur_bm, bms);
                                        importer::save_bookmarks(&cur_bm);
                                        let mut cur_hi = importer::load_history();
                                        hist_added += importer::merge_history(&mut cur_hi, hist);
                                        importer::save_history(&cur_hi);
                                    }
                                }
                                if let Some(fs_path) = b.firefox_session {
                                    if let Ok(tabs) = importer::import_firefox_open_tabs(&fs_path) {
                                        tabs_added += tabs.len();
                                        if !tabs.is_empty() {
                                            let mut cur_bm = importer::load_bookmarks();
                                            let incoming: Vec<importer::Bookmark> = tabs
                                                .into_iter()
                                                .map(|t| importer::Bookmark {
                                                    id: 0,
                                                    title: if t.title.is_empty() { t.url.clone() } else { t.title },
                                                    url: t.url,
                                                    folder: format!("Open Tabs ({want})"),
                                                    created_at: 0,
                                                })
                                                .collect();
                                            bm_added += importer::merge_bookmarks(&mut cur_bm, incoming);
                                            importer::save_bookmarks(&cur_bm);
                                        }
                                    }
                                }
                                format!(
                                    "Imported from {want}: +{bm_added} bookmarks, +{hist_added} history, +{af_added} autofill profiles, {tabs_added} open tabs saved."
                                )
                            } else {
                                format!("{want} profile not found.")
                            };
                            st.push_ui_state();
                            st.push_bookmarks_state();
                            st.push_settings_state();
                        }
                        "importFile" => {
                            let kind = v.get("kind").and_then(|x| x.as_str()).unwrap_or("");
                            let text = v.get("text").and_then(|x| x.as_str()).unwrap_or("");
                            let mut st = state.borrow_mut();
                            st.import_msg = match kind {
                                "bookmarks" => {
                                    let parsed = importer::parse_bookmarks_auto(text);
                                    let mut cur = importer::load_bookmarks();
                                    let n = importer::merge_bookmarks(&mut cur, parsed);
                                    importer::save_bookmarks(&cur);
                                    format!("Imported {n} new bookmarks (total: {}).", cur.len())
                                }
                                "passwords" => {
                                    let logins = importer::parse_passwords_csv(text);
                                    let n = logins.len();
                                    let dir = config_io::app_dir();
                                    let _ = std::fs::create_dir_all(&dir);
                                    if let Ok(j) = serde_json::to_string_pretty(&logins) {
                                        let _ = std::fs::write(dir.join("passwords.json"), j);
                                    }
                                    format!("Imported & DPAPI-encrypted {n} logins.")
                                }
                                "autofill" => {
                                    let (profiles, _terms) = importer::parse_autofill_csv(text);
                                    let mut cur = importer::load_autofill_profiles();
                                    let added = importer::merge_autofill_profiles(&mut cur, profiles);
                                    importer::save_autofill_profiles(&cur);
                                    format!("Imported {added} autofill profiles (click +Blur on any profile to also redact on stream).")
                                }
                                "theme" => {
                                    match theme::install_from_json(text) {
                                        Ok(t) => {
                                            st.cfg.active_theme = t.id.clone();
                                            config_io::save(&st.cfg);
                                            st.theme_msg = format!("Installed & applied theme '{}'.", t.name);
                                            format!("Theme '{}' installed!", t.name)
                                        }
                                        Err(e) => {
                                            st.theme_msg = e.clone();
                                            e
                                        }
                                    }
                                }
                                "backup" => {
                                    match serde_json::from_str::<SafeConfig>(text) {
                                        Ok(loaded) => {
                                            st.cfg = loaded;
                                            config_io::save(&st.cfg);
                                            st.reload_adblock_from_cache();
                                            st.sync_all_redactions();
                                            st.layout();
                                            "Restored SafeBrowse config backup!".into()
                                        }
                                        Err(e) => format!("Invalid backup JSON: {e}"),
                                    }
                                }
                                _ => "Unknown import type.".into(),
                            };
                            st.push_ui_state();
                            st.push_settings_state();
                        }
                        _ => {}
                    }
                }
                AppEvent::TabReady { id, controller } => {
                    if let Ok(wv) = unsafe { controller.CoreWebView2() } {
                        // Lock down page controller: no WebView2 IPC or host objects, no hover URL status bar
                        if let Ok(settings) = unsafe { wv.Settings() } {
                            let _ = unsafe { settings.SetIsWebMessageEnabled(false) };
                            let _ = unsafe { settings.SetAreHostObjectsAllowed(false) };
                            let _ = unsafe { settings.SetIsStatusBarEnabled(false) };
                        }
                        let p = proxy.clone();
                        let mut t_tok = 0i64;
                        let _ = unsafe {
                            wv.add_DocumentTitleChanged(
                                &DocumentTitleChangedEventHandler::create(Box::new(move |sender, _| {
                                    if let Some(s) = sender {
                                        let mut tit = PWSTR::null();
                                        let _ = s.DocumentTitle(&mut tit);
                                        let title = pwstr_to_string(tit);
                                        if !tit.is_null() {
                                            CoTaskMemFree(Some(tit.0 as *const _));
                                        }
                                        let _ = p.send_event(AppEvent::TabTitle { id, title });
                                    }
                                    Ok(())
                                })),
                                &mut t_tok,
                            )
                        };
                        let p = proxy.clone();
                        let mut nc_tok = 0i64;
                        let _ = unsafe {
                            wv.add_NavigationCompleted(
                                &NavigationCompletedEventHandler::create(Box::new(move |_, _| {
                                    let _ = p.send_event(AppEvent::TabNavDone { id });
                                    Ok(())
                                })),
                                &mut nc_tok,
                            )
                        };
                        let p = proxy.clone();
                        let mut s_tok = 0i64;
                        let _ = unsafe {
                            wv.add_SourceChanged(
                                &SourceChangedEventHandler::create(Box::new(move |sender, _| {
                                    if let Some(s) = sender {
                                        let mut uri = PWSTR::null();
                                        let _ = s.Source(&mut uri);
                                        let url = pwstr_to_string(uri);
                                        if !uri.is_null() {
                                            CoTaskMemFree(Some(uri.0 as *const _));
                                        }
                                        let _ = p.send_event(AppEvent::TabUrl { id, url });
                                    }
                                    Ok(())
                                })),
                                &mut s_tok,
                            )
                        };
                        if let Ok(wv15) = wv.cast::<ICoreWebView2_15>() {
                            let p = proxy.clone();
                            let mut f_tok = 0i64;
                            let _ = unsafe {
                                wv15.add_FaviconChanged(
                                    &FaviconChangedEventHandler::create(Box::new(move |sender, _| {
                                        if let Some(s) = sender {
                                            if let Ok(s15) = s.cast::<ICoreWebView2_15>() {
                                                let p2 = p.clone();
                                                let handler = GetFaviconCompletedHandler::create(Box::new(move |hr, stream| {
                                                    if hr.is_ok() {
                                                        if let Some(st) = stream {
                                                            let mut buf = Vec::new();
                                                            let mut chunk = [0u8; 4096];
                                                            loop {
                                                                let mut read = 0u32;
                                                                let hr_r = st.Read(
                                                                    chunk.as_mut_ptr() as *mut _,
                                                                    chunk.len() as u32,
                                                                    Some(&mut read),
                                                                );
                                                                if hr_r.is_err() || read == 0 {
                                                                    break;
                                                                }
                                                                buf.extend_from_slice(&chunk[..read as usize]);
                                                                if buf.len() > 262_144 {
                                                                    break;
                                                                }
                                                            }
                                                            if !buf.is_empty() {
                                                                let _ = p2.send_event(AppEvent::TabFavicon { id, png: buf });
                                                            }
                                                        }
                                                    }
                                                    Ok(())
                                                }));
                                                let _ = s15.GetFavicon(COREWEBVIEW2_FAVICON_IMAGE_FORMAT_PNG, &handler);
                                            }
                                        }
                                        Ok(())
                                    })),
                                    &mut f_tok,
                                )
                            };
                        }
                        if let Ok(wv8) = wv.cast::<ICoreWebView2_8>() {
                            let p = proxy.clone();
                            let mut a_tok = 0i64;
                            let _ = unsafe {
                                wv8.add_IsDocumentPlayingAudioChanged(
                                    &IsDocumentPlayingAudioChangedEventHandler::create(Box::new(
                                        move |sender, _| {
                                            if let Some(s) = sender {
                                                if let Ok(s8) = s.cast::<ICoreWebView2_8>() {
                                                    let mut playing = windows::core::BOOL::from(false);
                                                    let _ = s8.IsDocumentPlayingAudio(&mut playing);
                                                    let _ = p.send_event(AppEvent::TabAudio { id, playing: playing.as_bool() });
                                                }
                                            }
                                            Ok(())
                                        },
                                    )),
                                    &mut a_tok,
                                )
                            };
                            let p = proxy.clone();
                            let mut m_tok = 0i64;
                            let _ = unsafe {
                                wv8.add_IsMutedChanged(
                                    &IsMutedChangedEventHandler::create(Box::new(move |sender, _| {
                                        if let Some(s) = sender {
                                            if let Ok(s8) = s.cast::<ICoreWebView2_8>() {
                                                let mut muted = windows::core::BOOL::from(false);
                                                let _ = s8.IsMuted(&mut muted);
                                                let _ = p.send_event(AppEvent::TabMuted { id, muted: muted.as_bool() });
                                            }
                                        }
                                        Ok(())
                                    })),
                                    &mut m_tok,
                                )
                            };
                        }
                        // Inject all-frame pure-DOM redaction, mouse gestures & best-effort setSinkId() audio shim before first paint
                        let _ = unsafe {
                            wv.AddScriptToExecuteOnDocumentCreated(&HSTRING::from(REDACT_JS), None)
                        };
                        let _ = unsafe {
                            wv.AddScriptToExecuteOnDocumentCreated(&HSTRING::from(GESTURES_JS), None)
                        };
                        let _ = unsafe {
                            wv.AddScriptToExecuteOnDocumentCreated(&HSTRING::from(AUTOFILL_JS), None)
                        };
                        let _ = unsafe {
                            wv.AddScriptToExecuteOnDocumentCreated(&HSTRING::from(AUDIO_ROUTE_JS), None)
                        };
                        // Targeted adblock filter (excludes MEDIA/FONT so video streams bypass COM marshaling)
                        for ctx in [
                            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_SCRIPT,
                            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_STYLESHEET,
                            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE,
                            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_XML_HTTP_REQUEST,
                        ] {
                            let _ = unsafe { wv.AddWebResourceRequestedFilter(w!("*"), ctx) };
                        }
                        let _ = unsafe {
                            wv.AddWebResourceRequestedFilter(&HSTRING::from(format!("{UI_ORIGIN}/*")), COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL)
                        };
                        let env_ab = state.borrow().env.clone();
                        let state_ab = state.clone();
                        let mut ab_tok = 0i64;
                        let _ = unsafe {
                            wv.add_WebResourceRequested(
                                &WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
                                    let (Some(args), Some(env)) = (args, env_ab.as_ref()) else { return Ok(()) };
                                    if let Ok(req) = args.Request() {
                                        let mut uri = PWSTR::null();
                                        let _ = req.Uri(&mut uri);
                                        let u = pwstr_to_string(uri);
                                        if !uri.is_null() { CoTaskMemFree(Some(uri.0 as *const _)); }
                                        if u.starts_with(MEDIA_URL) {
                                            if let Some(resp) = memory_response(env, MEDIA_HTML, "Content-Type: text/html; charset=utf-8") {
                                                let _ = args.SetResponse(&resp);
                                            }
                                            return Ok(());
                                        }
                                        if u.starts_with(ADBLOCK_URL) {
                                            let html = state_ab
                                                .try_borrow()
                                                .map(|s| render_adblock_html(&s.cfg, &s.adblock, &s.adblock_meta))
                                                .unwrap_or_else(|_| ADBLOCK_HTML.to_string());
                                            if let Some(resp) = memory_response_owned(env, html, "Content-Type: text/html; charset=utf-8") {
                                                let _ = args.SetResponse(&resp);
                                            }
                                            return Ok(());
                                        }
                                        if u.starts_with(NEWTAB_URL) {
                                            let eng = state_ab.try_borrow().map(|s| s.cfg.search_engine.clone()).unwrap_or_else(|_| "duckduckgo".into());
                                            let html = render_newtab_html(&eng);
                                            if let Some(resp) = memory_response_owned(env, html, "Content-Type: text/html; charset=utf-8") {
                                                let _ = args.SetResponse(&resp);
                                            }
                                            return Ok(());
                                        }
                                        let (ab_on, eng) = state_ab
                                            .try_borrow()
                                            .map(|s| (s.cfg.adblock_enabled, s.adblock.clone()))
                                            .unwrap_or((false, adblock::AdblockEngine::baseline(&[])));
                                        if ab_on && eng.should_block(&u) {
                                            let (code, hdr, body) = adblock::empty_response_for_context(
                                                if u.ends_with(".js") { "script" } else if u.ends_with(".css") { "stylesheet" } else if u.ends_with(".png") || u.ends_with(".gif") || u.ends_with(".jpg") { "image" } else { "xhr" }
                                            );
                                            if let Some(resp) = memory_response_bytes(env, code, body, hdr) {
                                                let _ = args.SetResponse(&resp);
                                            }
                                        }
                                    }
                                    Ok(())
                                })),
                                &mut ab_tok,
                            )
                        };
                        if let Some(url) = state.borrow().tabs.iter().find(|t| t.id == id).map(|t| t.url.clone()) {
                            let _ = unsafe { wv.Navigate(&HSTRING::from(url)) };
                        }
                    }
                    let mut st = state.borrow_mut();
                    if let Some(t) = st.tabs.iter_mut().find(|t| t.id == id) {
                        let p_z = proxy.clone();
                        let mut z_tok = 0i64;
                        let _ = unsafe {
                            controller.add_ZoomFactorChanged(
                                &ZoomFactorChangedEventHandler::create(Box::new(move |sender, _| {
                                    if let Some(s) = sender {
                                        let mut z = 1.0f64;
                                        if s.ZoomFactor(&mut z).is_ok() {
                                            let _ = p_z.send_event(AppEvent::TabZoomChanged(z));
                                        }
                                    }
                                    Ok(())
                                })),
                                &mut z_tok,
                            )
                        };
                        t.controller = Some(controller);
                    }
                    st.sync_all_redactions();
                    st.layout();
                    st.push_ui_state();
                }
                AppEvent::TabTitle { id, title } => {
                    let mut st = state.borrow_mut();
                    if let Some(t) = st.tabs.iter_mut().find(|t| t.id == id) {
                        t.title = title;
                    }
                    st.layout();
                    st.push_ui_state();
                }
                AppEvent::TabUrl { id, url } => {
                    let mut st = state.borrow_mut();
                    let mut record = None;
                    if let Some(t) = st.tabs.iter_mut().find(|t| t.id == id) {
                        t.url = url.clone();
                        if !t.ghost {
                            record = Some((url, t.title.clone()));
                        }
                    }
                    st.sync_all_redactions();
                    st.layout();
                    st.push_ui_state();
                    st.save_session();
                    drop(st);
                    if let Some((u, tit)) = record {
                        importer::record_visit(&u, &tit);
                    }
                }
                AppEvent::TabNavDone { id } => {
                    let st = state.borrow();
                    if let Some(t) = st.tabs.iter().find(|t| t.id == id) {
                        st.sync_tab_redaction(t);
                    }
                }
                AppEvent::TabFavicon { id, png } => {
                    let mut st = state.borrow_mut();
                    if let Some(t) = st.tabs.iter_mut().find(|t| t.id == id) {
                        t.favicon_png = png;
                    }
                    st.layout();
                }
                AppEvent::TabAudio { id, playing } => {
                    let mut st = state.borrow_mut();
                    if let Some(t) = st.tabs.iter_mut().find(|t| t.id == id) {
                        t.playing = playing;
                    }
                    st.push_ui_state();
                }
                AppEvent::TabMuted { id, muted } => {
                    let mut st = state.borrow_mut();
                    if let Some(t) = st.tabs.iter_mut().find(|t| t.id == id) {
                        t.muted = muted;
                    }
                    st.push_ui_state();
                }
                AppEvent::UiIpc(json) => {
                    let Ok(v) = serde_json::from_str::<serde_json::Value>(&json) else { return };
                    let cmd = v.get("cmd").and_then(|x| x.as_str()).unwrap_or("");
                    match cmd {
                        "ready" => state.borrow().push_ui_state(),
                        "dragWindow" => {
                            unsafe {
                                use windows::Win32::Foundation::{LPARAM, WPARAM};
                                use windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture;
                                use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, HTCAPTION, WM_NCLBUTTONDOWN};
                                let _ = ReleaseCapture();
                                let _ = SendMessageW(hwnd, WM_NCLBUTTONDOWN, Some(WPARAM(HTCAPTION as usize)), Some(LPARAM(0)));
                            }
                        }
                        "minWindow" => {
                            window.set_minimized(true);
                        }
                        "toggleMaximize" => {
                            window.set_maximized(!window.is_maximized());
                            state.borrow().push_ui_state();
                        }
                        "closeWindow" => {
                            unsafe {
                                let _ = UnregisterHotKey(Some(hwnd), HK_ON_AIR);
                                let _ = UnregisterHotKey(Some(hwnd), HK_PANIC);
                            }
                            if let Some(h) = obs_handle_loop.borrow_mut().take() {
                                h.stop();
                            }
                            let st = state.borrow();
                            st.save_session();
                            config_io::save(&st.cfg);
                            *control_flow = ControlFlow::Exit;
                        }
                        "newTab" => {
                            let url = v.get("url").and_then(|x| x.as_str()).unwrap_or("https://twitch.tv");
                            state.borrow_mut().create_tab(normalize_input_url(url), false);
                        }
                        "newGhostTab" => {
                            let url = v.get("url").and_then(|x| x.as_str()).unwrap_or("https://duckduckgo.com");
                            state.borrow_mut().create_tab(normalize_input_url(url), true);
                        }
                        "hoverTab" => {
                            let id = v.get("id").and_then(|x| x.as_u64()).unwrap_or(0);
                            let x_log = v.get("x").and_then(|x| x.as_f64()).unwrap_or(8.0);
                            let st = state.borrow();
                            let active_count = st.tabs.iter().filter(|t| !t.sleeping).count();
                            let Some(t) = st.tabs.iter().find(|t| t.id == id) else { return };
                            let ram_mb = if t.sleeping { 0 } else { query_tab_ram_mb(t.controller.as_ref(), active_count) };
                            let shielded = should_shield(&st.cfg, &t.url, t.panic).is_some();
                            let host = rules::normalize_host(&t.url);
                            let payload = serde_json::json!({
                                "title": t.title,
                                "url": t.url,
                                "host": host,
                                "shielded": shielded,
                                "sleeping": t.sleeping,
                                "ghost": t.ghost,
                                "playing": t.playing,
                                "muted": t.muted,
                                "active": Some(t.id) == st.active_id,
                                "ramMb": ram_mb,
                            });
                            let scale = st.scale();
                            let (cw, _) = st.client_size();
                            let pw = (PREVIEW_WIDTH_LOGICAL * scale).round() as i32;
                            let ph = (PREVIEW_HEIGHT_LOGICAL * scale).round() as i32;
                            let px = ((x_log * scale).round() as i32).clamp(4, (cw - pw - 4).max(4));
                            let mut pt = windows::Win32::Foundation::POINT { x: px, y: (40.0 * scale).round() as i32 };
                            unsafe { let _ = windows::Win32::Graphics::Gdi::ClientToScreen(hwnd, &mut pt); }
                            if let Some(pc) = &st.preview_ctrl {
                                if let Ok(wv) = unsafe { pc.CoreWebView2() } {
                                    let js = format!("window.__applyPreview && window.__applyPreview({});", payload);
                                    let _ = unsafe { wv.ExecuteScript(&HSTRING::from(js), None) };
                                }
                                let _ = unsafe { pc.SetBounds(RECT { left: 0, top: 0, right: pw, bottom: ph }) };
                            }
                            drop(st);
                            preview_win.set_outer_position(tao::dpi::PhysicalPosition::new(pt.x, pt.y));
                            preview_win.set_inner_size(tao::dpi::PhysicalSize::new(pw as u32, ph as u32));
                            preview_win.set_visible(true);
                        }
                        "leaveTab" => {
                            preview_win.set_visible(false);
                        }
                        "selectTab" => {
                            if let Some(id) = v.get("id").and_then(|x| x.as_u64()) {
                                let mut st = state.borrow_mut();
                                st.active_id = Some(id);
                                if let Some(t) = st.tabs.iter_mut().find(|t| t.id == id) {
                                    t.last_active = std::time::Instant::now();
                                }
                                let needs_wake = st.tabs.iter().any(|t| t.id == id && t.sleeping);
                                if needs_wake {
                                    st.wake_tab(id);
                                }
                                st.layout();
                                st.push_ui_state();
                            }
                        }
                        "closeTab" => {
                            if let Some(id) = v.get("id").and_then(|x| x.as_u64()) {
                                let mut st = state.borrow_mut();
                                if let Some(pos) = st.tabs.iter().position(|t| t.id == id) {
                                    let removed = st.tabs.remove(pos);
                                    if let Some(c) = removed.controller {
                                        let _ = unsafe { c.Close() };
                                    }
                                    if st.active_id == Some(id) {
                                        st.active_id = st.tabs.last().map(|t| t.id);
                                    }
                                }
                                st.layout();
                                st.push_ui_state();
                            }
                        }
                        "setTabGroup" => {
                            let id = v.get("id").and_then(|x| x.as_u64()).unwrap_or(0);
                            let name = v.get("name").and_then(|x| x.as_str()).unwrap_or("").trim().to_string();
                            let mut st = state.borrow_mut();
                            if !name.is_empty() && !st.tab_groups.iter().any(|g| g.name == name) {
                                let color = GROUP_COLORS[st.tab_groups.len() % GROUP_COLORS.len()].to_string();
                                st.tab_groups.push(TabGroup { name: name.clone(), color, collapsed: false });
                            }
                            if let Some(t) = st.tabs.iter_mut().find(|t| t.id == id) {
                                t.group = name;
                            }
                            let active_groups: Vec<String> = st.tabs.iter().map(|t| t.group.clone()).collect();
                            st.tab_groups.retain(|g| active_groups.contains(&g.name));
                            st.push_ui_state();
                        }
                        "toggleGroup" => {
                            let name = v.get("name").and_then(|x| x.as_str()).unwrap_or("");
                            let mut st = state.borrow_mut();
                            if let Some(g) = st.tab_groups.iter_mut().find(|g| g.name == name) {
                                g.collapsed = !g.collapsed;
                            }
                            st.push_ui_state();
                        }
                        "ungroup" => {
                            let name = v.get("name").and_then(|x| x.as_str()).unwrap_or("");
                            let mut st = state.borrow_mut();
                            for t in &mut st.tabs {
                                if t.group == name {
                                    t.group.clear();
                                }
                            }
                            st.tab_groups.retain(|g| g.name != name);
                            st.push_ui_state();
                        }
                        "toggleMute" => {
                            if let Some(id) = v.get("id").and_then(|x| x.as_u64()) {
                                let mut st = state.borrow_mut();
                                if let Some(t) = st.tabs.iter_mut().find(|t| t.id == id) {
                                    let next = !t.muted;
                                    t.muted = next;
                                    if let Some(c) = &t.controller {
                                        if let Ok(wv) = unsafe { c.CoreWebView2() } {
                                            if let Ok(wv15) = wv.cast::<ICoreWebView2_15>() {
                            let p = proxy.clone();
                            let mut f_tok = 0i64;
                            let _ = unsafe {
                                wv15.add_FaviconChanged(
                                    &FaviconChangedEventHandler::create(Box::new(move |sender, _| {
                                        if let Some(s) = sender {
                                            if let Ok(s15) = s.cast::<ICoreWebView2_15>() {
                                                let p2 = p.clone();
                                                let handler = GetFaviconCompletedHandler::create(Box::new(move |hr, stream| {
                                                    if hr.is_ok() {
                                                        if let Some(st) = stream {
                                                            let mut buf = Vec::new();
                                                            let mut chunk = [0u8; 4096];
                                                            loop {
                                                                let mut read = 0u32;
                                                                let hr_r = st.Read(
                                                                    chunk.as_mut_ptr() as *mut _,
                                                                    chunk.len() as u32,
                                                                    Some(&mut read),
                                                                );
                                                                if hr_r.is_err() || read == 0 {
                                                                    break;
                                                                }
                                                                buf.extend_from_slice(&chunk[..read as usize]);
                                                                if buf.len() > 262_144 {
                                                                    break;
                                                                }
                                                            }
                                                            if !buf.is_empty() {
                                                                let _ = p2.send_event(AppEvent::TabFavicon { id, png: buf });
                                                            }
                                                        }
                                                    }
                                                    Ok(())
                                                }));
                                                let _ = s15.GetFavicon(COREWEBVIEW2_FAVICON_IMAGE_FORMAT_PNG, &handler);
                                            }
                                        }
                                        Ok(())
                                    })),
                                    &mut f_tok,
                                )
                            };
                        }
                        if let Ok(wv8) = wv.cast::<ICoreWebView2_8>() {
                                                let _ = unsafe { wv8.SetIsMuted(next) };
                                            }
                                        }
                                    }
                                }
                                st.push_ui_state();
                            }
                        }
                        "navigate" => {
                            let eng = state.borrow().cfg.search_engine.clone();
                            let url = normalize_input_url_with(v.get("url").and_then(|x| x.as_str()).unwrap_or(""), &eng);
                            if let Some(wv) = state.borrow().active_webview() {
                                let _ = unsafe { wv.Navigate(&HSTRING::from(url)) };
                            }
                        }
                        "setSearchEngine" => {
                            let eng = v.get("engine").and_then(|x| x.as_str()).unwrap_or("duckduckgo").to_string();
                            let mut st = state.borrow_mut();
                            st.cfg.search_engine = eng;
                            config_io::save(&st.cfg);
                            st.push_ui_state();
                            st.push_settings_state();
                        }
                        "zoomReset" => {
                            let mut st = state.borrow_mut();
                            st.zoom = 1.0;
                            if let Some(aid) = st.active_id {
                                if let Some(c) = st.tabs.iter().find(|t| t.id == aid).and_then(|t| t.controller.as_ref()) {
                                    let _ = unsafe { c.SetZoomFactor(1.0) };
                                }
                            }
                            st.push_ui_state();
                            st.push_menu_state();
                        }
                        "saveStartup" => {
                            let mode = v.get("mode").and_then(|x| x.as_str()).unwrap_or("restore").to_string();
                            let url = v.get("url").and_then(|x| x.as_str()).unwrap_or("").trim().to_string();
                            let mut st = state.borrow_mut();
                            st.cfg.startup_mode = mode;
                            st.cfg.startup_url = url;
                            config_io::save(&st.cfg);
                            st.push_settings_state();
                        }
                        "openDownloads" => {
                            if let Some(profile) = std::env::var_os("USERPROFILE") {
                                let dl = PathBuf::from(profile).join("Downloads");
                                let _ = std::process::Command::new("explorer.exe").arg(dl).spawn();
                            }
                        }
                        "resetAllSettings" => {
                            let mut st = state.borrow_mut();
                            st.cfg = SafeConfig::default();
                            config_io::save(&st.cfg);
                            st.reload_adblock_from_cache();
                            st.sync_all_redactions();
                            st.layout();
                            st.push_ui_state();
                            st.push_settings_state();
                        }
                        "setTabSleep" => {
                            let mins = v.get("minutes").and_then(|x| x.as_u64()).unwrap_or(30);
                            let mut st = state.borrow_mut();
                            st.cfg.tab_sleep_minutes = mins;
                            config_io::save(&st.cfg);
                            st.push_settings_state();
                        }
                        "cast" => {
                            let _ = std::process::Command::new("explorer.exe")
                                .arg("ms-settings-connectabledevices:devicediscovery")
                                .spawn();
                        }
                        "back" => {
                            if let Some(wv) = state.borrow().active_webview() {
                                let _ = unsafe { wv.GoBack() };
                            }
                        }
                        "forward" => {
                            if let Some(wv) = state.borrow().active_webview() {
                                let _ = unsafe { wv.GoForward() };
                            }
                        }
                        "reload" => {
                            if let Some(wv) = state.borrow().active_webview() {
                                let _ = unsafe { wv.Reload() };
                            }
                        }
                        "toggleOnAir" => {
                            let mut st = state.borrow_mut();
                            st.cfg.on_air = !st.cfg.on_air;
                            st.on_air_by_obs = false;
                            config_io::save(&st.cfg);
                            st.sync_all_redactions();
                            st.layout();
                            st.push_ui_state();
                        }
                        "togglePanic" => {
                            let mut st = state.borrow_mut();
                            let aid = st.active_id;
                            if let Some(t) = st.tabs.iter_mut().find(|t| Some(t.id) == aid) {
                                t.panic = !t.panic;
                            }
                            st.sync_all_redactions();
                            st.layout();
                            st.push_ui_state();
                        }
                        "openMenu" => {
                            let is_open = state.borrow().menu_open;
                            if is_open {
                                menu_win.set_visible(false);
                                state.borrow_mut().menu_open = false;
                            } else {
                                let st = state.borrow();
                                let (w, _) = st.client_size();
                                let scale = st.scale();
                                let mw = (MENU_WIDTH_LOGICAL * scale).round() as i32;
                                let mh = (MENU_HEIGHT_LOGICAL * scale).round() as i32;
                                let tb_y = 38.0 + (st.cfg.toolbars.len().max(1) as f64) * 44.0;
                                let mut pt = windows::Win32::Foundation::POINT {
                                    x: (w - mw - (8.0 * scale).round() as i32).max(0),
                                    y: (tb_y * scale).round() as i32,
                                };
                                unsafe {
                                    let _ = windows::Win32::Graphics::Gdi::ClientToScreen(hwnd, &mut pt);
                                }
                                st.push_menu_state();
                                drop(st);
                                menu_win.set_outer_position(tao::dpi::PhysicalPosition::new(pt.x, pt.y));
                                menu_win.set_inner_size(tao::dpi::PhysicalSize::new(mw as u32, mh as u32));
                                if let Some(mc) = &state.borrow().menu_ctrl {
                                    let _ = unsafe { mc.SetBounds(RECT { left: 0, top: 0, right: mw, bottom: mh }) };
                                }
                                menu_win.set_visible(true);
                                menu_win.set_focus();
                                state.borrow_mut().menu_open = true;
                            }
                        }
                        "openCustomize" => {
                            let mut st = state.borrow_mut();
                            st.customize_open = !st.customize_open;
                            st.layout();
                            st.push_ui_state();
                        }
                        "closeCustomize" => {
                            let mut st = state.borrow_mut();
                            st.customize_open = false;
                            st.layout();
                            st.push_ui_state();
                        }
                        "saveToolbars" => {
                            if let Some(arr) = v.get("toolbars") {
                                if let Ok(mut tbs) = serde_json::from_value::<Vec<rules::ToolbarConfig>>(arr.clone()) {
                                    if tbs.is_empty() {
                                        tbs = rules::default_toolbars();
                                    }
                                    let mut st = state.borrow_mut();
                                    st.cfg.toolbars = tbs;
                                    config_io::save(&st.cfg);
                                    st.layout();
                                    st.push_ui_state();
                                }
                            }
                        }
                        "resetToolbars" => {
                            let mut st = state.borrow_mut();
                            st.cfg.toolbars = rules::default_toolbars();
                            st.cfg.show_bookmarks_bar = true;
                            config_io::save(&st.cfg);
                            st.layout();
                            st.push_ui_state();
                        }
                        "toggleAdblock" => {
                            let mut st = state.borrow_mut();
                            st.cfg.adblock_enabled = !st.cfg.adblock_enabled;
                            config_io::save(&st.cfg);
                            st.push_ui_state();
                            st.push_settings_state();
                        }
                        "openExtensions" => {
                            let mut st = state.borrow_mut();
                            st.bookmarks_open = false;
                            st.settings_open = true;
                            st.layout();
                            st.push_settings_state();
                            st.scroll_settings_to("extSec");
                        }
                        "openSettings" => {
                            let mut st = state.borrow_mut();
                            st.bookmarks_open = false;
                            st.settings_open = !st.settings_open;
                            st.layout();
                            st.push_ui_state();
                            st.push_settings_state();
                        }
                        "openBookmarks" => {
                            let folder = v.get("folder").and_then(|x| x.as_str()).unwrap_or("").to_string();
                            let mut st = state.borrow_mut();
                            st.settings_open = false;
                            if !folder.is_empty() {
                                st.bookmarks_open = true;
                                st.bookmarks_folder = folder;
                            } else {
                                st.bookmarks_open = !st.bookmarks_open;
                            }
                            st.layout();
                            st.push_ui_state();
                            st.push_bookmarks_state();
                        }
                        "toggleBookmark" => {
                            let st = state.borrow();
                            let active = st.tabs.iter().find(|t| Some(t.id) == st.active_id);
                            let info = active.map(|t| (t.title.clone(), t.url.clone()));
                            drop(st);
                            if let Some((title, url)) = info {
                                if url.starts_with("http://") || url.starts_with("https://") {
                                    let mut list = importer::load_bookmarks();
                                    if let Some(existing) = list.iter().find(|b| b.url == url).map(|b| b.id) {
                                        importer::delete_bookmark(&mut list, existing);
                                    } else {
                                        importer::add_bookmark(&mut list, title, url, String::new());
                                    }
                                    importer::save_bookmarks(&list);
                                    let mut st = state.borrow_mut();
                                    st.push_ui_state();
                                    st.push_bookmarks_state();
                                }
                            }
                        }
                        _ => {}
                    }
                }
            },
            _ => {}
        }
    });
}
