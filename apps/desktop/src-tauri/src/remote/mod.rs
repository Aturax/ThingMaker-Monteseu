//! Remote control from a paired phone, through the user's Cloudflare relay.
//!
//! Off until the user turns it on in Settings. When on, the Mac keeps one
//! connection open to its relay — a Worker on the user's workers.dev address
//! (`apps/relay`), behind Cloudflare Access — and answers what the phone sends
//! there; nothing on the Mac listens to the network (a development build
//! also listens on loopback, for an emulator through `adb reverse`). Access
//! keeps everyone without the service token away from the relay, and a
//! per-phone token, issued by scanning a QR code on this Mac, is the key to
//! the bridge itself. What a phone may do is the list in [`dispatch::ALLOWED`].

pub mod apk;
pub mod devices;
pub mod dispatch;
pub mod images;
mod lan;
mod relay;
mod server;
pub mod tools;

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Listener, Manager, State};
use thingmaker_supervisor::DesktopError;
use tokio::sync::broadcast;

use crate::commands::CommandResult;
use devices::{ConnectionMode, Device, RemoteConfig};

pub const REMOTE_EVENT: &str = "thingmaker://remote";
/// How long a pairing QR stays good.
const PAIRING_MS: i64 = 10 * 60_000;
/// Wrong codes before a pairing is called off.
const PAIRING_ATTEMPTS: u32 = 5;
/// How often the bridge checks what it should be listening on.
const ADDRESS_CHECK: Duration = Duration::from_secs(30);
/// The events a phone's screens listen to, as the desktop's do.
/// The crew digest also feeds the phone's home-screen widgets.
const FORWARDED: [&str; 3] = [crate::commands::delegation::JOB_EVENT, crate::commands::bigthing::BIGTHING_EVENT, crate::commands::crew::CREW_EVENT];

pub(crate) fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or_default()
}

struct Pairing {
    code: String,
    expires_at: i64,
    attempts: u32,
}

struct Listening {
    addresses: Vec<SocketAddr>,
    tasks: Vec<tauri::async_runtime::JoinHandle<()>>,
}

pub struct RemoteState {
    data_dir: PathBuf,
    pub host_name: String,
    config: Mutex<RemoteConfig>,
    pairing: Mutex<Option<Pairing>>,
    listening: Mutex<Option<Listening>>,
    connections: Mutex<HashMap<String, usize>>,
    /// Event frames for every connected phone.
    pub events: broadcast::Sender<Arc<str>>,
    /// A revoked phone's id ("*" for all): its sockets close.
    pub revoked: broadcast::Sender<String>,
    /// Frames for one phone (`Some(id)`) or for every phone (`None`).
    pub direct: broadcast::Sender<(Option<String>, Arc<str>)>,
    offers: Mutex<HashMap<String, apk::ApkOffer>>,
    /// Originals of the pictures phones got as thumbnails.
    pub images: Arc<images::ImageCache>,
    /// The Mac's line to its relay: off, connecting, connected or error.
    relay: Mutex<RelayView>,
    /// Wakes the relay connection when its settings change.
    pub relay_changed: tokio::sync::Notify,
}

/// How the Mac's connection to its relay is doing.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RelayView {
    pub url: Option<String>,
    /// off, connecting, connected, error.
    pub state: String,
    pub message: Option<String>,
    /// Whether a Cloudflare Access service token is set.
    pub access: bool,
}

/// An address the phone can reach in either mode: https, a host, no path.
pub fn normalize_url(raw: &str, mode: ConnectionMode) -> Result<String, DesktopError> {
    let trimmed = raw.trim().trim_end_matches('/');
    let with_scheme = if trimmed.contains("://") { trimmed.to_string() } else { format!("https://{trimmed}") };
    // A development build may use a relay or tunnel on this computer.
    if cfg!(debug_assertions) && (with_scheme.starts_with("http://localhost:") || with_scheme.starts_with("http://127.0.0.1:")) {
        return Ok(with_scheme);
    }
    let Some(host) = with_scheme.strip_prefix("https://") else {
        return Err(DesktopError::unsupported("The address has to be https://…"));
    };
    if host.is_empty() || host.contains('/') || host.contains(' ') || !host.contains('.') {
        return Err(DesktopError::unsupported(match mode {
            ConnectionMode::Relay => "The relay address is the Worker's host, like https://thingmaker-relay.you.workers.dev",
            ConnectionMode::Direct => "The address is your tunnel's public host, like https://thingmaker.example.com",
        }));
    }
    Ok(with_scheme)
}

