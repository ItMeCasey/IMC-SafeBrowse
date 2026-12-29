#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod config_io;
mod dpapi;
mod importer;
mod obs;
mod rules;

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
    ICoreWebView2, ICoreWebView2Controller, ICoreWebView2Environment,
    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL, ICoreWebView2_8,
};
use webview2_com::{
    CreateCoreWebView2ControllerCompletedHandler,
    CreateCoreWebView2EnvironmentCompletedHandler, DocumentTitleChangedEventHandler,
    IsDocumentPlayingAudioChangedEventHandler, IsMutedChangedEventHandler,
    NavigationStartingEventHandler, SourceChangedEventHandler, WebMessageReceivedEventHandler,
    WebResourceRequestedEventHandler,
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
const REDACT_JS: &str = include_str!("redact.js");
const HK_ON_AIR: i32 = 1;
const HK_PANIC: i32 = 2;
const UI_ORIGIN: &str = "https://imc-ui.local";
const CHROME_URL: &str = "https://imc-ui.local/chrome.html";
const SHIELD_URL: &str = "https://imc-ui.local/shield.html";
const SETTINGS_URL: &str = "https://imc-ui.local/settings.html";
const CHROME_HEIGHT_LOGICAL: f64 = 112.0;

#[derive(Debug)]
enum AppEvent {
    EnvReady(ICoreWebView2Environment),
    UiReady(ICoreWebView2Controller),
    ShieldReady(ICoreWebView2Controller),
    SettingsReady(ICoreWebView2Controller),
    TabReady { id: u64, controller: ICoreWebView2Controller },
    UiIpc(String),
    SettingsIpc(String),
    TabTitle { id: u64, title: String },
    TabUrl { id: u64, url: String },
    TabAudio { id: u64, playing: bool },
    TabMuted { id: u64, muted: bool },
}

struct Tab {
    id: u64,
    url: String,
    title: String,
    muted: bool,
    playing: bool,
    panic: bool,
    controller: Option<ICoreWebView2Controller>,
}

struct AppState {
    hwnd: HWND,
    cfg: SafeConfig,
    on_air_by_obs: bool,
    obs_status: (bool, bool, bool, String),
    env: Option<ICoreWebView2Environment>,
    ui: Option<ICoreWebView2Controller>,
    shield: Option<ICoreWebView2Controller>,
    settings_ctrl: Option<ICoreWebView2Controller>,
    settings_open: bool,
    import_msg: String,
    tabs: Vec<Tab>,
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

    fn layout(&self) {
        let (w, h) = self.client_size();
        let ch = (CHROME_HEIGHT_LOGICAL * self.scale()).round() as i32;
        if let Some(ui) = &self.ui {
            let _ = unsafe { ui.SetBounds(RECT { left: 0, top: 0, right: w, bottom: ch }) };
            let _ = unsafe { ui.SetIsVisible(true) };
        }
        let content_rect = RECT { left: 0, top: ch, right: w, bottom: h.max(ch) };
        let mut active_covered = false;
        for t in &self.tabs {
            let is_active = Some(t.id) == self.active_id;
            let shielded = should_shield(&self.cfg, &t.url, t.panic).is_some();
            let covered = shielded && site_level(&self.cfg, &t.url, t.panic) == ShieldLevel::Cover;
            if is_active && covered {
                active_covered = true;
            }
            if let Some(c) = &t.controller {
                let _ = unsafe { c.SetBounds(content_rect) };
                let _ = unsafe { c.SetIsVisible(is_active && !covered) };
            }
        }
        if let Some(sh) = &self.shield {
            let _ = unsafe { sh.SetBounds(content_rect) };
            let _ = unsafe { sh.SetIsVisible(active_covered && !self.settings_open) };
        }
        if let Some(sc) = &self.settings_ctrl {
            let _ = unsafe { sc.SetBounds(content_rect) };
            let _ = unsafe { sc.SetIsVisible(self.settings_open) };
        }
        if self.settings_open {
            for t in &self.tabs {
                if let Some(c) = &t.controller {
                    let _ = unsafe { c.SetIsVisible(false) };
                }
            }
        }
        let active_protected = self.tabs.iter().any(|t| {
            Some(t.id) == self.active_id && should_shield(&self.cfg, &t.url, t.panic).is_some()
        });
        let win_title = if self.cfg.on_air || active_protected {
            "IMC SafeBrowse — Protected"
        } else {
            self.tabs
                .iter()
                .find(|t| Some(t.id) == self.active_id)
                .map(|t| if t.title.is_empty() { "IMC SafeBrowse" } else { t.title.as_str() })
                .unwrap_or("IMC SafeBrowse")
        };
        let _ = unsafe { SetWindowTextW(self.hwnd, &HSTRING::from(win_title)) };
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
                    "shielded": shielded,
                })
            })
            .collect();
        let bookmarks_json: Vec<serde_json::Value> = importer::load_bookmarks()
            .into_iter()
            .take(40)
            .map(|b| serde_json::json!({ "title": b.title, "url": b.url }))
            .collect();
        let (connected, streaming, recording, ref error) = self.obs_status;
        let payload = serde_json::json!({
            "tabs": tabs_json,
            "bookmarks": bookmarks_json,
            "activeId": self.active_id,
            "onAir": self.cfg.on_air,
            "cloakUrl": self.cfg.cloak_url,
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

    fn push_settings_state(&self) {
        let Some(sc) = &self.settings_ctrl else { return };
        let Ok(wv) = (unsafe { sc.CoreWebView2() }) else { return };
        let browsers: Vec<String> = importer::detected_browsers()
            .into_iter()
            .map(|b| b.name)
            .collect();
        let (connected, streaming, recording, ref error) = self.obs_status;
        let payload = serde_json::json!({
            "obsEnabled": self.cfg.obs_enabled,
            "obsOnStream": self.cfg.obs_on_stream,
            "obsOnRecord": self.cfg.obs_on_record,
            "obsPort": self.cfg.obs_port,
            "obs": {
                "connected": connected,
                "streaming": streaming,
                "recording": recording,
                "error": error,
            },
            "browsers": browsers,
            "redactTerms": self.cfg.redact_terms,
            "importMsg": self.import_msg,
        });
        let js = format!("window.__applySettings && window.__applySettings({});", payload);
        let _ = unsafe { wv.ExecuteScript(&HSTRING::from(js), None) };
    }

    fn create_tab(&mut self, url: String) {
        let Some(env) = self.env.clone() else { return };
        let id = self.next_id;
        self.next_id += 1;
        self.tabs.push(Tab {
            id,
            url,
            title: "Loading...".into(),
            muted: false,
            playing: false,
            panic: false,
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
    }

    fn sync_all_redactions(&self) {
        for t in &self.tabs {
            self.sync_tab_redaction(t);
        }
    }
}

fn memory_response(
    env: &ICoreWebView2Environment,
    html: &'static str,
    headers: &str,
) -> Option<webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2WebResourceResponse> {
    let stream = unsafe { SHCreateMemStream(Some(html.as_bytes())) }?;
    unsafe {
        env.CreateWebResourceResponse(&stream, 200, w!("OK"), &HSTRING::from(headers)).ok()
    }
}

fn normalize_input_url(raw: &str) -> String {
    let s = raw.trim();
    if s.is_empty() {
        return "https://twitch.tv".into();
    }
    if s.starts_with("http://") || s.starts_with("https://") {
        s.into()
    } else if s.contains('.') && !s.contains(' ') {
        format!("https://{s}")
    } else {
        format!("https://duckduckgo.com/?q={}", s.replace(' ', "+"))
    }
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
        .with_inner_size(LogicalSize::new(1280.0, 820.0))
        .build(&event_loop)
        .expect("window");
    let hwnd = HWND(window.hwnd() as *mut _);

    let loaded_cfg = config_io::load();
    let state = Rc::new(RefCell::new(AppState {
        hwnd,
        cfg: loaded_cfg.clone(),
        on_air_by_obs: false,
        obs_status: (false, false, false, if loaded_cfg.obs_enabled { "Waiting for OBS...".into() } else { "OBS off".into() }),
        env: None,
        ui: None,
        shield: None,
        settings_ctrl: None,
        settings_open: false,
        import_msg: String::new(),
        tabs: Vec::new(),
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

    // Create WebView2 environment asynchronously (no blocking message pump inside tao!)
    let data_dir = profile_dir();
    let _ = std::fs::create_dir_all(&data_dir);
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
            None,
            &env_handler,
        )
    };

    let obs_handle_loop = obs_handle.clone();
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
            }
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => {
                unsafe {
                    let _ = UnregisterHotKey(Some(hwnd), HK_ON_AIR);
                    let _ = UnregisterHotKey(Some(hwnd), HK_PANIC);
                }
                if let Some(h) = obs_handle_loop.borrow_mut().take() {
                    h.stop();
                }
                config_io::save(&state.borrow().cfg);
                *control_flow = ControlFlow::Exit;
            }
            Event::WindowEvent { event: WindowEvent::Resized(_), .. } => {
                state.borrow().layout();
            }
            Event::UserEvent(ev) => match ev {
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
                                                let hdr = "Content-Type: text/html; charset=utf-8\r\nContent-Security-Policy: default-src 'self'; script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; object-src 'none'; frame-src 'none'";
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
                    st.create_tab("https://twitch.tv".into());
                    st.layout();
                }
                AppEvent::ShieldReady(ctrl) => {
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
                                        if let Some(resp) = memory_response(&env, SHIELD_HTML, "Content-Type: text/html; charset=utf-8") {
                                            let _ = args.SetResponse(&resp);
                                        }
                                    }
                                    Ok(())
                                })),
                                &mut tok,
                            )
                        };
                        let _ = unsafe { wv.Navigate(&HSTRING::from(SHIELD_URL)) };
                    }
                    let _ = unsafe { ctrl.SetIsVisible(false) };
                    let mut st = state.borrow_mut();
                    st.shield = Some(ctrl);
                    st.layout();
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
                        "importBrowserAll" | "importBrowserBookmarks" => {
                            let want = v.get("browser").and_then(|x| x.as_str()).unwrap_or("");
                            let found = importer::detected_browsers().into_iter().find(|b| b.name == want);
                            let mut st = state.borrow_mut();
                            st.import_msg = if let Some(b) = found {
                                let mut bm_added = 0usize;
                                let mut hist_added = 0usize;
                                let mut terms_added = 0usize;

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
                                    if let Ok(terms) = importer::import_chromium_autofill_terms(&wd_path) {
                                        for t in terms {
                                            if !st.cfg.redact_terms.iter().any(|x| x.eq_ignore_ascii_case(&t)) {
                                                st.cfg.redact_terms.push(t);
                                                terms_added += 1;
                                            }
                                        }
                                        if terms_added > 0 {
                                            config_io::save(&st.cfg);
                                            st.sync_all_redactions();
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
                                format!(
                                    "Imported from {want}: +{bm_added} bookmarks, +{hist_added} history, +{terms_added} autofill blur terms."
                                )
                            } else {
                                format!("{want} profile not found.")
                            };
                            st.push_ui_state();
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
                                    let (profiles, terms) = importer::parse_autofill_csv(text);
                                    let mut added = 0;
                                    for t in terms {
                                        if !st.cfg.redact_terms.iter().any(|x| x.eq_ignore_ascii_case(&t)) {
                                            st.cfg.redact_terms.push(t);
                                            added += 1;
                                        }
                                    }
                                    config_io::save(&st.cfg);
                                    st.sync_all_redactions();
                                    format!("Imported {} profiles (+{added} terms added to Stream Safe blur).", profiles.len())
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
                        // Inject all-frame pure-DOM redaction script before first paint
                        let _ = unsafe {
                            wv.AddScriptToExecuteOnDocumentCreated(&HSTRING::from(REDACT_JS), None)
                        };
                        if let Some(url) = state.borrow().tabs.iter().find(|t| t.id == id).map(|t| t.url.clone()) {
                            let _ = unsafe { wv.Navigate(&HSTRING::from(url)) };
                        }
                    }
                    let mut st = state.borrow_mut();
                    if let Some(t) = st.tabs.iter_mut().find(|t| t.id == id) {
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
                    if let Some(t) = st.tabs.iter_mut().find(|t| t.id == id) {
                        t.url = url;
                    }
                    st.sync_all_redactions();
                    st.layout();
                    st.push_ui_state();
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
                        "newTab" => {
                            let url = v.get("url").and_then(|x| x.as_str()).unwrap_or("https://twitch.tv");
                            state.borrow_mut().create_tab(normalize_input_url(url));
                        }
                        "selectTab" => {
                            if let Some(id) = v.get("id").and_then(|x| x.as_u64()) {
                                let mut st = state.borrow_mut();
                                st.active_id = Some(id);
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
                        "toggleMute" => {
                            if let Some(id) = v.get("id").and_then(|x| x.as_u64()) {
                                let mut st = state.borrow_mut();
                                if let Some(t) = st.tabs.iter_mut().find(|t| t.id == id) {
                                    let next = !t.muted;
                                    t.muted = next;
                                    if let Some(c) = &t.controller {
                                        if let Ok(wv) = unsafe { c.CoreWebView2() } {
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
                            let url = normalize_input_url(v.get("url").and_then(|x| x.as_str()).unwrap_or(""));
                            if let Some(wv) = state.borrow().active_webview() {
                                let _ = unsafe { wv.Navigate(&HSTRING::from(url)) };
                            }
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
                        "openSettings" => {
                            let mut st = state.borrow_mut();
                            st.settings_open = !st.settings_open;
                            st.layout();
                            st.push_ui_state();
                            st.push_settings_state();
                        }
                        _ => {}
                    }
                }
            },
            _ => {}
        }
    });
}
