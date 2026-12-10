//! Local Image Generation: image models that run on this computer.
//!
//! The engine is [MFLUX](https://github.com/mflux-community/mflux), which runs
//! image models on Apple silicon through MLX. ThingMaker keeps everything in
//! its own folder ([`ImageHome`]): MFLUX in a Python environment made with
//! `uv`, and the models in a Hugging Face cache. Nothing else on the Mac
//! changes, and Ollama is not involved.
//!
//! A session or a team helper on an image model has the id `@image/<id>`. It
//! runs this executable as a small ACP agent ([`IMAGE_ARG`]): the chat agent's
//! protocol with an [`ImageBackend`] in place of Ollama. Each prompt is one
//! picture to make ([`parse_request`]); the reply is the picture as workspace
//! Markdown, which the transcript shows inline. The generator runs offline,
//! inside the same sandbox as a local agent, and one picture is made at a
//! time on this computer.

use std::{
    fs,
    io::Read,
    path::{Component, Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};

use super::{
    chat_agent::ChatBackend,
    ollama::{ChatChunk, ChatEnd, ChatMessage, ToolUpdate},
    recommended::Fit,
};

/// The argument that starts this executable as the image agent.
pub const IMAGE_ARG: &str = "--thingmaker-local-image";
/// The image folder ([`ImageHome`]) the agent works from.
pub const HOME_ENV: &str = "THINGMAKER_LOCAL_IMAGES";
/// How a stored model id marks an image model.
pub const PREFIX: &str = "@image/";
/// The MFLUX release ThingMaker installs and has checked against its models.
pub const MFLUX_VERSION: &str = "0.24.0";
/// Where pictures go when a request names no file, relative to the workspace.
pub const OUTPUT_DIR: &str = "output/imagegen";
/// The Python the engine runs on, installed by `uv` for ThingMaker alone.
const PYTHON_VERSION: &str = "3.12";

/// Pictures a request may ask for at once.
pub const MAX_COUNT: u32 = 4;
/// Smallest and largest side, in pixels. Sides are rounded to 16.
pub const MIN_SIDE: u32 = 256;
pub const MAX_SIDE: u32 = 1536;
pub const DEFAULT_SIDE: u32 = 1024;
/// Longest a single picture may take before it is given up.
const GENERATION_TIMEOUT: Duration = Duration::from_secs(20 * 60);

/// One model of the built-in list. The list is part of ThingMaker and never
/// fetched: each entry is a pre-quantized MFLUX build at a fixed revision.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageModel {
    pub id: &'static str,
    pub name: &'static str,
    pub purpose: &'static str,
    #[serde(skip)]
    pub repo: &'static str,
    #[serde(skip)]
    pub revision: &'static str,
    pub size_bytes: u64,
    pub license: &'static str,
    /// Whether the license allows commercial use of what it makes.
    pub commercial: bool,
    /// Whether it can start from reference pictures (an edit).
    pub references: bool,
    /// The folder of the repository that holds the model, when the
    /// repository has more than the model: only it is downloaded.
    #[serde(skip)]
    folder: Option<&'static str>,
    /// What makes a picture from text.
    #[serde(skip)]
    command: Program,
    /// The one that starts from reference pictures, for models that can.
    #[serde(skip)]
    edit_command: Option<&'static str>,
    /// MFLUX's name for the architecture, needed with a local model folder.
    #[serde(skip)]
    base_model: &'static str,
    /// Options this model always takes, after the ones every model takes.
    #[serde(skip)]
    options: &'static [&'static str],
    /// About what generating at 1024×1024 needs in memory, weights included.
    #[serde(skip)]
    pub memory_bytes: u64,
}

/// What makes a model's pictures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Program {
    /// One of the installed MFLUX's own commands.
    Mflux(&'static str),
    /// A script of the patches ThingMaker carries for a model the installed
    /// MFLUX cannot run yet, run with the engine's Python
    /// ([`super::image_patches`]). It takes the same options as MFLUX's
    /// commands.
    Patch(&'static str),
}

const GB: u64 = 1_000_000_000;

pub const MODELS: &[ImageModel] = &[
    ImageModel {
        id: "flux2-klein-4b",
        name: "FLUX.2 [klein] 4B",
        purpose: "All-round pictures, and edits from reference pictures. The quickest.",
        repo: "mflux-community/flux2-klein-4b-mflux-q4",
        revision: "794cd159538149ad9830848508c31f0ea7088e58",
        size_bytes: 4_619_704_206,
        license: "Apache 2.0",
        commercial: true,
        references: true,
        folder: None,
        command: Program::Mflux("mflux-generate-flux2"),
        edit_command: Some("mflux-generate-flux2-edit"),
        base_model: "flux2-klein-4b",
        options: &[],
        memory_bytes: 9 * GB,
    },
    ImageModel {
        id: "z-image-turbo",
        name: "Z-Image Turbo",
        purpose: "Photorealistic pictures, and text inside pictures.",
        repo: "mflux-community/z-image-turbo-mflux-q4",
        revision: "f427e257d8e6ffa03edd4d9ac554a05809da456c",
        size_bytes: 5_902_988_435,
        license: "Apache 2.0",
        commercial: true,
        references: false,
        folder: None,
        command: Program::Mflux("mflux-generate-z-image-turbo"),
        edit_command: None,
        base_model: "z-image-turbo",
        options: &[],
        memory_bytes: 10 * GB,
    },
    ImageModel {
        id: "flux2-klein-9b",
        name: "FLUX.2 [klein] 9B",
        purpose: "More detail than 4B, and edits from reference pictures. Slower.",
        repo: "mflux-community/flux2-klein-9b-mflux-q4",
        revision: "fcbc7528d6b4193cca919390a2a8b5b59e601f65",
        size_bytes: 9_541_196_072,
        license: "FLUX Non-Commercial",
        commercial: false,
        references: true,
        folder: None,
        command: Program::Mflux("mflux-generate-flux2"),
        edit_command: Some("mflux-generate-flux2-edit"),
        base_model: "flux2-klein-9b",
        options: &[],
        memory_bytes: 16 * GB,
    },
    ImageModel {
        id: "qwen-image-2.1",
        name: "Qwen-Image 2.1",
        purpose: "Detailed, photorealistic pictures. Slow: several minutes a picture.",
        repo: "mlx-community/Qwen-Image-2.1-mflux-q4",
        revision: "746a58556820933a2df5c75887a2570f1ad200c0",
        size_bytes: 9_600_382_952,
        license: "Apache 2.0",
        commercial: true,
        references: false,
        folder: None,
        command: Program::Mflux("mflux-generate-qwen-2.1"),
        edit_command: None,
        base_model: "qwen-image-2.1",
        // Reuses part of a step's work on steps that change little: about a
        // quarter faster, barely softer.
        options: &["--step-cache-ratio", "0.3"],
        memory_bytes: 9 * GB,
    },
    ImageModel {
        id: "ideogram-4.6",
        name: "Ideogram 4.6",
        purpose: "Posters, logos and signs: the best at text inside pictures. Slow: several minutes a picture.",
        repo: "Ouinche/Ideogram-4.6-dev-MLX-4bit",
        revision: "57f2a5273b91425b2096719640d93bfa81051c38",
        size_bytes: 9_657_401_235,
        license: "Ideogram 4.6 Non-Commercial",
        commercial: false,
        references: false,
        // The repository also has a 5.8 GB prompt writer, which is not used.
        folder: Some("image-model"),
        command: Program::Patch("ideogram46_generate.py"),
        edit_command: None,
        base_model: "ideogram-4.6",
        options: &[],
        memory_bytes: 12 * GB,
    },
];

/// The built-in model with this id (`flux2-klein-4b`) or model id
/// (`@image/flux2-klein-4b`).
pub fn model(id: &str) -> Option<&'static ImageModel> {
    let id = id.strip_prefix(PREFIX).unwrap_or(id);
    MODELS.iter().find(|model| model.id == id)
}

pub fn is_image_model(id: &str) -> bool {
    id.starts_with(PREFIX)
}

pub fn model_id(model: &ImageModel) -> String {
    format!("{PREFIX}{}", model.id)
}

/// Whether a model fits this computer's memory.
pub fn fit(model: &ImageModel, memory: u64) -> Fit {
    if memory >= model.memory_bytes + model.memory_bytes / 2 {
        Fit::Fits
    } else if memory >= model.memory_bytes {
        Fit::Tight
    } else {
        Fit::TooBig
    }
}

/// Why this computer cannot run image models, or `None` when it can: MLX
/// needs a Mac with Apple silicon.
pub fn unsupported_reason() -> Option<&'static str> {
    if !cfg!(target_os = "macos") {
        return Some("Local image generation needs a Mac with Apple silicon.");
    }
    if cfg!(target_arch = "aarch64") {
        return None;
    }
    // An Intel build under Rosetta still runs on Apple silicon.
    let arm = Command::new("/usr/sbin/sysctl").args(["-n", "hw.optional.arm64"]).output().is_ok_and(|output| String::from_utf8_lossy(&output.stdout).trim() == "1");
    (!arm).then_some("Local image generation needs a Mac with Apple silicon.")
}

/// ThingMaker's image folder and everything in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageHome(pub PathBuf);

impl ImageHome {
    /// Inside the Local Models folder of ThingMaker's data folder.
    pub fn new(data_dir: &Path) -> Self {
        Self(super::local_home(data_dir).join("images"))
    }

