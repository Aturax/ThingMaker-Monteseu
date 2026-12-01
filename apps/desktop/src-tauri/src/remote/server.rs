//! The bridge's HTTP side: a reachability check, pairing, and one WebSocket
//! per connected phone.
//!
//! The socket speaks the renderer's own protocol: `call` a command and get
//! its `result`; a `Channel` argument becomes a stream of `channel` frames;
//! the host's `thingmaker://job`, `thingmaker://bigthing` and `thingmaker://crew`
//! events arrive as `event` frames (the latest crew digest right after
//! `welcome`, so a phone's widgets are current as soon as it connects). The first frame must be `hello` with the phone's token.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};
use tauri::{AppHandle, Manager};
use thingmaker_supervisor::SessionHandle;
use tokio::sync::mpsc;

use super::{RemoteState, dispatch, now_ms};
use crate::state::AppState;

pub(super) fn router(app: AppHandle) -> Router {
    Router::new()
        .route("/v1/hello", get(hello))
        .route("/v1/pair", post(pair))
        .route("/v1/ws", get(socket))
        .route("/v1/apk/{id}", get(super::apk::download))
        .route("/app", get(page_root))
        .route("/app/", get(page_root))
        .route("/app/{*path}", get(page))
        .with_state(app)
}

/// Where the phone's screens are: bundled with the app, or the checkout's
/// own build when running from source.
fn ui_dir(app: &AppHandle) -> std::path::PathBuf {
    let checkout = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../dist-remote");
    // A development build serves what was just built, not the copy Tauri
    // took when the binary was compiled.
    if cfg!(debug_assertions) && checkout.join("index.html").is_file() {
        return checkout;
    }
    let bundled = app.state::<AppState>().resource_dir.as_ref().map(|dir| dir.join("remote-ui"));
    match bundled {
        Some(dir) if dir.join("index.html").is_file() => dir,
        _ => checkout,
    }
}

fn content_type(path: &std::path::Path) -> &'static str {
    match path.extension().and_then(|ext| ext.to_str()).unwrap_or_default() {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "json" => "application/json",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        _ => "application/octet-stream",
    }
}

async fn page_root(State(app): State<AppHandle>) -> Response {
    serve_file(&app, "index.html")
}

async fn page(State(app): State<AppHandle>, axum::extract::Path(path): axum::extract::Path<String>) -> Response {
    serve_file(&app, &path)
}

/// One file of the phone's screens; anything else is the page itself, so a
/// reload on a deep link still lands.
fn serve_file(app: &AppHandle, path: &str) -> Response {
    let dir = ui_dir(app);
    let clean: std::path::PathBuf = std::path::Path::new(path).components().filter(|part| matches!(part, std::path::Component::Normal(_))).collect();
    let file = dir.join(&clean);
    let file = if file.is_file() { file } else { dir.join("index.html") };
    match std::fs::read(&file) {
        Ok(bytes) => {
            // Hashed assets never change; the page is checked every time.
            let cache = if file.ends_with("index.html") { "no-cache" } else { "public, max-age=31536000, immutable" };
            ([(axum::http::header::CONTENT_TYPE, content_type(&file)), (axum::http::header::CACHE_CONTROL, cache)], bytes).into_response()
        }
        Err(_) => (StatusCode::SERVICE_UNAVAILABLE, "The phone screens are not built on this Mac. Run `pnpm app` (or `pnpm --filter @thingmaker/desktop build:remote`).").into_response(),
    }
}