/// The address the phone uses in the configured mode.
pub fn phone_url(config: &RemoteConfig) -> Option<String> {
    match config.mode {
        ConnectionMode::Relay => config.relay_url.clone(),
        ConnectionMode::Direct => config.direct_url.clone(),
    }
}

/// Development builds only: a standing pairing code from the environment, so
/// an emulator can pair without scanning. Compiled out of the app you install.
fn dev_pairing() -> Option<Pairing> {
    if !cfg!(debug_assertions) {
        return None;
    }
    let code = std::env::var("THINGMAKER_REMOTE_DEV_PAIR_CODE").ok().filter(|code| code.len() >= 6)?;
    Some(Pairing { code, expires_at: i64::MAX, attempts: 0 })
}

fn computer_name() -> String {
    if cfg!(windows) {
        return std::env::var("COMPUTERNAME").ok().filter(|name| !name.is_empty()).unwrap_or_else(|| "PC".into());
    }
    std::process::Command::new("scutil")
        .args(["--get", "ComputerName"])
        .output()
        .ok()
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .map(|name| name.trim().to_string())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "Mac".into())
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceView {
    id: String,
    name: String,
    paired_at: i64,
    last_seen: Option<i64>,
    connected: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PairingView {
    code: String,
    expires_at: i64,
    /// What the QR encodes, for a phone that types it in instead.
    payload: String,
    qr_svg: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteStatus {
    enabled: bool,
    port: u16,
    name: String,
    /// How the phone reaches this computer, and the address it uses then.
    mode: ConnectionMode,
    direct_url: Option<String>,
    /// The Mac's line to the relay.
    relay: RelayView,
    listening: Vec<String>,
    devices: Vec<DeviceView>,
    pairing: Option<PairingView>,
    /// Apps sent to phones today, newest first.
    offers: Vec<apk::ApkOffer>,
}

impl RemoteState {
    fn new(data_dir: PathBuf) -> Self {
        let (events, _) = broadcast::channel(256);
        let (revoked, _) = broadcast::channel(16);
        let (direct, _) = broadcast::channel(64);
        Self {
            config: Mutex::new(devices::load(&data_dir)),
            data_dir,
            host_name: computer_name(),
            pairing: Mutex::new(dev_pairing()),
            listening: Mutex::new(None),
            connections: Mutex::new(HashMap::new()),
            events,
            revoked,
            direct,
            offers: Mutex::new(HashMap::new()),
            images: Arc::new(images::ImageCache::default()),
            relay: Mutex::new(RelayView { url: None, state: "off".into(), message: None, access: false }),
            relay_changed: tokio::sync::Notify::new(),
        }
    }

    pub fn offer(&self, id: &str) -> Option<apk::ApkOffer> {
        self.offers.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).get(id).cloned()
    }

    /// What a phone said about an offered app.
    pub fn set_offer_state(&self, app: &AppHandle, id: &str, state: &str, message: Option<String>) {
        tracing::info!(offer = id, state, message = message.as_deref().unwrap_or(""), "phone install");
        if let Some(offer) = self.offers.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).get_mut(id) {
            offer.state = state.chars().take(20).collect();
            offer.message = message.map(|text| text.chars().take(300).collect());
        }
        self.changed(app);
    }

    pub(crate) fn connected_devices(&self) -> Vec<String> {
        self.connections.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).iter().filter(|(_, count)| **count > 0).map(|(id, _)| id.clone()).collect()
    }

    /// Offers an APK to one phone, or to every connected one.
    pub async fn send_apk(&self, app: &AppHandle, path: &str, device: Option<String>) -> Result<apk::ApkOffer, DesktopError> {
        let connected = self.connected_devices();
        let reachable = match &device {
            Some(id) => connected.contains(id),
            None => !connected.is_empty(),
        };
        if !reachable {
            return Err(DesktopError::not_ready("No phone is connected right now. Open ThingMaker on the phone (or let its connection come back) and send again."));
        }
        let mut offer = apk::prepare(path, device.clone()).await?;
        let lasting = std::time::Duration::from_millis(apk::OFFER_MS as u64);
        if let Some(nearby) = lan::open(app.clone(), lasting).await {
            offer.nearby = Some((format!("{}/v1/apk/{}", nearby.base, offer.id), nearby.cert));
        }
        let frame: Arc<str> = Arc::from(apk::frame(&offer, &self.host_name));
        {
            let mut offers = self.offers.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            let day_ago = now_ms() - 24 * 60 * 60_000;
            offers.retain(|_, kept| kept.offered_at > day_ago);
            offers.insert(offer.id.clone(), offer.clone());
        }
        let _ = self.direct.send((device, frame));
        self.changed(app);
        Ok(offer)
    }

    pub(crate) fn config(&self) -> RemoteConfig {
        self.config.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone()
    }

    fn update(&self, change: impl FnOnce(&mut RemoteConfig)) -> Result<RemoteConfig, DesktopError> {
        let mut config = self.config.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        change(&mut config);
        devices::save(&self.data_dir, &config).map_err(|error| DesktopError::io(format!("could not save the phone settings: {error}")))?;
        Ok(config.clone())
    }

    /// The device a `hello` token belongs to; notes when it was last seen.
    pub fn authenticate(&self, token: &str) -> Option<Device> {
        // Development builds only: a token from the environment, so an
        // emulator or a browser can be tried without pairing. Compiled out
        // of the app you install.
        #[cfg(debug_assertions)]
        if let Ok(dev) = std::env::var("THINGMAKER_REMOTE_DEV_TOKEN")
            && dev.len() >= 32
            && devices::same(token, &dev)
        {
            return Some(Device { id: "dev".into(), name: "Development".into(), token_hash: String::new(), paired_at: 0, last_seen: None });
        }
        let device = self.config().device_for(token).cloned()?;
        let id = device.id.clone();
        let _ = self.update(|config| {
            if let Some(entry) = config.devices.iter_mut().find(|entry| entry.id == id) {
                entry.last_seen = Some(now_ms());
            }
        });
        Some(device)
    }

    /// A pairing code for a token, once, while the QR is fresh.
    pub fn redeem(&self, code: &str, device_name: &str) -> Result<(Device, String), String> {
        {
            let mut pairing = self.pairing.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            let Some(current) = pairing.as_mut() else { return Err("No pairing is open on the Mac. Open Settings → Phone and press Pair a phone.".into()) };
            if now_ms() > current.expires_at {
                *pairing = None;
                return Err("That code has expired. Show a new one on the Mac.".into());
            }
            if !devices::same(&current.code, &code.trim().to_ascii_uppercase()) {
                current.attempts += 1;
                if current.attempts >= PAIRING_ATTEMPTS {
                    *pairing = None;
                }
                return Err("That code is not the one on the Mac.".into());
            }
            *pairing = None;
        }
        let token = devices::new_secret();
        let name = device_name.trim().chars().take(60).collect::<String>();
        let device = Device {
            id: uuid::Uuid::new_v4().simple().to_string()[..12].to_string(),
            name: if name.is_empty() { "Phone".into() } else { name },
            token_hash: devices::hash(&token),
            paired_at: now_ms(),
            last_seen: None,
        };
        let added = device.clone();
        self.update(|config| config.devices.push(added)).map_err(|error| error.message)?;
        Ok((device, token))
    }

    pub fn connected(&self, app: &AppHandle, device: &str, on: bool) {
        {
            let mut connections = self.connections.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            let count = connections.entry(device.to_string()).or_default();
            if on {
                *count += 1;
            } else {
                *count = count.saturating_sub(1);
            }
        }
        self.changed(app);
    }

    pub fn changed(&self, app: &AppHandle) {
        let _ = app.emit(REMOTE_EVENT, ());
    }

    fn status(&self) -> RemoteStatus {
        let config = self.config();
        let connections = self.connections.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone();
        let listening = self.listening.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_ref().map(|listening| listening.addresses.iter().map(ToString::to_string).collect()).unwrap_or_default();
        let pairing = self.pairing.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_ref().filter(|pairing| pairing.expires_at > now_ms()).map(|pairing| self.pairing_view(&config, pairing));
        RemoteStatus {
            enabled: config.enabled,
            port: config.port,
            name: self.host_name.clone(),
            mode: config.mode,
            direct_url: config.direct_url.clone(),
            relay: self.relay_view(),
            listening,
            devices: config
                .devices
                .iter()
                .map(|device| DeviceView { id: device.id.clone(), name: device.name.clone(), paired_at: device.paired_at, last_seen: device.last_seen, connected: connections.get(&device.id).copied().unwrap_or(0) > 0 })
                .collect(),
            pairing,
            offers: {
                let mut offers: Vec<apk::ApkOffer> = self.offers.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).values().cloned().collect();
                offers.sort_by_key(|offer| std::cmp::Reverse(offer.offered_at));
                offers.truncate(10);
                offers
            },
        }
    }

    pub(crate) fn relay_view(&self) -> RelayView {
        self.relay.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone()
    }

    pub(crate) fn set_relay(&self, app: &AppHandle, state: &str, message: Option<String>) {
        let config = self.config();
        let next = RelayView { url: config.relay_url.clone(), state: state.into(), message, access: config.access_client_id.is_some() && config.access_client_secret.is_some() };
        let mut current = self.relay.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if *current != next {
            *current = next;
            drop(current);
            self.changed(app);
        }
    }

    /// The Mac's key to its relay, made the first time it is needed.
    pub(crate) fn mac_key(&self) -> Result<String, DesktopError> {
        if let Some(key) = self.config().mac_key.filter(|key| key.len() >= 32) {
            return Ok(key);
        }
        let key = devices::new_secret();
        let made = key.clone();
        self.update(|config| config.mac_key = Some(made))?;
        Ok(key)
    }

    fn pairing_view(&self, config: &RemoteConfig, pairing: &Pairing) -> PairingView {
        // Everything the phone needs, the Access service token included: it
        // is shown on this Mac's screen only, for the phone to scan.
        let payload = serde_json::json!({
            "v": 3,
            "name": self.host_name,
            "mode": config.mode,
            "url": phone_url(config),
            "code": pairing.code,
            "accessId": config.access_client_id,
            "accessSecret": config.access_client_secret,
        })
        .to_string();
        let qr_svg = qrcode::QrCode::new(format!("thingmaker-pair:{payload}").as_bytes())
            .map(|code| code.render::<qrcode::render::svg::Color>().min_dimensions(220, 220).quiet_zone(true).build())
            .unwrap_or_default();
        PairingView { code: pairing.code.clone(), expires_at: pairing.expires_at, payload, qr_svg }
    }

    /// The addresses the bridge should be on right now.
    fn wanted(&self) -> Vec<SocketAddr> {
        let config = self.config();
        if !config.enabled {
            return Vec::new();
        }
        // Loopback only, ever: in the Direct mode the user's tunnel forwards
        // to it, and a development build also listens for an emulator
        // through `adb reverse`. In the Relay mode the computer only connects out.
        if config.mode == ConnectionMode::Direct || cfg!(debug_assertions) { vec![SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), config.port)] } else { Vec::new() }
    }

    /// Listens where it should, closing listeners that no longer should be.
    fn apply(&self, app: &AppHandle) {
        let wanted = self.wanted();
        let mut listening = self.listening.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if listening.as_ref().map(|current| &current.addresses) == Some(&wanted) {
            return;
        }
        if let Some(previous) = listening.take() {
            for task in previous.tasks {
                task.abort();
            }
        }
        if wanted.is_empty() {
            drop(listening);
            self.changed(app);
            return;
        }
        let mut tasks = Vec::new();
        for address in &wanted {
            let app = app.clone();
            let address = *address;
            tasks.push(tauri::async_runtime::spawn(async move {
                match tokio::net::TcpListener::bind(address).await {
                    Ok(listener) => {
                        tracing::info!(%address, "phone bridge listening");
                        if let Err(error) = axum::serve(listener, server::router(app)).await {
                            tracing::warn!(%address, %error, "phone bridge stopped");
                        }
                    }
                    Err(error) => tracing::warn!(%address, %error, "phone bridge could not listen"),
                }
            }));
        }
        *listening = Some(Listening { addresses: wanted, tasks });
        drop(listening);
        self.changed(app);
    }
}