    pub fn from_env() -> Option<Self> {
        std::env::var_os(HOME_ENV).map(|dir| Self(PathBuf::from(dir)))
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    fn engine_dir(&self) -> PathBuf {
        self.0.join("engine")
    }

    fn engine_bin(&self, program: &str) -> PathBuf {
        self.engine_dir().join("bin").join(program)
    }

    fn engine_marker(&self) -> PathBuf {
        self.engine_dir().join("thingmaker-engine.json")
    }

    /// `uv` installed for ThingMaker alone, when the Mac has none.
    fn own_uv_dir(&self) -> PathBuf {
        self.0.join("uv")
    }

    /// The Hugging Face home: models live under `hub/`.
    fn hf_home(&self) -> PathBuf {
        self.0.join("hf")
    }

    fn model_dir(&self, model: &ImageModel) -> PathBuf {
        self.hf_home().join("hub").join(format!("models--{}", model.repo.replace('/', "--")))
    }

    fn snapshot(&self, model: &ImageModel) -> PathBuf {
        self.model_dir(model).join("snapshots").join(model.revision)
    }

    /// The model's own folder: the snapshot, or the folder in it that holds the model.
    fn model_path(&self, model: &ImageModel) -> PathBuf {
        let snapshot = self.snapshot(model);
        match model.folder {
            Some(folder) => snapshot.join(folder),
            None => snapshot,
        }
    }

    /// Where the patches ThingMaker carries are written ([`super::image_patches`]).
    fn patches_dir(&self) -> PathBuf {
        self.engine_dir().join("thingmaker-patches")
    }

    fn model_marker(&self, model: &ImageModel) -> PathBuf {
        self.0.join("models").join(format!("{}.json", model.id))
    }

    fn lock_file(&self) -> PathBuf {
        self.0.join("generate.lock")
    }

    /// The MFLUX version installed, when the engine is complete.
    pub fn engine_version(&self) -> Option<String> {
        let text = fs::read_to_string(self.engine_marker()).ok()?;
        let marker: EngineMarker = serde_json::from_str(&text).ok()?;
        self.engine_bin("python").is_file().then_some(marker.mflux)
    }

    pub fn is_installed(&self, model: &ImageModel) -> bool {
        self.model_marker(model).is_file() && self.model_path(model).is_dir()
    }

    /// The installed models, in the list's order.
    pub fn installed(&self) -> Vec<&'static ImageModel> {
        MODELS.iter().filter(|model| self.is_installed(model)).collect()
    }

    /// Bytes of a model's files on disk. The Hugging Face cache keeps large
    /// files in a store shared by every model (`hub/blobs/`) and links each
    /// model's own `blobs/` to them, so links are followed here.
    pub fn bytes_on_disk(&self, model: &ImageModel) -> u64 {
        let Ok(entries) = fs::read_dir(self.model_dir(model).join("blobs")) else { return 0 };
        entries.flatten().filter_map(|entry| fs::metadata(entry.path()).ok()).filter(|meta| meta.is_file()).map(|meta| meta.len()).sum()
    }