async fn hello(State(app): State<AppHandle>) -> Json<Value> {
    let remote = app.state::<RemoteState>();
    Json(json!({ "app": "ThingMaker", "version": env!("CARGO_PKG_VERSION"), "name": remote.host_name.clone() }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PairRequest {
    code: String,
    device_name: String,
}

async fn pair(State(app): State<AppHandle>, Json(request): Json<PairRequest>) -> Response {
    let remote = app.state::<RemoteState>();
    match remote.redeem(&request.code, &request.device_name) {
        Ok((device, token)) => {
            remote.changed(&app);
            Json(json!({ "deviceId": device.id, "token": token, "name": remote.host_name.clone() })).into_response()
        }
        Err(message) => (StatusCode::FORBIDDEN, Json(json!({ "error": message }))).into_response(),
    }
}

async fn socket(State(app): State<AppHandle>, upgrade: WebSocketUpgrade) -> Response {
    upgrade.max_message_size(8 * 1024 * 1024).on_upgrade(move |socket| serve(app, socket))
}

/// The connection's own state: who it is and what it streams.
struct Connection {
    app: AppHandle,
    device: String,
    out: Outbox,
    channels: HashMap<u64, tokio::task::JoinHandle<()>>,
    /// Calls running for this phone.
    in_flight: Arc<AtomicUsize>,
}

impl Connection {
    fn send(&self, frame: Value) {
        self.out.send(frame.to_string());
    }

    fn handle(&mut self, frame: Value) {
        match frame.get("t").and_then(Value::as_str) {
            Some("call") => {
                let id = frame.get("id").cloned().unwrap_or(Value::Null);
                let command = frame.get("cmd").and_then(Value::as_str).unwrap_or_default().to_string();
                let args = frame.get("args").cloned().unwrap_or(Value::Null);
                // From the phone itself: an app built on the Mac, to this phone.
                if command == "remote_send_apk" {
                    let app = self.app.clone();
                    let out = self.out.clone();
                    let device = self.device.clone();
                    let path = args.get("path").and_then(Value::as_str).unwrap_or_default().to_string();
                    tokio::spawn(async move {
                        let remote = app.state::<RemoteState>();
                        let frame = match remote.send_apk(&app, &path, Some(device)).await {
                            Ok(offer) => json!({ "t": "result", "id": id, "ok": true, "value": offer }),
                            Err(error) => json!({ "t": "result", "id": id, "ok": false, "error": error }),
                        };
                        out.send(frame.to_string());
                    });
                    return;
                }
                // The original of a picture this phone got as a thumbnail.
                if command == "remote_image" {
                    let picture = args.get("id").and_then(Value::as_str).and_then(|picture| self.app.state::<RemoteState>().images.original(picture));
                    self.send(match picture {
                        Some(value) => json!({ "t": "result", "id": id, "ok": true, "value": value }),
                        None => json!({ "t": "result", "id": id, "ok": false, "error": { "code": "NOT_FOUND", "message": "That picture is no longer kept on the computer; reopen the session to see it again.", "retry": "never" } }),
                    });
                    return;
                }
                if command == "session_subscribe" {
                    let result = self.subscribe(&args);
                    self.send(match result {
                        Ok(()) => json!({ "t": "result", "id": id, "ok": true, "value": null }),
                        Err(error) => json!({ "t": "result", "id": id, "ok": false, "error": error }),
                    });
                    return;
                }
                // Refused before it runs, so trying again is safe.
                if self.in_flight.load(Ordering::Relaxed) >= MAX_IN_FLIGHT {
                    let error = thingmaker_supervisor::DesktopError::limit_exceeded("Too many requests at once from this phone; nothing was done.");
                    self.send(json!({ "t": "result", "id": id, "ok": false, "error": error }));
                    return;
                }
                self.in_flight.fetch_add(1, Ordering::Relaxed);
                let app = self.app.clone();
                let out = self.out.clone();
                let in_flight = self.in_flight.clone();
                let images = self.app.state::<RemoteState>().images.clone();
                tokio::spawn(async move {
                    let reply = match dispatch::dispatch(&app, &command, args).await {
                        Ok(value) => Ok(lighten(&images, value).await),
                        Err(error) => Err(error),
                    };
                    in_flight.fetch_sub(1, Ordering::Relaxed);
                    let frame = match reply {
                        Ok(value) => json!({ "t": "result", "id": id, "ok": true, "value": value }),
                        Err(error) => json!({ "t": "result", "id": id, "ok": false, "error": error }),
                    };
                    out.send(frame.to_string());
                });
            }
            Some("unchannel") => {
                if let Some(task) = frame.get("cid").and_then(Value::as_u64).and_then(|cid| self.channels.remove(&cid)) {
                    task.abort();
                }
            }
            Some("ping") => self.send(json!({ "t": "pong", "at": now_ms() })),
            Some("install_status") => {
                let id = frame.get("id").and_then(Value::as_str).unwrap_or_default();
                let state = frame.get("state").and_then(Value::as_str).unwrap_or("unknown");
                let message = frame.get("message").and_then(Value::as_str).map(str::to_string);
                self.app.state::<RemoteState>().set_offer_state(&self.app, id, state, message);
            }
            _ => {}
        }
    }

    /// `session_subscribe`'s channel, as `channel` frames on this socket.
    fn subscribe(&mut self, args: &Value) -> Result<(), Value> {
        let handle: SessionHandle = serde_json::from_value(args.get("handle").cloned().unwrap_or(Value::Null)).map_err(|error| json!({ "code": "UNSUPPORTED", "message": format!("handle: {error}"), "retry": "never" }))?;
        let cid = args.get("onEvent").and_then(|channel| channel.get("__channel")).and_then(Value::as_u64).ok_or_else(|| json!({ "code": "UNSUPPORTED", "message": "onEvent must be a channel", "retry": "never" }))?;
        let state = self.app.state::<AppState>();
        let actor = crate::commands::session::actor_for(&state, &handle).map_err(|error| serde_json::to_value(error).unwrap_or(Value::Null))?;
        let mut subscription = actor.subscribe();
        let out = self.out.clone();
        let images = self.app.state::<RemoteState>().images.clone();
        let task = tokio::spawn(async move {
            while let Some(event) = subscription.recv().await {
                let data = lighten(&images, serde_json::to_value(&*event).unwrap_or(Value::Null)).await;
                let frame = json!({ "t": "channel", "cid": cid, "data": data });
                if !out.send(frame.to_string()) {
                    break;
                }
            }
        });
        if let Some(previous) = self.channels.insert(cid, task) {
            previous.abort();
        }
        Ok(())
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        for (_, task) in self.channels.drain() {
            task.abort();
        }
    }
}

/// What a phone is sent, with its big pictures as thumbnails; the decoding
/// runs off the async threads.
async fn lighten(images: &Arc<super::images::ImageCache>, mut value: Value) -> Value {
    let images = images.clone();
    tokio::task::spawn_blocking(move || {
        images.lighten(&mut value);
        value
    })
    .await
    .unwrap_or(Value::Null)
}

/// A phone's WebSocket on the local listener: its frames, through the same
/// conversation as a relayed one.
/// Frames waiting for one phone before it counts as fallen behind. A phone
/// that far behind is closed: it reconnects and reloads its screens rather
/// than silently missing events.
const MAX_QUEUED: usize = 4096;
/// Calls one phone may have running at once; more are refused unrun.
const MAX_IN_FLIGHT: usize = 16;

/// The frames on their way to one phone, counted.
#[derive(Clone)]
pub(super) struct Outbox {
    tx: mpsc::UnboundedSender<String>,
    queued: Arc<AtomicUsize>,
    overflowed: Arc<AtomicBool>,
}

/// The other end of an [`Outbox`]: what the transport writes to the phone.
pub(super) struct OutboxReader {
    rx: mpsc::UnboundedReceiver<String>,
    queued: Arc<AtomicUsize>,
}

pub(super) fn outbox() -> (Outbox, OutboxReader) {
    let (tx, rx) = mpsc::unbounded_channel();
    let queued = Arc::new(AtomicUsize::new(0));
    (Outbox { tx, queued: queued.clone(), overflowed: Arc::new(AtomicBool::new(false)) }, OutboxReader { rx, queued })
}

impl Outbox {
    /// Queues a frame; false once the phone has gone or fallen behind, which
    /// ends the conversation.
    pub(super) fn send(&self, frame: String) -> bool {
        if self.overflowed.load(Ordering::Relaxed) {
            return false;
        }
        if self.queued.fetch_add(1, Ordering::Relaxed) >= MAX_QUEUED {
            self.queued.fetch_sub(1, Ordering::Relaxed);
            self.overflowed.store(true, Ordering::Relaxed);
            tracing::warn!("a phone fell behind; closing it so it resyncs");
            return false;
        }
        if self.tx.send(frame).is_err() {
            self.queued.fetch_sub(1, Ordering::Relaxed);
            return false;
        }
        true
    }

    async fn closed(&self) {
        self.tx.closed().await;
    }

    fn overflowed(&self) -> bool {
        self.overflowed.load(Ordering::Relaxed)
    }
}

impl OutboxReader {
    pub(super) async fn recv(&mut self) -> Option<String> {
        let frame = self.rx.recv().await;
        if frame.is_some() {
            self.queued.fetch_sub(1, Ordering::Relaxed);
        }
        frame
    }
}

async fn serve(app: AppHandle, socket: WebSocket) {
    use futures_util::{SinkExt, StreamExt};
    let (mut sink, mut stream) = socket.split();
    let (incoming_tx, incoming) = mpsc::unbounded_channel::<String>();
    let (outgoing, mut outgoing_rx) = outbox();
    tokio::spawn(async move {
        while let Some(Ok(message)) = stream.next().await {
            match message {
                Message::Text(text) => {
                    if incoming_tx.send(text.to_string()).is_err() {
                        break;
                    }
                }
                Message::Close(_) => break,
                _ => {}
            }
        }
    });
    tokio::spawn(async move {
        while let Some(frame) = outgoing_rx.recv().await {
            if sink.send(Message::Text(frame.into())).await.is_err() {
                break;
            }
        }
        let _ = sink.close().await;
    });
    converse(app, incoming, outgoing).await;
}

/// One phone's conversation with the bridge, whatever carries it — the
/// local listener or the relay. It ends when either side goes; dropping
/// `outgoing` closes the phone's side.
pub(super) async fn converse(app: AppHandle, mut incoming: mpsc::UnboundedReceiver<String>, outgoing: Outbox) {
    // The first frame names the phone; nothing else is read before it.
    let device = match tokio::time::timeout(Duration::from_secs(10), incoming.recv()).await {
        Ok(Some(text)) => {
            let frame: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
            let token = frame.get("token").and_then(Value::as_str).unwrap_or_default();
            if frame.get("t").and_then(Value::as_str) == Some("hello") { app.state::<RemoteState>().authenticate(token) } else { None }
        }
        _ => None,
    };
    let Some(device) = device else {
        let _ = outgoing.send(json!({ "t": "denied", "message": "This phone is not paired with this computer, or its pairing was revoked." }).to_string());
        return;
    };
    let remote = app.state::<RemoteState>();
    remote.connected(&app, &device.id, true);
    let _ = outgoing.send(json!({ "t": "welcome", "device": device.id, "name": remote.host_name.clone(), "version": env!("CARGO_PKG_VERSION") }).to_string());
    if let Some(digest) = crate::commands::crew::latest() {
        let _ = outgoing.send(event_frame(crate::commands::crew::CREW_EVENT, &digest).to_string());
    }

    let mut events = remote.events.subscribe();
    let mut revoked = remote.revoked.subscribe();
    let mut direct = remote.direct.subscribe();
    let mut connection = Connection { app: app.clone(), device: device.id.clone(), out: outgoing.clone(), channels: HashMap::new(), in_flight: Arc::new(AtomicUsize::new(0)) };
    loop {
        tokio::select! {
            frame = incoming.recv() => match frame {
                Some(text) => {
                    if let Ok(frame) = serde_json::from_str::<Value>(&text) {
                        connection.handle(frame);
                    }
                }
                None => break,
            },
            event = events.recv() => match event {
                Ok(frame) => {
                    if !outgoing.send(frame.to_string()) {
                        break;
                    }
                }
                // Events were missed: the phone reconnects and reloads.
                Err(_) => break,
            },
            frame = direct.recv() => match frame {
                Ok((target, frame)) if target.as_deref().is_none_or(|target| target == device.id) => {
                    if !outgoing.send(frame.to_string()) {
                        break;
                    }
                }
                Ok(_) => {}
                Err(_) => break,
            },
            gone = revoked.recv() => {
                if matches!(gone.as_deref(), Ok(id) if id == device.id || id == "*") {
                    let _ = outgoing.send(json!({ "t": "denied", "message": "This phone's pairing was revoked on the computer." }).to_string());
                    break;
                }
            }
            () = outgoing.closed() => break,
        }
        if outgoing.overflowed() {
            break;
        }
    }
    drop(connection);
    remote.connected(&app, &device.id, false);
}

/// A shared event frame, serialized once for every phone.
pub fn event_frame(name: &str, payload: &str) -> Arc<str> {
    let payload = if payload.trim().is_empty() { "null" } else { payload };
    Arc::from(format!(r#"{{"t":"event","name":{},"payload":{}}}"#, Value::from(name), payload))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_event_frame_carries_the_payload_as_json() {
        let frame: Value = serde_json::from_str(&event_frame("thingmaker://job", r#"{"id":"j1"}"#)).unwrap();
        assert_eq!(frame, json!({ "t": "event", "name": "thingmaker://job", "payload": { "id": "j1" } }));
        let empty: Value = serde_json::from_str(&event_frame("x", "")).unwrap();
        assert_eq!(empty["payload"], Value::Null);
    }
}

#[cfg(test)]
mod outbox_tests {
    use super::*;

    #[tokio::test]
    async fn a_phone_that_falls_behind_is_cut_off_and_reading_makes_room() {
        let (outbox, mut reader) = outbox();
        for i in 0..MAX_QUEUED {
            assert!(outbox.send(format!("frame {i}")), "room for {i}");
        }
        assert!(!outbox.send("one too many".into()), "the phone fell behind");
        assert!(outbox.overflowed());
        // Once cut off it stays cut off: the conversation ends and the phone resyncs.
        assert_eq!(reader.recv().await.as_deref(), Some("frame 0"));
        assert!(!outbox.send("after".into()));
    }
}