/// Sets the bridge up; called once from `setup`.
pub fn start(app: &AppHandle, data_dir: PathBuf) {
    let state = RemoteState::new(data_dir);
    app.manage(state);
    // The agents' side: phone_status and phone_install on the team server.
    if let Some(delegation) = app.state::<crate::state::AppState>().delegation.get() {
        delegation.add_extension(std::sync::Arc::new(tools::PhoneTools { app: app.clone() }));
    }
    for name in FORWARDED {
        let handle = app.clone();
        app.listen_any(name, move |event| {
            let remote = handle.state::<RemoteState>();
            if remote.events.receiver_count() > 0 {
                let _ = remote.events.send(server::event_frame(name, event.payload()));
            }
        });
    }
    let relay_app = app.clone();
    tauri::async_runtime::spawn(async move { relay::run(relay_app).await });
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            app.state::<RemoteState>().apply(&app);
            tokio::time::sleep(ADDRESS_CHECK).await;
        }
    });
}

/// How the phone reaches this computer: the mode, its address, and the
/// Cloudflare Access service token in front of it (needed for the relay,
/// optional for a tunnel).
#[tauri::command]
pub fn remote_set_connection(mode: ConnectionMode, url: String, access_client_id: Option<String>, access_client_secret: Option<String>, app: AppHandle, remote: State<'_, RemoteState>) -> CommandResult<RemoteStatus> {
    let url = normalize_url(&url, mode)?;
    let clean = |value: Option<String>| value.map(|value| value.trim().to_string()).filter(|value| !value.is_empty());
    let (id, secret) = (clean(access_client_id), clean(access_client_secret));
    remote.update(|config| {
        config.mode = mode;
        match mode {
            ConnectionMode::Relay => config.relay_url = Some(url),
            ConnectionMode::Direct => config.direct_url = Some(url),
        }
        // Left empty, the token already saved stays.
        if id.is_some() {
            config.access_client_id = id;
        }
        if secret.is_some() {
            config.access_client_secret = secret;
        }
    })?;
    remote.relay_changed.notify_waiters();
    remote.apply(&app);
    remote.changed(&app);
    Ok(remote.status())
}