    /// Removes a model's files, shared-store copies included, with the
    /// engine's own cache tool when it is there. The engine and other
    /// models stay.
    pub fn delete(&self, model: &ImageModel) -> Result<(), String> {
        // Not under a picture being made: hold the generation lock throughout.
        fs::create_dir_all(self.path()).map_err(|error| error.to_string())?;
        let lock = fs::OpenOptions::new().create(true).truncate(false).write(true).open(self.lock_file()).map_err(|error| error.to_string())?;
        match lock.try_lock() {
            Ok(()) => {}
            Err(fs::TryLockError::WouldBlock) => return Err("A picture is being made on this computer; delete the model when it finishes.".into()),
            Err(fs::TryLockError::Error(error)) => return Err(error.to_string()),
        }
        let _ = fs::remove_file(self.model_marker(model));
        let hf = self.engine_bin("hf");
        if hf.is_file() && self.model_dir(model).is_dir() {
            let mut command = Command::new(hf);
            command
                .args(["cache", "rm", &format!("model/{}", model.repo), "--yes"])
                .current_dir(self.path())
                .env("HF_HOME", self.hf_home())
                .env("HF_HUB_OFFLINE", "1")
                .env("HF_HUB_DISABLE_TELEMETRY", "1");
            let _ = run(command, &AtomicBool::new(false), Duration::from_secs(120), &mut |_| {});
        }
        match fs::remove_dir_all(self.model_dir(model)) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(format!("could not remove {}: {error}", model.name)),
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct EngineMarker {
    mflux: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct ModelMarker {
    repo: String,
    revision: String,
}

/// Every file's size under `dir`, symlinks not followed (the Hugging Face
/// cache links snapshots to blobs, so each byte counts once).
fn dir_size(dir: &Path) -> u64 {
    let Ok(entries) = fs::read_dir(dir) else { return 0 };
    entries
        .flatten()
        .map(|entry| match entry.file_type() {
            Ok(kind) if kind.is_dir() => dir_size(&entry.path()),
            Ok(kind) if kind.is_file() => entry.metadata().map(|meta| meta.len()).unwrap_or(0),
            _ => 0,
        })
        .sum()
}

/// Free space on the disk holding `path` (or its nearest existing parent).
pub fn free_bytes(path: &Path) -> Option<u64> {
    let existing = path.ancestors().find(|dir| dir.exists())?;
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let name = std::ffi::CString::new(existing.as_os_str().as_bytes()).ok()?;
        // SAFETY: `name` is a valid C string and `stats` a writable struct of the right type.
        let mut stats: libc::statvfs = unsafe { std::mem::zeroed() };
        if unsafe { libc::statvfs(name.as_ptr(), &mut stats) } != 0 {
            return None;
        }
        Some(stats.f_bavail as u64 * stats.f_frsize as u64)
    }
    #[cfg(not(unix))]
    {
        let _ = existing;
        None
    }
}

// ---------------------------------------------------------------------------
// Running programs

/// How a program run by this module ended, when not with success.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunError {
    Cancelled,
    Failed(String),
}

impl From<String> for RunError {
    fn from(message: String) -> Self {
        Self::Failed(message)
    }
}

/// Runs `command` to the end, passing each line it prints (either stream,
/// `\r`-separated progress included) to `on_line`, and stopping it when
/// `cancel` is set or `timeout` passes. On failure the error carries the
/// last lines it printed.
fn run(mut command: Command, cancel: &AtomicBool, timeout: Duration, on_line: &mut dyn FnMut(&str)) -> Result<(), RunError> {
    command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    // Its own process group, so stopping it stops what it started too (an
    // installer's curl, say).
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    let mut child = command.spawn().map_err(|error| RunError::Failed(format!("could not start {:?}: {error}", command.get_program())))?;
    let (send, lines) = mpsc::channel::<String>();
    let readers: Vec<_> = [child.stdout.take().map(|out| Box::new(out) as Box<dyn Read + Send>), child.stderr.take().map(|err| Box::new(err) as Box<dyn Read + Send>)]
        .into_iter()
        .flatten()
        .map(|stream| {
            let send = send.clone();
            std::thread::spawn(move || read_lines(stream, &send))
        })
        .collect();
    drop(send);
    let started = Instant::now();
    let mut tail: Vec<String> = Vec::new();
    let mut keep = |line: String, on_line: &mut dyn FnMut(&str)| {
        on_line(&line);
        tail.push(line);
        if tail.len() > 6 {
            tail.remove(0);
        }
    };
    let status = loop {
        match lines.recv_timeout(Duration::from_millis(200)) {
            Ok(line) => keep(line, on_line),
            Err(mpsc::RecvTimeoutError::Timeout) | Err(mpsc::RecvTimeoutError::Disconnected) => {}
        }
        if cancel.load(Ordering::Relaxed) {
            stop(&mut child);
            return Err(RunError::Cancelled);
        }
        if started.elapsed() > timeout {
            stop(&mut child);
            return Err(RunError::Failed(format!("stopped after {} minutes", timeout.as_secs() / 60)));
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {}
            Err(error) => return Err(RunError::Failed(error.to_string())),
        }
    };
    for reader in readers {
        let _ = reader.join();
    }
    while let Ok(line) = lines.try_recv() {
        keep(line, on_line);
    }
    if status.success() {
        Ok(())
    } else {
        let detail = tail.iter().rev().find(|line| !line.trim().is_empty()).cloned().unwrap_or_else(|| format!("exited with {status}"));
        Err(RunError::Failed(detail))
    }
}

fn read_lines(mut stream: Box<dyn Read + Send>, send: &mpsc::Sender<String>) {
    let mut buffer = [0u8; 8192];
    let mut line = Vec::new();
    loop {
        let count = match stream.read(&mut buffer) {
            Ok(0) | Err(_) => break,
            Ok(count) => count,
        };
        for &byte in &buffer[..count] {
            if byte == b'\n' || byte == b'\r' {
                if !line.is_empty() {
                    let _ = send.send(String::from_utf8_lossy(&line).trim_end().to_string());
                    line.clear();
                }
            } else {
                line.push(byte);
            }
        }
        // A progress bar writes `\r<frame>` and nothing after it until the
        // next frame: a frame that has arrived whole (tqdm's end with `]`)
        // is passed on now, not one step late.
        if line.last() == Some(&b']') {
            let _ = send.send(String::from_utf8_lossy(&line).trim_end().to_string());
            line.clear();
        }
    }
    if !line.is_empty() {
        let _ = send.send(String::from_utf8_lossy(&line).trim_end().to_string());
    }
}

fn stop(child: &mut Child) {
    #[cfg(unix)]
    if let Ok(group) = i32::try_from(child.id()) {
        // SAFETY: signalling the process group this module created for the child.
        unsafe { libc::kill(-group, libc::SIGKILL) };
    }
    let _ = child.kill();
    let _ = child.wait();
}

// ---------------------------------------------------------------------------
// Installing the engine

/// What an engine install says while it runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum InstallEvent {
    Step { step: InstallStep, message: String },
    Log { line: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum InstallStep {
    Uv,
    Python,
    Engine,
    Check,
}

/// `uv` on this Mac: on PATH, in the usual install folders, or ThingMaker's own.
fn find_uv(home: &ImageHome, user_home: Option<&Path>) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH").unwrap_or_default();
    let mut candidates: Vec<PathBuf> = vec![home.own_uv_dir().join("uv")];
    candidates.extend(std::env::split_paths(&path_var).map(|dir| dir.join("uv")));
    if let Some(user) = user_home {
        candidates.push(user.join(".local/bin/uv"));
        candidates.push(user.join(".cargo/bin/uv"));
    }
    candidates.extend([PathBuf::from("/opt/homebrew/bin/uv"), PathBuf::from("/usr/local/bin/uv")]);
    candidates.into_iter().find(|candidate| candidate.is_file())
}

/// A `uv` command that keeps to ThingMaker's folder: its own Python, no
/// user or project configuration.
fn uv_command(uv: &Path, home: &ImageHome) -> Command {
    let mut command = Command::new(uv);
    command
        .current_dir(home.path())
        .env("UV_PYTHON_INSTALL_DIR", home.path().join("python"))
        .env("UV_PYTHON_PREFERENCE", "only-managed")
        .env("UV_NO_CONFIG", "1")
        .env_remove("VIRTUAL_ENV")
        .env_remove("PYTHONPATH")
        .env_remove("PYTHONHOME");
    command
}

/// Installs MFLUX in ThingMaker's folder: `uv` first if the Mac has none
/// (Astral's official installer, into ThingMaker's folder), then Python
/// and MFLUX. Returns the installed MFLUX version.
pub fn install_engine(home: &ImageHome, user_home: Option<&Path>, cancel: &AtomicBool, on_event: &mut dyn FnMut(InstallEvent)) -> Result<String, RunError> {
    if let Some(reason) = unsupported_reason() {
        return Err(RunError::Failed(reason.into()));
    }
    fs::create_dir_all(home.path()).map_err(|error| RunError::Failed(format!("could not make {}: {error}", home.path().display())))?;

    let uv = match find_uv(home, user_home) {
        Some(uv) => uv,
        None => {
            on_event(InstallEvent::Step { step: InstallStep::Uv, message: "Getting uv, the Python installer".into() });
            let mut command = Command::new("/bin/sh");
            command
                .args(["-c", "/usr/bin/curl -LsSf https://astral.sh/uv/install.sh | /bin/sh"])
                .env("UV_INSTALL_DIR", home.own_uv_dir())
                .env("UV_NO_MODIFY_PATH", "1")
                .env("INSTALLER_NO_MODIFY_PATH", "1");
            run(command, cancel, Duration::from_secs(10 * 60), &mut |line| on_event(InstallEvent::Log { line: line.to_string() }))?;
            let own = home.own_uv_dir().join("uv");
            if !own.is_file() {
                return Err(RunError::Failed("uv's installer finished without installing uv".into()));
            }
            own
        }
    };

    on_event(InstallEvent::Step { step: InstallStep::Python, message: format!("Setting up Python {PYTHON_VERSION}") });
    let engine = home.engine_dir();
    let _ = fs::remove_dir_all(&engine);
    let mut venv = uv_command(&uv, home);
    venv.arg("venv").arg("--python").arg(PYTHON_VERSION).arg(&engine);
    run(venv, cancel, Duration::from_secs(10 * 60), &mut |line| on_event(InstallEvent::Log { line: line.to_string() }))?;

    on_event(InstallEvent::Step { step: InstallStep::Engine, message: format!("Installing MFLUX {MFLUX_VERSION} (about 1 GB)") });
    let mut install = uv_command(&uv, home);
    install.args(["pip", "install", "--python"]).arg(home.engine_bin("python")).arg(format!("mflux=={MFLUX_VERSION}"));
    run(install, cancel, Duration::from_secs(30 * 60), &mut |line| on_event(InstallEvent::Log { line: line.to_string() }))?;

    on_event(InstallEvent::Step { step: InstallStep::Check, message: "Checking the engine".into() });
    let mut version = String::new();
    let mut check = Command::new(home.engine_bin("python"));
    check.args(["-I", "-c", "import importlib.metadata as m, mflux; print(m.version('mflux'))"]).current_dir(home.path());
    run(check, cancel, Duration::from_secs(5 * 60), &mut |line| {
        if !line.trim().is_empty() {
            version = line.trim().to_string();
        }
    })?;
    let commands = MODELS.iter().flat_map(|model| {
        let command = match model.command {
            Program::Mflux(command) => Some(command),
            Program::Patch(_) => None,
        };
        command.into_iter().chain(model.edit_command)
    });
    for program in commands {
        if !home.engine_bin(program).is_file() {
            return Err(RunError::Failed(format!("MFLUX installed without {program}")));
        }
    }
    super::image_patches::install(&home.patches_dir()).map_err(|error| RunError::Failed(format!("could not add ThingMaker's engine patches: {error}")))?;
    let marker = serde_json::to_string(&EngineMarker { mflux: version.clone() }).unwrap_or_default();
    fs::write(home.engine_marker(), marker).map_err(|error| RunError::Failed(error.to_string()))?;
    on_event(InstallEvent::Log { line: format!("MFLUX {version} is ready") });
    Ok(version)
}

// ---------------------------------------------------------------------------
// Downloading models

/// Downloads a model into ThingMaker's folder with the engine's own
/// Hugging Face client, at the list's fixed revision. Progress is the bytes
/// on disk against the model's size, sent about twice a second. A download
/// that stops part way resumes from what is on disk.
pub fn download(home: &ImageHome, model: &ImageModel, cancel: &AtomicBool, on_progress: &mut dyn FnMut(u64, u64)) -> Result<(), RunError> {
    if home.engine_version().is_none() {
        return Err(RunError::Failed("Install the image engine first.".into()));
    }
    let hf = home.engine_bin("hf");
    if !hf.is_file() {
        return Err(RunError::Failed("The image engine is missing its download tool; install the engine again.".into()));
    }
    let mut command = Command::new(&hf);
    command
        .args(["download", model.repo, "--revision", model.revision])
        .args(model.folder.map(|folder| ["--include".to_string(), format!("{folder}/*")]).into_iter().flatten())
        .current_dir(home.path())
        .env("HF_HOME", home.hf_home())
        // Plain downloads write growing files, so progress can be measured.
        .env("HF_HUB_DISABLE_XET", "1")
        .env("HF_HUB_DISABLE_TELEMETRY", "1")
        .env("HF_HUB_DISABLE_PROGRESS_BARS", "1")
        .env_remove("HF_HUB_OFFLINE")
        .env_remove("HF_TOKEN");
    // Files land in the cache's shared store before they are linked to the
    // model, so progress is what the model had plus what the cache grew by.
    let hf_home = home.hf_home();
    let had = home.bytes_on_disk(model);
    let baseline = dir_size(&hf_home);
    let total = model.size_bytes;
    let mut last = Instant::now() - Duration::from_secs(1);
    let mut report = |on_progress: &mut dyn FnMut(u64, u64)| {
        if last.elapsed() >= Duration::from_millis(500) {
            last = Instant::now();
            on_progress((had + dir_size(&hf_home).saturating_sub(baseline)).min(total), total);
        }
    };
    report(on_progress);
    // `run` calls back per line; progress also needs a beat while the
    // client is quiet, so it runs on a thread and is polled here.
    let (done_send, done) = mpsc::channel();
    let stop = std::sync::Arc::new(AtomicBool::new(false));
    let thread_stop = std::sync::Arc::clone(&stop);
    let worker = std::thread::spawn(move || {
        let outcome = run(command, &thread_stop, Duration::from_secs(6 * 60 * 60), &mut |_| {});
        let _ = done_send.send(outcome);
    });
    let outcome = loop {
        if cancel.load(Ordering::Relaxed) {
            stop.store(true, Ordering::Relaxed);
        }
        match done.recv_timeout(Duration::from_millis(250)) {
            Ok(outcome) => break outcome,
            Err(mpsc::RecvTimeoutError::Timeout) => report(on_progress),
            Err(mpsc::RecvTimeoutError::Disconnected) => break Err(RunError::Failed("the download stopped unexpectedly".into())),
        }
    };
    let _ = worker.join();
    outcome?;
    if !home.model_path(model).is_dir() {
        return Err(RunError::Failed(format!("{} downloaded, but its files are not where they should be", model.name)));
    }
    on_progress(total, total);
    let marker = home.model_marker(model);
    if let Some(parent) = marker.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let text = serde_json::to_string(&ModelMarker { repo: model.repo.into(), revision: model.revision.into() }).unwrap_or_default();
    fs::write(marker, text).map_err(|error| RunError::Failed(error.to_string()))?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Requests

/// One prompt to an image model, read by [`parse_request`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageRequest {
    pub prompt: String,
    pub width: u32,
    pub height: u32,
    pub count: u32,
    pub seed: Option<u32>,
    /// Workspace-relative path for the picture, or for the first of several.
    pub save_as: Option<String>,
    /// Pictures to start from (paths as written).
    pub references: Vec<String>,
}

/// Reads a prompt: everything is the picture's description, except lines
/// that set an option — `Size: 1024x768` (or one number for a square),
/// `Save as: path.png`, `Count: 2`, `Seed: 42`, `Reference: path.png`.
pub fn parse_request(text: &str) -> Result<ImageRequest, String> {
    let mut request = ImageRequest { prompt: String::new(), width: DEFAULT_SIDE, height: DEFAULT_SIDE, count: 1, seed: None, save_as: None, references: Vec::new() };
    let mut description: Vec<&str> = Vec::new();
    for line in text.lines() {
        let Some((key, value)) = option_line(line) else {
            description.push(line);
            continue;
        };
        match key.as_str() {
            "size" | "dimensions" | "resolution" => {
                let (width, height) = parse_size(value).ok_or_else(|| format!("“{value}” is not a size; write it as 1024x768."))?;
                request.width = width;
                request.height = height;
            }
            "width" => request.width = parse_side(value).ok_or_else(|| format!("“{value}” is not a width in pixels."))?,
            "height" => request.height = parse_side(value).ok_or_else(|| format!("“{value}” is not a height in pixels."))?,
            "count" | "images" | "pictures" | "variations" => {
                let count: u32 = value.trim().parse().map_err(|_| format!("“{value}” is not a number of pictures."))?;
                request.count = count.clamp(1, MAX_COUNT);
            }
            "seed" => request.seed = Some(value.trim().parse().map_err(|_| format!("“{value}” is not a seed (a whole number up to 4294967295)."))?),
            "save as" | "save to" | "file" | "output" | "path" => request.save_as = Some(value.trim().trim_matches('`').to_string()),
            "reference" | "references" | "reference image" | "reference images" => {
                request.references.extend(value.split(',').map(|path| path.trim().trim_matches('`').to_string()).filter(|path| !path.is_empty()));
            }
            _ => description.push(line),
        }
    }
    request.prompt = description.join("\n").trim().to_string();
    if request.prompt.is_empty() {
        return Err("Describe the picture to make: what it shows, its style and colours.".into());
    }
    Ok(request)
}

/// `Size: 1024x768` → ("size", "1024x768"), for the keys requests use.
fn option_line(line: &str) -> Option<(String, &str)> {
    let trimmed = line.trim().trim_start_matches(['-', '*', '•']).trim();
    let (key, value) = trimmed.split_once(':')?;
    let key = key.trim().trim_matches('*').trim().to_ascii_lowercase();
    const KEYS: &[&str] = &[
        "size", "dimensions", "resolution", "width", "height", "count", "images", "pictures", "variations", "seed", "save as", "save to", "file", "output", "path", "reference", "references", "reference image", "reference images",
    ];
    let value = value.trim();
    (KEYS.contains(&key.as_str()) && !value.is_empty()).then_some((key, value))
}

fn parse_size(value: &str) -> Option<(u32, u32)> {
    let lowered = value.to_ascii_lowercase().replace('×', "x").replace(" by ", "x").replace("px", "");
    let mut parts = lowered.split('x').map(str::trim);
    let width = parse_side(parts.next()?)?;
    match parts.next() {
        Some(height) => Some((width, parse_side(height)?)),
        None => Some((width, width)),
    }
}

/// A side in pixels, rounded to 16 and kept between [`MIN_SIDE`] and [`MAX_SIDE`].
fn parse_side(value: &str) -> Option<u32> {
    let pixels: u32 = value.trim().trim_end_matches("px").trim().parse().ok()?;
    Some(side(pixels))
}

/// A side as the models take it: rounded to 16, between [`MIN_SIDE`] and [`MAX_SIDE`].
pub fn side(pixels: u32) -> u32 {
    (pixels.saturating_add(8) / 16 * 16).clamp(MIN_SIDE, MAX_SIDE)
}

/// Whether image generation is ready here: the engine and at least one
/// model. The reason when not, for a connection that cannot be offered.
pub fn readiness(home: &ImageHome) -> Result<(), String> {
    if let Some(reason) = unsupported_reason() {
        return Err(reason.into());
    }
    if home.engine_version().is_none() {
        return Err("Set up Local Image Generation in Providers first.".into());
    }
    if home.installed().is_empty() {
        return Err("Download an image model in Providers, under Local Image Generation.".into());
    }
    Ok(())
}

/// A file name from the start of a description: `a-red-fox-in-snow`.
fn slug(prompt: &str) -> String {
    let words: Vec<String> = prompt
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .take(6)
        .map(str::to_ascii_lowercase)
        .collect();
    let mut name = words.join("-");
    name.truncate(40);
    let name = name.trim_matches('-').to_string();
    if name.is_empty() { "image".into() } else { name }
}

/// A workspace-relative path that stays inside the workspace: names and a
/// leading `./` only, with at least one name (no `..`, root or drive).
fn inside(root: &Path, relative: &str) -> Result<PathBuf, String> {
    let path = Path::new(relative);
    let plain = path.components().all(|part| matches!(part, Component::Normal(_) | Component::CurDir));
    if !plain || !path.components().any(|part| matches!(part, Component::Normal(_))) {
        return Err(format!("“{relative}” must be a path inside the workspace, like art/hero.png."));
    }
    Ok(root.join(path))
}

/// Whether `path`, with links resolved, is inside `root`. A path that does
/// not exist yet is judged by its nearest existing folder.
fn resolves_inside(root: &Path, path: &Path) -> Result<(), String> {
    let root = fs::canonicalize(root).map_err(|error| format!("could not resolve {}: {error}", root.display()))?;
    let existing = path.ancestors().find(|dir| dir.exists()).unwrap_or(path);
    let resolved = fs::canonicalize(existing).map_err(|error| format!("could not resolve {}: {error}", existing.display()))?;
    if resolved.starts_with(&root) { Ok(()) } else { Err(format!("{} leads outside the workspace", path.display())) }
}

/// Makes `dir` inside `root`: a link in the workspace must not carry a
/// picture, or a folder made for one, out of it. Checked before making
/// anything, and again once it exists.
fn make_inside(root: &Path, dir: &Path) -> Result<(), String> {
    resolves_inside(root, dir)?;
    fs::create_dir_all(dir).map_err(|error| format!("could not make {}: {error}", dir.display()))?;
    resolves_inside(root, dir)
}

/// Whether a path names a picture file by its extension.
fn is_picture(path: &Path) -> bool {
    path.extension().is_some_and(|ext| matches!(ext.to_string_lossy().to_ascii_lowercase().as_str(), "png" | "jpg" | "jpeg" | "webp"))
}

/// Where each picture of a request goes.
fn destinations(root: &Path, request: &ImageRequest) -> Result<Vec<PathBuf>, String> {
    let count = request.count as usize;
    match &request.save_as {
        Some(given) => {
            let mut path = inside(root, given)?;
            let extension = path.extension().map(|ext| ext.to_string_lossy().to_ascii_lowercase());
            if !matches!(extension.as_deref(), Some("png" | "jpg" | "jpeg" | "webp")) {
                let mut name = path.file_name().map(|name| name.to_os_string()).unwrap_or_default();
                name.push(".png");
                path.set_file_name(name);
            }
            if count == 1 {
                return Ok(vec![path]);
            }
            let stem = path.file_stem().map(|stem| stem.to_string_lossy().into_owned()).unwrap_or_default();
            let extension = path.extension().map(|ext| ext.to_string_lossy().into_owned()).unwrap_or_else(|| "png".into());
            Ok((1..=count).map(|index| path.with_file_name(format!("{stem}-{index}.{extension}"))).collect())
        }
        None => {
            let name = slug(&request.prompt);
            Ok((0..count).map(|_| root.join(OUTPUT_DIR).join(format!("{name}-{}.png", &uuid::Uuid::new_v4().simple().to_string()[..12]))).collect())
        }
    }
}

// ---------------------------------------------------------------------------
// Generating

/// Where a request is: waiting for the computer, loading the model, drawing
/// (MFLUX's denoising steps), saving, then done or failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    Waiting,
    Loading,
    Drawing,
    Saving,
    Done,
    Failed,
}

