//! Native loopback-only WebSocket bridge client for Antigravity (`ws://127.0.0.1:<port>`).
//! Lets AGY drive IMC SafeBrowse natively (tabs, navigation, mute, On Air) without requiring
//! unsupported Chrome extension APIs (`chrome.tabs` / `chrome.debugger` / `chrome.tabGroups`).
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::Arc;
use std::thread;
use std::time::Duration;
use tungstenite::Message;

#[derive(Debug)]
pub enum BridgeEvent {
    Status { #[allow(dead_code)] connected: bool, detail: String },
    Command {
        raw: Value,
        reply: Sender<Value>,
    },
}

pub struct BridgeHandle {
    stop: Arc<AtomicBool>,
}

impl BridgeHandle {
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

pub fn spawn<F>(port: u16, on_event: F) -> BridgeHandle
where
    F: Fn(BridgeEvent) + Send + 'static,
{
    let stop = Arc::new(AtomicBool::new(false));
    let stop_bg = stop.clone();
    thread::spawn(move || {
        let url = format!("ws://127.0.0.1:{port}");
        let mut backoff = Duration::from_secs(1);
        while !stop_bg.load(Ordering::Relaxed) {
            match tungstenite::connect(&url) {
                Ok((mut ws, _)) => {
                    backoff = Duration::from_secs(1);
                    let _ = ws.send(Message::Text(
                        json!({
                            "type": "hello",
                            "client": "imc-safebrowse",
                            "version": env!("CARGO_PKG_VERSION"),
                        })
                        .to_string()
                        .into(),
                    ));
                    on_event(BridgeEvent::Status {
                        connected: true,
                        detail: format!("Connected to 127.0.0.1:{port}"),
                    });
                    if let tungstenite::stream::MaybeTlsStream::Plain(stream) = ws.get_ref() {
                        let _ = stream.set_read_timeout(Some(Duration::from_millis(250)));
                    }
                    while !stop_bg.load(Ordering::Relaxed) {
                        match ws.read() {
                            Ok(Message::Text(txt)) => {
                                if let Ok(raw) = serde_json::from_str::<Value>(txt.as_str()) {
                                    let (rtx, rrx) = mpsc::channel();
                                    on_event(BridgeEvent::Command { raw, reply: rtx });
                                    if let Ok(resp) = rrx.recv_timeout(Duration::from_secs(3)) {
                                        let _ = ws.send(Message::Text(resp.to_string().into()));
                                    }
                                }
                            }
                            Ok(Message::Ping(p)) => {
                                let _ = ws.send(Message::Pong(p));
                            }
                            Ok(Message::Close(_)) => break,
                            Err(tungstenite::Error::Io(ref e))
                                if e.kind() == std::io::ErrorKind::WouldBlock
                                    || e.kind() == std::io::ErrorKind::TimedOut =>
                            {
                                continue;
                            }
                            Err(_) => break,
                            _ => {}
                        }
                    }
                    on_event(BridgeEvent::Status {
                        connected: false,
                        detail: "Disconnected — retrying...".into(),
                    });
                }
                Err(_) => {
                    on_event(BridgeEvent::Status {
                        connected: false,
                        detail: format!("Waiting for bridge on 127.0.0.1:{port}..."),
                    });
                }
            }
            for _ in 0..((backoff.as_millis() / 100).max(1)) {
                if stop_bg.load(Ordering::Relaxed) {
                    return;
                }
                thread::sleep(Duration::from_millis(100));
            }
            backoff = (backoff * 2).min(Duration::from_secs(15));
        }
    });
    BridgeHandle { stop }
}