/// Clears the saved Access service token.
#[tauri::command]
pub fn remote_clear_access(app: AppHandle, remote: State<'_, RemoteState>) -> CommandResult<RemoteStatus> {
    remote.update(|config| {
        config.access_client_id = None;
        config.access_client_secret = None;
    })?;
    remote.relay_changed.notify_waiters();
    remote.changed(&app);
    Ok(remote.status())
}

#[tauri::command]
pub fn remote_status(remote: State<'_, RemoteState>) -> RemoteStatus {
    remote.status()
}

#[tauri::command]
pub fn remote_set_enabled(enabled: bool, app: AppHandle, remote: State<'_, RemoteState>) -> CommandResult<RemoteStatus> {
    remote.update(|config| config.enabled = enabled)?;
    remote.relay_changed.notify_waiters();
    if !enabled {
        *remote.pairing.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
        let _ = remote.revoked.send("*".into());
    }
    remote.apply(&app);
    Ok(remote.status())
}

#[tauri::command]
pub fn remote_pair_start(app: AppHandle, remote: State<'_, RemoteState>) -> CommandResult<PairingView> {
    if !remote.config().enabled {
        return Err(DesktopError::not_ready("Turn on phone access first."));
    }
    if phone_url(&remote.config()).is_none() {
        return Err(DesktopError::not_ready("Set the address the phone uses first."));
    }
    let pairing = Pairing { code: devices::new_pairing_code(), expires_at: now_ms() + PAIRING_MS, attempts: 0 };
    let view = remote.pairing_view(&remote.config(), &pairing);
    *remote.pairing.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(pairing);
    remote.changed(&app);
    Ok(view)
}