/// How far a request has come, as the screens draw it. `picture` counts
/// from 1; `steps` is 0 until the model says how many it takes.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    pub stage: Stage,
    pub picture: u32,
    pub pictures: u32,
    pub step: u32,
    pub steps: u32,
    /// MFLUX's own estimate, once a step has been timed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seconds_left: Option<u32>,
    /// Since the request started, waiting included.
    pub seconds: u32,
}

impl Progress {
    pub fn new(pictures: u32) -> Self {
        Self { stage: Stage::Loading, picture: 1, pictures: pictures.max(1), step: 0, steps: 0, seconds_left: None, seconds: 0 }
    }

    /// The share done, 0 to 1, across all the pictures; `None` while
    /// nothing can be measured yet (waiting, or loading the first model).
    pub fn fraction(&self) -> Option<f64> {
        let done_before = f64::from(self.picture.saturating_sub(1));
        let pictures = f64::from(self.pictures.max(1));
        match self.stage {
            Stage::Waiting => None,
            Stage::Loading if self.picture <= 1 => None,
            Stage::Loading => Some(done_before / pictures),
            Stage::Drawing if self.steps > 0 => Some((done_before + f64::from(self.step) / f64::from(self.steps)) / pictures),
            Stage::Drawing => Some(done_before / pictures),
            Stage::Saving => Some((done_before + 1.0) / pictures),
            Stage::Done => Some(1.0),
            Stage::Failed => None,
        }
    }

