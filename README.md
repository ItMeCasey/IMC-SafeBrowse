# IMC SafeBrowse

A lightweight, stream-safe Windows browser built in **Rust + Microsoft Edge WebView2** — with **full H.264, AAC, VP9, AV1, and Widevine support** (standard Windows 10/11, auto-updated by Windows, licence-safe for public release).

## Features (Phase 1 Scaffold)

- **Native Address-Bar Blur & Cloak:** Blurs the URL over a solid dark backing during **On Air** (and blanks the underlying DOM/UIA value when fully cloaked). Hover never reveals; explicit eye icon reveals for 5 seconds.
- **Clickable Mute on Every Tab:** Native `ICoreWebView2::SetIsMuted` wired to `IsDocumentPlayingAudioChanged` and `IsMutedChanged`.
- **Win32 Title Cloaking & No Status-Bar Leaks:** Cloaks window title to `IMC SafeBrowse — Protected` for OBS Window Capture / Alt+Tab and disables WebView2's hover URL status bar.
- **Per-Site Stream Safe Levels:** `Full Cover` (default — hides the page WebView2 controller completely behind an opaque shield), `Blur Page`, and `Redact Only`.
- **OBS WebSocket v5 Auto-On-Air:** Connects straight to `ws://127.0.0.1:4455` (sync `tungstenite`, no `tokio`, loopback-only default, exponential backoff).
- **Global Hotkeys:** `Alt+Shift+S` (Toggle On Air), `Alt+Shift+X` (Panic Shield current tab).
- **In-Memory Chrome UI:** `chrome.html` and `shield.html` are compiled into the binary and served via `AddWebResourceRequestedFilter` on `https://imc-ui.local/*` with strict CSP and disabled DevTools.

## Build & Test

```bash
cargo test
cargo build --release
```

Requires the **Microsoft Edge WebView2 Evergreen Runtime** (preinstalled on Windows 11 and most Windows 10 systems).