#[tauri::command]
pub fn remote_pair_cancel(app: AppHandle, remote: State<'_, RemoteState>) {
    *remote.pairing.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
    remote.changed(&app);
}

#[tauri::command]
pub fn remote_device_revoke(id: String, app: AppHandle, remote: State<'_, RemoteState>) -> CommandResult<RemoteStatus> {
    remote.update(|config| config.devices.retain(|device| device.id != id))?;
    let _ = remote.revoked.send(id);
    remote.changed(&app);
    Ok(remote.status())
}

/// A file picker for the app to send.
#[tauri::command]
pub async fn remote_pick_apk(app: AppHandle) -> CommandResult<Option<String>> {
    use tauri_plugin_dialog::DialogExt;
    let picked = tauri::async_runtime::spawn_blocking(move || app.dialog().file().set_title("Choose an Android app to install on the phone").add_filter("Android app", &["apk"]).blocking_pick_file())
        .await
        .map_err(|error| DesktopError::io(format!("file picker failed: {error}")))?;
    Ok(picked.map(|path| path.to_string()))
}

#[tauri::command]
pub async fn remote_send_apk(path: String, device: Option<String>, app: AppHandle, remote: State<'_, RemoteState>) -> CommandResult<apk::ApkOffer> {
    remote.send_apk(&app, &path, device).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_phone_address_is_an_https_host_in_either_mode() {
        let relay = ConnectionMode::Relay;
        assert_eq!(normalize_url("thingmaker-relay.pau.workers.dev/", relay).unwrap(), "https://thingmaker-relay.pau.workers.dev");
        assert_eq!(normalize_url(" https://thingmaker-relay.pau.workers.dev ", relay).unwrap(), "https://thingmaker-relay.pau.workers.dev");
        assert!(normalize_url("http://thingmaker-relay.pau.workers.dev", relay).is_err(), "the phone only talks https");
        assert!(normalize_url("https://x.workers.dev/app", relay).is_err());
        assert!(normalize_url("localhost", relay).is_err());
        let direct = ConnectionMode::Direct;
        assert_eq!(normalize_url("thingmaker.example.com", direct).unwrap(), "https://thingmaker.example.com");
        assert!(normalize_url("http://thingmaker.example.com", direct).is_err());
    }

    #[test]
    fn the_phone_uses_the_address_of_the_chosen_mode_and_only_direct_listens() {
        let mut config = RemoteConfig { enabled: true, relay_url: Some("https://r.workers.dev".into()), direct_url: Some("https://t.example.com".into()), ..RemoteConfig::default() };
        assert_eq!(phone_url(&config).as_deref(), Some("https://r.workers.dev"));
        config.mode = ConnectionMode::Direct;
        assert_eq!(phone_url(&config).as_deref(), Some("https://t.example.com"));
        let saved: RemoteConfig = serde_json::from_str(r#"{"enabled":true,"relayUrl":"https://r.workers.dev"}"#).unwrap();
        assert_eq!(saved.mode, ConnectionMode::Relay, "a configuration from before the modes keeps the relay");
    }

    #[test]
    fn a_pairing_code_works_once_while_fresh_and_not_after_five_misses() {
        let dir = tempfile::tempdir().unwrap();
        let remote = RemoteState::new(dir.path().to_path_buf());
        assert!(remote.redeem("ANY", "Pixel").is_err(), "nothing to redeem");
        *remote.pairing.lock().unwrap() = Some(Pairing { code: "ABCDEFGHJK".into(), expires_at: now_ms() + 60_000, attempts: 0 });
        let (device, token) = remote.redeem("abcdefghjk", "Pixel 9").unwrap();
        assert_eq!(device.name, "Pixel 9");
        assert_eq!(remote.authenticate(&token).map(|found| found.id), Some(device.id));
        assert!(remote.redeem("ABCDEFGHJK", "Again").is_err(), "a code is good once");

        *remote.pairing.lock().unwrap() = Some(Pairing { code: "ABCDEFGHJK".into(), expires_at: now_ms() + 60_000, attempts: 0 });
        for _ in 0..PAIRING_ATTEMPTS {
            assert!(remote.redeem("WRONGWRONG", "Guess").is_err());
        }
        assert!(remote.redeem("ABCDEFGHJK", "Late").is_err(), "five misses call it off");

        *remote.pairing.lock().unwrap() = Some(Pairing { code: "ABCDEFGHJK".into(), expires_at: now_ms() - 1, attempts: 0 });
        assert!(remote.redeem("ABCDEFGHJK", "Stale").is_err(), "an expired code is refused");
    }
}