    /// In words: `Picture 1 of 2 · Step 3 of 9 · about 20 s left`. For an
    /// agent reading progress, and a transcript that cannot draw the bar.
    pub fn label(&self, model: &ImageModel) -> String {
        let mut parts = Vec::new();
        if self.pictures > 1 && !matches!(self.stage, Stage::Waiting | Stage::Done) {
            parts.push(format!("Picture {} of {}", self.picture, self.pictures));
        }
        match self.stage {
            Stage::Waiting => parts.push("Waiting for another picture to finish on this computer".into()),
            Stage::Loading => parts.push(format!("Loading {}", model.name)),
            // The step being drawn: `step` counts the ones finished.
            Stage::Drawing if self.steps > 0 => {
                parts.push(format!("Step {} of {}", (self.step + 1).min(self.steps), self.steps));
                if let Some(left) = self.seconds_left {
                    parts.push(format!("about {left} s left"));
                }
            }
            Stage::Drawing => parts.push("Drawing".into()),
            Stage::Saving => parts.push("Saving".into()),
            Stage::Done => parts.push(format!("Done in {} s", self.seconds)),
            Stage::Failed => parts.push("Stopped".into()),
        }
        parts.join(" · ")
    }
}

/// MFLUX's step counter, as tqdm prints it on stderr:
/// ` 44%|████▍     | 4/9 [00:20<00:25,  5.01s/it]` → (4, 9, Some(25)).
pub fn parse_step(line: &str) -> Option<(u32, u32, Option<u32>)> {
    let after_bar = line.rsplit_once('|').map_or(line, |(_, rest)| rest).trim_start();
    let (counts, rest) = after_bar.split_once(" [")?;
    let (step, steps) = counts.trim().split_once('/')?;
    let (step, steps): (u32, u32) = (step.trim().parse().ok()?, steps.trim().parse().ok()?);
    if steps == 0 || step > steps {
        return None;
    }
    let left = rest.split_once('<').and_then(|(_, after)| after.split([',', ']']).next()).and_then(clock_seconds);
    Some((step, steps, left))
}

/// `00:25` or `1:02:03` in seconds; `?` (not yet known) is `None`.
fn clock_seconds(text: &str) -> Option<u32> {
    let mut total = 0u32;
    for part in text.trim().split(':') {
        total = total.checked_mul(60)?.checked_add(part.parse().ok()?)?;
    }
    Some(total)
}

/// A picture made.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Made {
    pub path: PathBuf,
    pub width: u32,
    pub height: u32,
    pub seed: u32,
    pub seconds: f64,
}

/// Makes the pictures a request asks for with `model`, one at a time and
/// one request at a time on this computer (others wait their turn).
/// Relative paths in the request are read against `root`.
pub fn generate(home: &ImageHome, model: &ImageModel, root: &Path, request: &ImageRequest, cancel: &AtomicBool, on_progress: &mut dyn FnMut(&Progress)) -> Result<Vec<Made>, RunError> {
    let began = Instant::now();
    let mut progress = Progress::new(request.count);
    if home.engine_version().is_none() {
        return Err(RunError::Failed("The image engine is not installed. Install it in Providers, under Local Image Generation.".into()));
    }
    if !home.is_installed(model) {
        return Err(RunError::Failed(format!("{} is not downloaded. Get it in Providers, under Local Image Generation.", model.name)));
    }
    let references = request
        .references
        .iter()
        .map(|given| {
            // Absolute paths are pictures attached to the prompt, or ones the
            // orchestrator names; either way only picture files are read.
            let path = if Path::new(given).is_absolute() {
                PathBuf::from(given)
            } else {
                let path = inside(root, given)?;
                if path.exists() {
                    resolves_inside(root, &path)?;
                }
                path
            };
            if !is_picture(&path) {
                return Err(format!("The reference “{given}” is not a PNG, JPEG or WebP picture."));
            }
            if path.is_file() { Ok(path) } else { Err(format!("The reference picture “{given}” was not found.")) }
        })
        .collect::<Result<Vec<_>, String>>()?;
    let edit = match (references.is_empty(), model.edit_command) {
        (true, _) => None,
        (false, Some(command)) => Some(command),
        (false, None) => return Err(RunError::Failed(format!("{} cannot start from reference pictures; ask without a reference, or use FLUX.2 [klein].", model.name))),
    };
    let targets = destinations(root, request)?;

    fs::create_dir_all(home.path()).map_err(|error| RunError::Failed(error.to_string()))?;
    let lock = fs::OpenOptions::new().create(true).truncate(false).write(true).open(home.lock_file()).map_err(|error| RunError::Failed(error.to_string()))?;
    let mut said_waiting = false;
    loop {
        match lock.try_lock() {
            Ok(()) => break,
            Err(fs::TryLockError::WouldBlock) => {
                if !said_waiting {
                    progress.stage = Stage::Waiting;
                    on_progress(&progress);
                    said_waiting = true;
                }
                if cancel.load(Ordering::Relaxed) {
                    return Err(RunError::Cancelled);
                }
                std::thread::sleep(Duration::from_millis(300));
            }
            Err(fs::TryLockError::Error(error)) => return Err(RunError::Failed(error.to_string())),
        }
    }

    if matches!(model.command, Program::Patch(_)) {
        super::image_patches::install(&home.patches_dir()).map_err(|error| RunError::Failed(format!("could not add ThingMaker's engine patches: {error}")))?;
    }
    let low_ram = super::memory_bytes().is_some_and(|memory| memory <= 17 * GB);
    let mut made = Vec::new();
    for (index, target) in targets.iter().enumerate() {
        let seed = request.seed.map(|seed| seed.wrapping_add(index as u32)).unwrap_or_else(random_seed);
        progress = Progress { stage: Stage::Loading, picture: index as u32 + 1, step: 0, steps: 0, seconds_left: None, seconds: began.elapsed().as_secs() as u32, ..progress };
        on_progress(&progress);
        let parent = target.parent().unwrap_or(root);
        make_inside(root, parent)?;
        let extension = target.extension().map(|ext| ext.to_string_lossy().into_owned()).unwrap_or_else(|| "png".into());
        let temporary = parent.join(format!(".thingmaker-{}.{extension}", uuid::Uuid::new_v4().simple()));
        let (program, mut args): (PathBuf, Vec<String>) = match (edit, model.command) {
            (Some(command), _) | (None, Program::Mflux(command)) => (home.engine_bin(command), Vec::new()),
            (None, Program::Patch(script)) => (home.engine_bin("python"), vec!["-I".into(), home.patches_dir().join(script).to_string_lossy().into_owned()]),
        };
        args.extend([
            "--model".into(),
            home.model_path(model).to_string_lossy().into_owned(),
            "--base-model".into(),
            model.base_model.into(),
            format!("--prompt={}", request.prompt),
            "--width".into(),
            request.width.to_string(),
            "--height".into(),
            request.height.to_string(),
            "--seed".into(),
            seed.to_string(),
            "--no-exif".into(),
            "--output".into(),
            temporary.to_string_lossy().into_owned(),
        ]);
        args.extend(model.options.iter().map(|option| option.to_string()));
        if low_ram {
            args.push("--low-ram".into());
        }
        if edit.is_some() {
            args.push("--image-paths".into());
            args.extend(references.iter().map(|path| path.to_string_lossy().into_owned()));
        }
        // Offline, and inside the same sandbox as a local agent: it can
        // reach this computer and nothing else.
        let (executable, prefix) = super::sandbox::wrap(&program, &[]).map_err(RunError::Failed)?;
        let mut command = Command::new(executable);
        command
            .args(prefix)
            .args(&args)
            .current_dir(root)
            .env("HF_HOME", home.hf_home())
            .env("HF_HUB_OFFLINE", "1")
            .env("TRANSFORMERS_OFFLINE", "1")
            .env("HF_HUB_DISABLE_TELEMETRY", "1")
            .env_remove("PYTHONPATH")
            .env_remove("PYTHONHOME")
            .env_remove("VIRTUAL_ENV");
        let started = Instant::now();
        // Each of MFLUX's step lines moves the bar; the last step is
        // followed by decoding and saving.
        let outcome = run(command, cancel, GENERATION_TIMEOUT, &mut |line| {
            let Some((step, steps, left)) = parse_step(line) else { return };
            let stage = if step >= steps { Stage::Saving } else { Stage::Drawing };
            let left = if stage == Stage::Drawing { left } else { None };
            if (stage, step, steps, left) == (progress.stage, progress.step, progress.steps, progress.seconds_left) {
                return;
            }
            progress = Progress { stage, step, steps, seconds_left: left, seconds: began.elapsed().as_secs() as u32, ..progress };
            on_progress(&progress);
        });
        if let Err(error) = outcome {
            let _ = fs::remove_file(&temporary);
            return Err(match error {
                RunError::Cancelled => RunError::Cancelled,
                RunError::Failed(detail) => RunError::Failed(format!("{} could not make the picture: {detail}", model.name)),
            });
        }
        if !temporary.is_file() {
            return Err(RunError::Failed(format!("{} finished without writing the picture", model.name)));
        }
        fs::rename(&temporary, target).map_err(|error| RunError::Failed(format!("could not save {}: {error}", target.display())))?;
        made.push(Made { path: target.clone(), width: request.width, height: request.height, seed, seconds: started.elapsed().as_secs_f64() });
    }
    on_progress(&Progress { stage: Stage::Done, step: progress.steps, seconds_left: None, seconds: began.elapsed().as_secs() as u32, picture: progress.pictures, ..progress });
    Ok(made)
}

fn random_seed() -> u32 {
    let bytes = uuid::Uuid::new_v4();
    let bytes = bytes.as_bytes();
    u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}

