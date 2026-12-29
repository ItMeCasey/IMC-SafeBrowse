//! Minimal synchronous OBS WebSocket v5 client on a background thread (no tokio, loopback-only default).
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use sha2::{Digest, Sha256};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;
use tungstenite::{connect, Message};

const EVENT_OUTPUTS: u64 = 1 << 6;

#[derive(Debug, Clone)]
pub enum ObsEvent {
    Status { connected: bool, streaming: bool, recording: bool, error: String },
    State { streaming: bool, recording: bool, initial: bool },
}

pub fn sha256_b64(input: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(input.as_bytes());
    B64.encode(hasher.finalize())
}

pub fn compute_auth(password: &str, salt: &str, challenge: &str) -> String {
    let secret = sha256_b64(&format!("{password}{salt}"));
    sha256_b64(&format!("{secret}{challenge}"))
}

pub struct ObsHandle {
    stop: Arc<AtomicBool>,
}

impl ObsHandle {
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Drop for ObsHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Spawns a reconnecting OBS WebSocket v5 loop connecting strictly to loopback (`127.0.0.1`).
pub fn spawn<F>(port: u16, password: String, on_event: F) -> ObsHandle
where
    F: Fn(ObsEvent) + Send + Sync + 'static,
{
    let stop = Arc::new(AtomicBool::new(false));
    let stop_bg = stop.clone();
    thread::spawn(move || {
        let url = format!("ws://127.0.0.1:{port}");
        let mut backoff = Duration::from_secs(1);
        while !stop_bg.load(Ordering::Relaxed) {
            let Ok((mut sock, _)) = connect(&url) else {
                on_event(ObsEvent::Status {
                    connected: false,
                    streaming: false,
                    recording: false,
                    error: format!("Waiting for OBS on 127.0.0.1:{port}"),
                });
                sleep_interruptible(&stop_bg, backoff);
                backoff = (backoff * 2).min(Duration::from_secs(30));
                continue;
            };
            backoff = Duration::from_secs(1);
            let mut streaming = false;
            let mut recording = false;

            while !stop_bg.load(Ordering::Relaxed) {
                let msg = match sock.read() {
                    Ok(Message::Text(txt)) => txt,
                    Ok(Message::Ping(p)) => {
                        let _ = sock.send(Message::Pong(p));
                        continue;
                    }
                    Ok(Message::Close(_)) => break,
                    Ok(_) => continue,
                    Err(_) => break,
                };
                let Ok(v) = serde_json::from_str::<serde_json::Value>(&msg) else {
                    continue;
                };
                match v.get("op").and_then(|x| x.as_u64()).unwrap_or(99) {
                    0 => {
                        let mut d = serde_json::json!({
                            "rpcVersion": 1,
                            "eventSubscriptions": EVENT_OUTPUTS
                        });
                        if let Some(auth) = v.pointer("/d/authentication") {
                            let salt = auth.get("salt").and_then(|x| x.as_str()).unwrap_or("");
                            let ch = auth.get("challenge").and_then(|x| x.as_str()).unwrap_or("");
                            d["authentication"] = serde_json::Value::String(compute_auth(&password, salt, ch));
                        }
                        let _ = sock.send(Message::Text(serde_json::json!({ "op": 1, "d": d }).to_string().into()));
                    }
                    2 => {
                        on_event(ObsEvent::Status { connected: true, streaming, recording, error: String::new() });
                        let _ = sock.send(Message::Text(
                            serde_json::json!({ "op": 6, "d": { "requestType": "GetStreamStatus", "requestId": "init-s" } })
                                .to_string()
                                .into(),
                        ));
                        let _ = sock.send(Message::Text(
                            serde_json::json!({ "op": 6, "d": { "requestType": "GetRecordStatus", "requestId": "init-r" } })
                                .to_string()
                                .into(),
                        ));
                    }
                    7 => {
                        let ok = v.pointer("/d/requestStatus/result").and_then(|x| x.as_bool()).unwrap_or(false);
                        if !ok {
                            continue;
                        }
                        let rt = v.pointer("/d/requestType").and_then(|x| x.as_str()).unwrap_or("");
                        let active = v.pointer("/d/responseData/outputActive").and_then(|x| x.as_bool()).unwrap_or(false);
                        if rt == "GetStreamStatus" {
                            streaming = active;
                        } else if rt == "GetRecordStatus" {
                            recording = active;
                        } else {
                            continue;
                        }
                        on_event(ObsEvent::Status { connected: true, streaming, recording, error: String::new() });
                        on_event(ObsEvent::State { streaming, recording, initial: true });
                    }
                    5 => {
                        let et = v.pointer("/d/eventType").and_then(|x| x.as_str()).unwrap_or("");
                        let active = v.pointer("/d/eventData/outputActive").and_then(|x| x.as_bool()).unwrap_or(false);
                        if et == "StreamStateChanged" {
                            streaming = active;
                        } else if et == "RecordStateChanged" {
                            recording = active;
                        } else {
                            continue;
                        }
                        on_event(ObsEvent::Status { connected: true, streaming, recording, error: String::new() });
                        on_event(ObsEvent::State { streaming, recording, initial: false });
                    }
                    _ => {}
                }
            }
            on_event(ObsEvent::Status {
                connected: false,
                streaming: false,
                recording: false,
                error: "OBS disconnected".into(),
            });
            sleep_interruptible(&stop_bg, backoff);
            backoff = (backoff * 2).min(Duration::from_secs(30));
        }
    });
    ObsHandle { stop }
}

fn sleep_interruptible(stop: &AtomicBool, dur: Duration) {
    let step = Duration::from_millis(200);
    let mut elapsed = Duration::ZERO;
    while elapsed < dur && !stop.load(Ordering::Relaxed) {
        thread::sleep(step);
        elapsed += step;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn obs_v5_auth_deterministic() {
        let a = compute_auth("secret", "salt123", "challenge456");
        let b = compute_auth("secret", "salt123", "challenge456");
        assert_eq!(a, b);
        assert_eq!(a.len(), 44);
    }
}