/// The reply for pictures made: each as workspace Markdown, which the
/// transcript shows inline. With `facts`, a line under each says its path,
/// size, seed, model and time, for an agent that reads rather than sees.
pub fn reply(model: &ImageModel, root: &Path, request: &ImageRequest, made: &[Made], note: Option<&str>, facts: bool) -> String {
    let alt: String = request.prompt.lines().next().unwrap_or_default().chars().filter(|c| !matches!(c, '[' | ']')).take(80).collect();
    let mut text = String::new();
    if let Some(note) = note {
        text.push_str(note);
        text.push_str("\n\n");
    }
    for picture in made {
        let shown = picture.path.strip_prefix(root).map(|path| path.to_string_lossy().replace('\\', "/")).unwrap_or_else(|_| picture.path.to_string_lossy().into_owned());
        text.push_str(&format!("![{alt}]({shown})\n\n"));
        if facts {
            text.push_str(&format!("`{shown}` · {}×{} · seed {} · {} · {:.0} s\n\n", picture.width, picture.height, picture.seed, model.name, picture.seconds));
        }
    }
    text.trim_end().to_string()
}

// ---------------------------------------------------------------------------
// Painted edits

/// The picture work MFLUX has no command for, in the engine's own Python
/// (Pillow comes with MFLUX): `mask <original> <painted> <mask-out>` finds
/// what was painted on a copy of a picture; `paste <original> <edited>
/// <mask> <out>` puts an edit back inside that area only, with a soft edge.
const PAINT_SCRIPT: &str = r#"
import json, sys
from PIL import Image, ImageChops, ImageFilter
mode = sys.argv[1]
if mode == "mask":
    a = Image.open(sys.argv[2]).convert("RGB")
    b = Image.open(sys.argv[3]).convert("RGB")
    if a.size != b.size:
        print(json.dumps({"painted": False}))
        sys.exit(0)
    r, g, bl = ImageChops.difference(a, b).split()
    d = ImageChops.lighter(ImageChops.lighter(r, g), bl)
    m = d.point(lambda v: 255 if v > 40 else 0).filter(ImageFilter.MinFilter(3)).filter(ImageFilter.MaxFilter(5))
    share = m.histogram()[255] / float(a.size[0] * a.size[1])
    m.save(sys.argv[4])
    print(json.dumps({"painted": 0.0005 < share < 0.6, "share": share, "width": a.size[0], "height": a.size[1]}))
elif mode == "paste":
    o = Image.open(sys.argv[2]).convert("RGB")
    e = Image.open(sys.argv[3]).convert("RGB").resize(o.size, Image.LANCZOS)
    m = Image.open(sys.argv[4]).convert("L").filter(ImageFilter.MaxFilter(15)).filter(ImageFilter.GaussianBlur(8))
    Image.composite(e, o, m).save(sys.argv[5])
    print(json.dumps({"ok": True}))
"#;

/// A picture and a painted copy of it: the area to change, and its size.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Painted {
    pub original: PathBuf,
    pub marked: PathBuf,
    pub mask: PathBuf,
    pub width: u32,
    pub height: u32,
}

/// What the model is told with a painted picture.
pub const PAINTED_GUIDANCE: &str = "Change only the area painted in bright pink, and remove the pink paint. Keep everything else exactly the same.";

fn paint_tool(home: &ImageHome, args: &[&Path], mode: &str, cancel: &AtomicBool) -> Result<serde_json::Value, RunError> {
    let (executable, prefix) = super::sandbox::wrap(&home.engine_bin("python"), &[]).map_err(RunError::Failed)?;
    let mut command = Command::new(executable);
    command.args(prefix).args(["-I", "-c", PAINT_SCRIPT, mode]).args(args).current_dir(home.path()).env_remove("PYTHONPATH").env_remove("PYTHONHOME");
    let mut last = String::new();
    run(command, cancel, Duration::from_secs(120), &mut |line| {
        if line.trim_start().starts_with('{') {
            last = line.trim().to_string();
        }
    })?;
    serde_json::from_str(&last).map_err(|_| RunError::Failed("the painted area could not be read".into()))
}

/// Whether `marked` is `original` with an area painted over (a small or
/// middling share of it changed), and that area as a mask in `dir`. Two
/// different pictures are not a painted pair: they stay two references.
pub fn painted(home: &ImageHome, dir: &Path, original: &Path, marked: &Path, cancel: &AtomicBool) -> Result<Option<Painted>, RunError> {
    let mask = dir.join("painted-mask.png");
    let found = paint_tool(home, &[original, marked, &mask], "mask", cancel)?;
    if found["painted"] != serde_json::json!(true) {
        return Ok(None);
    }
    let side = |key: &str| found[key].as_u64().and_then(|value| u32::try_from(value).ok()).unwrap_or(DEFAULT_SIDE);
    Ok(Some(Painted { original: original.into(), marked: marked.into(), mask, width: side("width"), height: side("height") }))
}

/// Puts an edit back into the original inside the painted area only, so the
/// rest of the picture stays exactly as it was. Writes over `edited`.
pub fn paste_inside(home: &ImageHome, painted: &Painted, edited: &Path, cancel: &AtomicBool) -> Result<(), RunError> {
    paint_tool(home, &[&painted.original, edited, &painted.mask, edited], "paste", cancel).map(|_| ())
}

/// Whether a prompt sets the size itself.
fn names_size(text: &str) -> bool {
    text.lines().any(|line| option_line(line).is_some_and(|(key, _)| matches!(key.as_str(), "size" | "dimensions" | "resolution" | "width" | "height")))
}

// ---------------------------------------------------------------------------
// The agent

/// The image agent's backend: the chat agent's protocol, with pictures in
/// place of Ollama's replies.
pub struct ImageBackend {
    pub home: ImageHome,
    /// The workspace: where pictures are saved and paths are read from.
    pub root: PathBuf,
}

impl ChatBackend for ImageBackend {
    fn models(&self) -> Vec<String> {
        self.home.installed().into_iter().map(|model| model.id.to_string()).collect()
    }

    fn thinks(&self, _: &str) -> bool {
        false
    }

    fn display_name(&self, model: &str) -> String {
        self::model(model).map(|model| model.name.to_string()).unwrap_or_else(|| model.to_string())
    }

    fn chat(&self, model: &str, messages: &[ChatMessage], _: Option<u64>, _: Option<bool>, cancel: &AtomicBool, on_chunk: &mut dyn FnMut(ChatChunk)) -> Result<ChatEnd, String> {
        let spec = self::model(model).ok_or_else(|| format!("{model} is not an image model ThingMaker knows"))?;
        let message = messages.iter().rev().find(|message| message.role == "user").ok_or("Describe the picture to make.")?;
        let mut request = parse_request(&message.content)?;
        // Pictures attached to the prompt are references, kept for the turn.
        let attached = tempfile::tempdir().map_err(|error| error.to_string())?;
        let mut note = None;
        if !message.images.is_empty() {
            if spec.references {
                for (index, data) in message.images.iter().enumerate() {
                    let bytes = decode_base64(data.rsplit(',').next().unwrap_or(data)).ok_or("An attached picture could not be read.")?;
                    let path = attached.path().join(format!("reference-{index}.png"));
                    fs::write(&path, bytes).map_err(|error| error.to_string())?;
                    request.references.push(path.to_string_lossy().into_owned());
                }
            } else {
                note = Some(format!("{} cannot start from a picture, so the attached one was not used.", spec.name));
            }
        }
        // A picture and a painted copy of it, attached together (the brush
        // in the transcript): the model sees the paint, and its result is
        // put back inside the painted area only.
        let mut paint = None;
        if spec.references && message.images.len() == 2 && request.references.len() == 2 {
            let (original, marked) = (PathBuf::from(&request.references[0]), PathBuf::from(&request.references[1]));
            match painted(&self.home, attached.path(), &original, &marked, cancel) {
                Ok(Some(found)) => {
                    request.references = vec![found.marked.to_string_lossy().into_owned()];
                    request.prompt = format!("{}\n\n{PAINTED_GUIDANCE}", request.prompt);
                    if !names_size(&message.content) {
                        request.width = side(found.width);
                        request.height = side(found.height);
                    }
                    paint = Some(found);
                }
                Ok(None) => {}
                Err(RunError::Cancelled) => return Ok(ChatEnd::Cancelled),
                Err(RunError::Failed(message)) => return Err(message),
            }
        }
        // The picture's progress is a tool call the transcript draws as a
        // progress card: loading, each step with the time left, saving.
        let what = if request.count == 1 { "Making a picture".to_string() } else { format!("Making {} pictures", request.count) };
        let from = if paint.is_some() { " in the painted area" } else if request.references.is_empty() { "" } else { " from the reference" };
        let id = format!("picture-{}", uuid::Uuid::new_v4().simple());
        let title = format!("{what}{from} · {}×{} · {}", request.width, request.height, spec.name);
        let update = |status: &'static str, progress: &Progress, text: Option<String>| {
            ChatChunk::Tool(ToolUpdate { id: id.clone(), title: title.clone(), status, text, meta: Some(progress_meta(spec, &request, progress)) })
        };
        on_chunk(update("in_progress", &Progress::new(request.count), None));
        let mut last = Progress::new(request.count);
        let outcome = generate(&self.home, spec, &self.root, &request, cancel, &mut |progress| {
            last = *progress;
            if progress.stage != Stage::Done {
                on_chunk(update("in_progress", progress, Some(progress.label(spec))));
            }
        });
        let failed = Progress { stage: Stage::Failed, seconds_left: None, ..last };
        let outcome = match (outcome, &paint) {
            (Ok(made), Some(found)) => made.iter().try_for_each(|picture| paste_inside(&self.home, found, &picture.path, cancel)).map(|()| made),
            (outcome, _) => outcome,
        };
        let made = match outcome {
            Ok(made) => made,
            Err(RunError::Cancelled) => {
                on_chunk(update("failed", &failed, Some("Stopped".into())));
                return Ok(ChatEnd::Cancelled);
            }
            Err(RunError::Failed(message)) => {
                on_chunk(update("failed", &failed, Some(message.clone())));
                return Err(message);
            }
        };
        let seeds: Vec<u32> = made.iter().map(|picture| picture.seed).collect();
        on_chunk(ChatChunk::Tool(ToolUpdate { id: id.clone(), title: title.clone(), status: "completed", text: Some(last.label(spec)), meta: Some(with_seeds(progress_meta(spec, &request, &last), &seeds)) }));
        // The picture alone: the progress card's last line has the rest.
        on_chunk(ChatChunk::Text(reply(spec, &self.root, &request, &made, note.as_deref(), false)));
        Ok(ChatEnd::Done(Default::default()))
    }
}

/// The `_meta` of a picture's tool call: the progress, and what is drawn.
pub const PROGRESS_META: &str = "thingmaker/imageProgress";

fn progress_meta(model: &ImageModel, request: &ImageRequest, progress: &Progress) -> serde_json::Value {
    let mut value = serde_json::to_value(progress).unwrap_or_default();
    value["model"] = model.name.into();
    value["width"] = request.width.into();
    value["height"] = request.height.into();
    serde_json::json!({ PROGRESS_META: value })
}

fn with_seeds(mut meta: serde_json::Value, seeds: &[u32]) -> serde_json::Value {
    meta[PROGRESS_META]["seeds"] = serde_json::json!(seeds);
    meta
}

/// Runs the image agent over stdin and stdout until stdin closes. The
/// workspace is the folder it was started in.
pub fn run_agent() -> std::io::Result<()> {
    let home = ImageHome::from_env().ok_or_else(|| std::io::Error::other(format!("{HOME_ENV} is not set")))?;
    let root = std::env::current_dir()?;
    let stdin = std::io::stdin();
    super::chat_agent::serve(stdin.lock(), Box::new(std::io::stdout()), std::sync::Arc::new(ImageBackend { home, root }), super::chat_agent::ChatConfig::from_env());
    Ok(())
}

/// Standard base64, padding optional; `None` for anything else.
fn decode_base64(text: &str) -> Option<Vec<u8>> {
    fn value(byte: u8) -> Option<u32> {
        Some(match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return None,
        } as u32)
    }
    let clean: Vec<u8> = text.bytes().filter(|byte| !byte.is_ascii_whitespace() && *byte != b'=').collect();
    let mut out = Vec::with_capacity(clean.len() * 3 / 4);
    for chunk in clean.chunks(4) {
        if chunk.len() == 1 {
            return None;
        }
        let mut bits = 0u32;
        for (index, byte) in chunk.iter().enumerate() {
            bits |= value(*byte)? << (18 - 6 * index as u32);
        }
        out.push((bits >> 16) as u8);
        if chunk.len() > 2 {
            out.push((bits >> 8) as u8);
        }
        if chunk.len() > 3 {
            out.push(bits as u8);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_is_a_description_with_option_lines() {
        let request = parse_request("A red fox in fresh snow, watercolor.\nSize: 1024x768\n- Save as: art/fox.png\nSeed: 42\nCount: 2\nReference: refs/fox.jpg, refs/snow.png").unwrap();
        assert_eq!(request.prompt, "A red fox in fresh snow, watercolor.");
        assert_eq!((request.width, request.height, request.count, request.seed), (1024, 768, 2, Some(42)));
        assert_eq!(request.save_as.as_deref(), Some("art/fox.png"));
        assert_eq!(request.references, ["refs/fox.jpg", "refs/snow.png"]);
    }

    #[test]
    fn sizes_are_rounded_clamped_and_squares_take_one_number() {
        assert_eq!(parse_size("1000 × 700"), Some((1008, 704)));
        assert_eq!(parse_size("512"), Some((512, 512)));
        assert_eq!(parse_size("4096x64"), Some((MAX_SIDE, MIN_SIDE)));
        assert_eq!(parse_size("big"), None);
        let request = parse_request("A cat").unwrap();
        assert_eq!((request.width, request.height, request.count), (DEFAULT_SIDE, DEFAULT_SIDE, 1));
        assert_eq!(parse_request("A cat\nCount: 40").unwrap().count, MAX_COUNT);
    }

    #[test]
    fn ordinary_colons_stay_in_the_description_and_an_empty_one_is_refused() {
        let request = parse_request("Style: flat vector, mood: calm\nA lighthouse").unwrap();
        assert_eq!(request.prompt, "Style: flat vector, mood: calm\nA lighthouse");
        assert!(parse_request("Size: 512x512\n  ").is_err());
        assert!(parse_request("A cat\nSize: huge").is_err());
    }

    #[test]
    fn pictures_stay_inside_the_workspace() {
        let root = Path::new("/w");
        let request = |save_as: &str, count| ImageRequest { prompt: "A Red fox!".into(), width: 512, height: 512, count, seed: None, save_as: Some(save_as.into()), references: Vec::new() };
        assert_eq!(destinations(root, &request("art/fox", 1)).unwrap(), [PathBuf::from("/w/art/fox.png")]);
        assert_eq!(destinations(root, &request("art/fox.jpg", 2)).unwrap(), [PathBuf::from("/w/art/fox-1.jpg"), PathBuf::from("/w/art/fox-2.jpg")]);
        assert!(destinations(root, &request("../fox.png", 1)).is_err());
        assert!(destinations(root, &request(".", 1)).is_err(), "not a sibling of the workspace named after it");
        assert!(destinations(root, &request("", 1)).is_err());
        assert_eq!(destinations(root, &request("./art/fox.png", 1)).unwrap(), [PathBuf::from("/w/./art/fox.png")]);
        assert!(destinations(root, &request("/tmp/fox.png", 1)).is_err());
        let default = destinations(root, &ImageRequest { save_as: None, ..request("", 1) }).unwrap();
        let name = default[0].file_name().unwrap().to_string_lossy().into_owned();
        assert!(default[0].starts_with("/w/output/imagegen") && name.starts_with("a-red-fox-") && name.ends_with(".png"), "{name}");
    }

    #[test]
    fn the_reply_shows_each_picture_inline() {
        let model = model("@image/flux2-klein-4b").unwrap();
        let request = parse_request("A [red] fox").unwrap();
        let made = [Made { path: "/w/output/imagegen/fox.png".into(), width: 1024, height: 1024, seed: 7, seconds: 41.6 }];
        let text = reply(model, Path::new("/w"), &request, &made, None, true);
        assert_eq!(reply(model, Path::new("/w"), &request, &made, None, false), "![A red fox](output/imagegen/fox.png)", "for a person: the picture alone");
        assert_eq!(text, "![A red fox](output/imagegen/fox.png)\n\n`output/imagegen/fox.png` · 1024×1024 · seed 7 · FLUX.2 [klein] 4B · 42 s");
    }

    #[test]
    fn the_list_and_installed_state() {
        assert!(model("z-image-turbo").is_some() && model("@image/flux2-klein-9b").is_some() && model("dall-e").is_none());
        assert!(is_image_model("@image/flux2-klein-4b") && !is_image_model("@chat/qwen3:8b"));
        let dir = tempfile::tempdir().unwrap();
        let home = ImageHome(dir.path().to_path_buf());
        let flux = model("flux2-klein-4b").unwrap();
        assert!(home.installed().is_empty() && home.engine_version().is_none());
        fs::create_dir_all(home.snapshot(flux)).unwrap();
        fs::create_dir_all(home.model_dir(flux).join("blobs")).unwrap();
        fs::write(home.model_dir(flux).join("blobs/small"), [0u8; 10]).unwrap();
        #[cfg(unix)]
        {
            fs::create_dir_all(home.hf_home().join("hub/blobs/ab")).unwrap();
            fs::write(home.hf_home().join("hub/blobs/ab/abc"), [0u8; 100]).unwrap();
            std::os::unix::fs::symlink("../../blobs/ab/abc", home.model_dir(flux).join("blobs/abc")).unwrap();
            assert_eq!(home.bytes_on_disk(flux), 110, "a linked file in the shared store counts");
        }
        assert!(!home.is_installed(flux), "files without the finished marker are a download in progress");
        fs::create_dir_all(home.model_marker(flux).parent().unwrap()).unwrap();
        fs::write(home.model_marker(flux), "{}").unwrap();
        assert_eq!(home.installed(), [flux]);
        home.delete(flux).unwrap();
        assert!(home.installed().is_empty() && home.bytes_on_disk(flux) == 0);
    }

    #[test]
    fn mflux_step_lines_become_progress() {
        assert_eq!(parse_step(" 44%|████▍     | 4/9 [00:20<00:25,  5.01s/it]"), Some((4, 9, Some(25))));
        assert_eq!(parse_step("  0%|          | 0/4 [00:00<?, ?it/s]"), Some((0, 4, None)));
        assert_eq!(parse_step("100%|██████████| 4/4 [1:02:03<00:00,  2.12s/it]"), Some((4, 4, Some(0))));
        assert_eq!(parse_step("INFO: Image saved successfully at: /tmp/a.png"), None);
        assert_eq!(parse_step("Peak MLX memory: 3.10 GB"), None);
        assert_eq!(parse_step(" 50%|█████     | 9/4 [00:01<00:01]"), None, "a count past its total is not a step");

        let z = model("z-image-turbo").unwrap();
        let mut progress = Progress::new(2);
        assert_eq!((progress.fraction(), progress.label(z).as_str()), (None, "Picture 1 of 2 · Loading Z-Image Turbo"), "the first load cannot be measured");
        progress = Progress { stage: Stage::Drawing, step: 3, steps: 9, seconds_left: Some(20), ..progress };
        assert!((progress.fraction().unwrap() - 1.0 / 6.0).abs() < 1e-9, "a third of the first of two pictures");
        assert_eq!(progress.label(z), "Picture 1 of 2 · Step 4 of 9 · about 20 s left", "three finished, the fourth being drawn");
        assert_eq!(Progress { step: 0, seconds_left: None, ..progress }.label(z), "Picture 1 of 2 · Step 1 of 9");
        progress = Progress { picture: 2, stage: Stage::Loading, ..progress };
        assert_eq!(progress.fraction(), Some(0.5));
        let one = Progress { stage: Stage::Saving, step: 9, steps: 9, ..Progress::new(1) };
        assert_eq!((one.fraction(), one.label(z).as_str()), (Some(1.0), "Saving"));
        assert_eq!(Progress { stage: Stage::Done, seconds: 41, ..one }.label(z), "Done in 41 s");
        assert_eq!(serde_json::to_value(Progress { seconds_left: Some(5), ..one }).unwrap(), serde_json::json!({"stage":"saving","picture":1,"pictures":1,"step":9,"steps":9,"secondsLeft":5,"seconds":0}));
    }

    #[test]
    fn a_prompt_that_sets_its_size_keeps_it() {
        assert!(names_size("A hat\nSize: 512") && names_size("- width: 640") && !names_size("A hat sized for a cat"));
    }

    /// With the engine in `THINGMAKER_REAL_IMAGES`: a painted copy is told
    /// from two different pictures, and an edit lands only where it was painted.
    #[test]
    fn a_real_painted_area() {
        let Some(dir) = std::env::var_os("THINGMAKER_REAL_IMAGES") else { return };
        let home = ImageHome(PathBuf::from(dir));
        let work = tempfile::tempdir().unwrap();
        let script = r#"
import sys
from PIL import Image, ImageDraw
w = sys.argv[1]
a = Image.new("RGB", (256, 256), (240, 200, 120)); a.save(w + "/a.png")
b = a.copy(); ImageDraw.Draw(b).ellipse([96, 96, 160, 160], fill=(255, 31, 180)); b.save(w + "/b.png")
Image.new("RGB", (256, 256), (20, 60, 200)).save(w + "/other.png")
Image.new("RGB", (256, 256), (0, 0, 0)).save(w + "/edit.png")
"#;
        let made = Command::new(home.engine_bin("python")).args(["-I", "-c", script]).arg(work.path()).status().unwrap();
        assert!(made.success());
        let at = |name: &str| work.path().join(name);
        let no = AtomicBool::new(false);
        let found = painted(&home, work.path(), &at("a.png"), &at("b.png"), &no).unwrap().expect("a painted copy");
        assert_eq!((found.width, found.height), (256, 256));
        let elsewhere = tempfile::tempdir().unwrap();
        assert!(painted(&home, elsewhere.path(), &at("a.png"), &at("other.png"), &no).unwrap().is_none(), "two different pictures are references");
        paste_inside(&home, &found, &at("edit.png"), &no).unwrap();
        let check = r#"
import sys
from PIL import Image
im = Image.open(sys.argv[1] + "/edit.png").convert("RGB")
print(im.getpixel((128, 128)), im.getpixel((10, 10)))
"#;
        let out = Command::new(home.engine_bin("python")).args(["-I", "-c", check]).arg(work.path()).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "(0, 0, 0) (240, 200, 120)", "the edit inside the paint, the original outside");
    }

    #[test]
    fn fit_against_memory() {
        let small = model("flux2-klein-4b").unwrap();
        let large = model("flux2-klein-9b").unwrap();
        let mac = 17_179_869_184; // 16 GiB
        assert_eq!((fit(small, mac), fit(large, mac), fit(large, 8 * GB)), (Fit::Fits, Fit::Tight, Fit::TooBig));
    }

    #[test]
    fn base64_round_trips() {
        assert_eq!(decode_base64("QUJD").unwrap(), b"ABC");
        assert_eq!(decode_base64("QUI=").unwrap(), b"AB");
        assert_eq!(decode_base64(&crate::attachments::base64(&[0, 255, 7, 9, 200])).unwrap(), [0, 255, 7, 9, 200]);
        assert!(decode_base64("Q").is_none() && decode_base64("@@@@").is_none());
    }

    #[cfg(unix)]
    #[test]
    fn a_link_out_of_the_workspace_is_refused() {
        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(outside.path(), root.path().join("out")).unwrap();
        assert!(make_inside(root.path(), &root.path().join("art/sprites")).is_ok());
        assert!(make_inside(root.path(), &root.path().join("out/art")).unwrap_err().contains("outside the workspace"));
        assert!(!outside.path().join("art").exists(), "nothing is made outside before the check");
        assert!(!is_picture(Path::new("/etc/passwd")) && is_picture(Path::new("a/B.PNG")));
    }

    #[test]
    fn deleting_waits_for_a_picture_being_made() {
        let dir = tempfile::tempdir().unwrap();
        let home = ImageHome(dir.path().to_path_buf());
        let held = fs::OpenOptions::new().create(true).truncate(false).write(true).open(home.lock_file()).unwrap();
        held.lock().unwrap();
        assert!(home.delete(model("flux2-klein-4b").unwrap()).unwrap_err().contains("being made"));
        held.unlock().unwrap();
        assert!(home.delete(model("flux2-klein-4b").unwrap()).is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn run_streams_lines_and_stops_on_cancel() {
        let mut lines = Vec::new();
        let mut command = Command::new("/bin/sh");
        command.args(["-c", "printf 'one\\rtwo\\n'; echo three >&2"]);
        run(command, &AtomicBool::new(false), Duration::from_secs(10), &mut |line| lines.push(line.to_string())).unwrap();
        lines.sort();
        assert_eq!(lines, ["one", "three", "two"]);
        // A progress frame arrives when it is written, not when the next one does.
        let started = Instant::now();
        let mut frame_at = None;
        let mut bar = Command::new("/bin/sh");
        bar.args(["-c", "printf '\\r 25%%|##  | 1/4 [00:01<00:03,  1.00s/it]'; sleep 2; printf '\\n'"]);
        run(bar, &AtomicBool::new(false), Duration::from_secs(10), &mut |line| {
            if parse_step(line) == Some((1, 4, Some(3))) {
                frame_at.get_or_insert(started.elapsed());
            }
        })
        .unwrap();
        assert!(frame_at.expect("the frame was read") < Duration::from_millis(1500), "{frame_at:?}");
        let mut failing = Command::new("/bin/sh");
        failing.args(["-c", "echo nope >&2; exit 3"]);
        assert_eq!(run(failing, &AtomicBool::new(false), Duration::from_secs(10), &mut |_| {}), Err(RunError::Failed("nope".into())));
        let mut slow = Command::new("/bin/sleep");
        slow.arg("30");
        let started = Instant::now();
        assert_eq!(run(slow, &AtomicBool::new(true), Duration::from_secs(60), &mut |_| {}), Err(RunError::Cancelled));
        assert!(started.elapsed() < Duration::from_secs(5));
        // What it started is stopped too.
        let marker = tempfile::tempdir().unwrap();
        let file = marker.path().join("grandchild");
        let mut parent = Command::new("/bin/sh");
        parent.args(["-c", &format!("(sleep 2; touch '{}') & sleep 30", file.display())]);
        let cancel = std::sync::Arc::new(AtomicBool::new(false));
        let flag = std::sync::Arc::clone(&cancel);
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(500));
            flag.store(true, Ordering::Relaxed);
        });
        assert_eq!(run(parent, &cancel, Duration::from_secs(60), &mut |_| {}), Err(RunError::Cancelled));
        std::thread::sleep(Duration::from_secs(3));
        assert!(!file.exists(), "the child's own child was stopped");
    }

    /// Against a real image folder, when `THINGMAKER_REAL_IMAGES` names one:
    /// installs the engine and downloads the model if missing (both reach
    /// the internet), then makes a picture offline. The model is FLUX.2
    /// [klein] 4B, or the one `THINGMAKER_REAL_IMAGE_MODEL` names.
    #[test]
    fn a_real_picture() {
        let Some(dir) = std::env::var_os("THINGMAKER_REAL_IMAGES") else { return };
        let home = ImageHome(PathBuf::from(dir));
        if home.engine_version().is_none() {
            let started = Instant::now();
            let user = std::env::var_os("HOME").map(PathBuf::from);
            let version = install_engine(&home, user.as_deref(), &AtomicBool::new(false), &mut |event| eprintln!("{event:?}")).unwrap();
            eprintln!("engine {version} in {:?}", started.elapsed());
        }
        let wanted = std::env::var("THINGMAKER_REAL_IMAGE_MODEL").unwrap_or_else(|_| "flux2-klein-4b".into());
        let model = self::model(&wanted).expect("a model of the list");
        if !home.is_installed(model) {
            let started = Instant::now();
            download(&home, model, &AtomicBool::new(false), &mut |done, total| eprintln!("{done}/{total}")).unwrap();
            eprintln!("downloaded in {:?}", started.elapsed());
        }
        let root = tempfile::tempdir().unwrap();
        let request = parse_request("A small red cube on a white table, studio light\nSize: 512\nSave as: cube.png\nSeed: 1").unwrap();
        let made = generate(&home, model, root.path(), &request, &AtomicBool::new(false), &mut |progress| eprintln!("{progress:?}")).unwrap();
        eprintln!("{}", reply(model, root.path(), &request, &made, None, true));
        let bytes = fs::read(root.path().join("cube.png")).unwrap();
        assert!(bytes.starts_with(b"\x89PNG"));
    }
}
