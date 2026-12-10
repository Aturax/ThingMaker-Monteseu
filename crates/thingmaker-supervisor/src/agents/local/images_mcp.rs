//! The Local images connection: an MCP server any agent session can use to
//! make pictures with the image models installed on this computer.
//!
//! ThingMaker attaches it to a session as a stdio server, this executable
//! started with [`MCP_ARG`], once image generation is set up (see
//! `commands/local_images.rs` in the desktop). It has one tool,
//! `generate_image`, which runs [`images::generate`]: offline, sandboxed, one
//! picture at a time on the computer, saved in the session's workspace.

use std::{
    collections::HashMap,
    io::{BufRead, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
};

use serde_json::{json, Value};

use super::images::{self, ImageHome, ImageRequest, RunError};

/// The argument that starts this executable as the Local images server.
pub const MCP_ARG: &str = "--thingmaker-local-images-mcp";
/// The workspace pictures are saved in.
pub const ROOT_ENV: &str = "THINGMAKER_IMAGES_ROOT";
/// The server's name in a session, and so in its tools' names.
pub const SERVER_NAME: &str = "local-images";
const TOOL: &str = "generate_image";
const PROTOCOL: &str = "2025-06-18";
/// Longest one call may take, waiting for another picture included: inside
/// the agents' own limits on a tool call (30 minutes for Claude Code and
/// Codex in ThingMaker).
const CALL_BUDGET: std::time::Duration = std::time::Duration::from_secs(25 * 60);

/// The `mcpServers` entry that starts the server for a session in `root`.
pub fn server_entry(program: &Path, home: &ImageHome, root: &Path) -> Value {
    json!({
        "name": SERVER_NAME,
        "command": program.to_string_lossy(),
        "args": [MCP_ARG],
        "env": [
            { "name": images::HOME_ENV, "value": home.path().to_string_lossy() },
            { "name": ROOT_ENV, "value": root.to_string_lossy() }
        ]
    })
}

/// What the agent is told about the connection, beside its tool: the
/// server's own instructions, which hold for any session.
pub const GUIDANCE: &str = "\nlocal-images generate_image makes pictures on this computer with the person's local image models: free, offline and private, but slower and plainer than a cloud image model. Use it when the person asks for a local picture, or when no other image generation is at hand. Describe the whole picture in the prompt each time; it saves PNGs in the workspace and returns their paths.";

/// Which image generation a session reaches for first, so a cloud one the
/// person already has wins and local pictures are made on request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImagePreference {
    /// Nothing else at hand: local-images is the way to make pictures.
    Local,
    /// The agent has its own image generation (Codex's): that comes first.
    OwnTool,
    /// The session leads a team: a Codex (GPT) worker comes first.
    Team,
}

/// The session's instructions about the connection, for its preference.
pub fn guidance(preference: ImagePreference) -> String {
    let rule = match preference {
        ImagePreference::Local => "",
        ImagePreference::OwnTool => " Your own image generation comes first: use local-images only when the person asks for a local (offline, private or free) picture, or when your own image generation is unavailable or its limit is spent.",
        ImagePreference::Team => " When a task needs a picture, check list_workers first: if a Codex (GPT) worker is on the team, delegate the picture to it (capability `image`). Use local-images or a Local Artist only when the person asks for a local (offline, private or free) picture, or when no such worker is on the team or able to take it.",
    };
    format!("{GUIDANCE}{rule}")
}

type Out = Arc<Mutex<Box<dyn Write + Send>>>;

struct Server {
    home: ImageHome,
    root: PathBuf,
    out: Out,
    /// Calls running now, by request id, so a cancellation can stop one.
    running: Mutex<HashMap<String, Arc<AtomicBool>>>,
}

/// Runs the server over stdin and stdout until stdin closes.
pub fn run_server() -> std::io::Result<()> {
    let home = ImageHome::from_env().ok_or_else(|| std::io::Error::other(format!("{} is not set", images::HOME_ENV)))?;
    let root = std::env::var_os(ROOT_ENV).map(PathBuf::from).map_or_else(std::env::current_dir, Ok)?;
    let stdin = std::io::stdin();
    serve(stdin.lock(), Box::new(std::io::stdout()), home, root);
    Ok(())
}

/// Serves MCP on `input`/`output` until `input` ends. Each tool call runs on
/// its own thread, so a cancellation can arrive while a picture is made.
pub fn serve(input: impl BufRead, output: Box<dyn Write + Send>, home: ImageHome, root: PathBuf) {
    let server = Arc::new(Server { home, root, out: Arc::new(Mutex::new(output)), running: Mutex::new(HashMap::new()) });
    let mut calls = Vec::new();
    for line in input.lines() {
        let Ok(line) = line else { break };
        let Ok(message) = serde_json::from_str::<Value>(&line) else { continue };
        let Some(method) = message.get("method").and_then(Value::as_str).map(str::to_string) else { continue };
        let id = message.get("id").cloned();
        let params = message.get("params").cloned().unwrap_or(Value::Null);
        if method == "tools/call" {
            // Registered before it starts, so a cancellation that follows at
            // once still finds it.
            let cancel = Arc::new(AtomicBool::new(false));
            server.running.lock().unwrap().insert(id.as_ref().map(Value::to_string).unwrap_or_default(), Arc::clone(&cancel));
            let server = Arc::clone(&server);
            calls.push(std::thread::spawn(move || server.call(id, &params, &cancel)));
            continue;
        }
        server.handle(&method, id, &params);
    }
    // The agent is gone: nobody waits for what is still being made.
    for cancel in server.running.lock().unwrap().values() {
        cancel.store(true, Ordering::Relaxed);
    }
    for call in calls {
        let _ = call.join();
    }
}

impl Server {
    fn send(&self, message: Value) {
        if let Ok(mut out) = self.out.lock() {
            let _ = writeln!(out, "{message}");
            let _ = out.flush();
        }
    }

    fn reply(&self, id: Option<Value>, result: Value) {
        if let Some(id) = id {
            self.send(json!({ "jsonrpc": "2.0", "id": id, "result": result }));
        }
    }

    fn handle(&self, method: &str, id: Option<Value>, params: &Value) {
        match method {
            "initialize" => {
                let asked = params.get("protocolVersion").and_then(Value::as_str).unwrap_or(PROTOCOL);
                self.reply(
                    id,
                    json!({
                        "protocolVersion": asked,
                        "capabilities": { "tools": {} },
                        "serverInfo": { "name": SERVER_NAME, "title": "Local images", "version": env!("CARGO_PKG_VERSION") },
                        "instructions": GUIDANCE.trim()
                    }),
                );
            }
            "ping" => self.reply(id, json!({})),
            "tools/list" => self.reply(id, json!({ "tools": [self.tool()] })),
            "notifications/cancelled" => {
                let request = params.get("requestId").map(Value::to_string).unwrap_or_default();
                if let Some(cancel) = self.running.lock().unwrap().get(&request) {
                    cancel.store(true, Ordering::Relaxed);
                }
            }
            _ if method.starts_with("notifications/") => {}
            _ => {
                if let Some(id) = id {
                    self.send(json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32601, "message": format!("local-images has no {method}") } }));
                }
            }
        }
    }

    /// The tool, described with the models installed now.
    fn tool(&self) -> Value {
        let installed = self.home.installed();
        let models: Vec<&str> = installed.iter().map(|model| model.id).collect();
        let listed = installed
            .iter()
            .map(|model| format!("{} ({}{}{})", model.id, model.name, if model.references { ", takes references" } else { "" }, if model.commercial { "" } else { ", non-commercial" }))
            .collect::<Vec<_>>()
            .join("; ");
        let mut model = json!({ "type": "string", "description": "Which installed model; the first by default." });
        if !models.is_empty() {
            model["enum"] = json!(models);
        }
        json!({
            "name": TOOL,
            "title": "Make a picture on this computer",
            "description": format!(
                "Makes pictures from a text description with an image model on this computer: free, offline and private. About a minute per 1024×1024 picture; one picture at a time on the computer. Saves PNGs in the workspace ({} unless save_as is given) and returns their paths and a Markdown line that shows the picture. Installed models: {}.",
                images::OUTPUT_DIR,
                if listed.is_empty() { "none yet".to_string() } else { listed }
            ),
            "inputSchema": {
                "type": "object",
                "properties": {
                    "prompt": { "type": "string", "description": "The whole picture: subject, style, colours, composition, lighting. Each call is a new picture; describe it in full." },
                    "width": { "type": "integer", "minimum": images::MIN_SIDE, "maximum": images::MAX_SIDE, "default": images::DEFAULT_SIDE, "description": "Pixels, rounded to 16." },
                    "height": { "type": "integer", "minimum": images::MIN_SIDE, "maximum": images::MAX_SIDE, "default": images::DEFAULT_SIDE, "description": "Pixels, rounded to 16." },
                    "count": { "type": "integer", "minimum": 1, "maximum": images::MAX_COUNT, "default": 1, "description": "How many variations." },
                    "seed": { "type": "integer", "minimum": 0, "maximum": u32::MAX, "description": "For a repeatable result." },
                    "save_as": { "type": "string", "description": "Workspace-relative file, like art/hero.png. Several pictures get -1, -2… added." },
                    "references": { "type": "array", "items": { "type": "string" }, "description": "Pictures in the workspace to start from (edits), workspace-relative; only models that take references." },
                    "model": model
                },
                "required": ["prompt"],
                "additionalProperties": false
            },
            // A file already at save_as is replaced.
            "annotations": { "readOnlyHint": false, "destructiveHint": true, "idempotentHint": false, "openWorldHint": false }
        })
    }

    fn call(&self, id: Option<Value>, params: &Value, cancel: &Arc<AtomicBool>) {
        let key = id.as_ref().map(Value::to_string).unwrap_or_default();
        // Past its budget a call stops, with time left to say so.
        let finished = Arc::new(AtomicBool::new(false));
        let (budget_cancel, budget_done) = (Arc::clone(cancel), Arc::clone(&finished));
        let over = Arc::new(AtomicBool::new(false));
        let over_flag = Arc::clone(&over);
        std::thread::spawn(move || {
            let started = std::time::Instant::now();
            while !budget_done.load(Ordering::Relaxed) {
                if started.elapsed() >= CALL_BUDGET {
                    over_flag.store(true, Ordering::Relaxed);
                    budget_cancel.store(true, Ordering::Relaxed);
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(500));
            }
        });
        // Progress in hundredths of the whole request with the stage in
        // words, what a client that shows tool progress draws. Each value is
        // higher than the last, as MCP requires, and 100 means saved.
        let token = params.get("_meta").and_then(|meta| meta.get("progressToken")).cloned();
        let mut sent: Option<u64> = None;
        let outcome = self.generate(params, cancel, &mut |progress, model| {
            let Some(token) = &token else { return };
            let done = progress_value(progress);
            if sent.is_some_and(|last| done <= last) {
                return;
            }
            self.send(json!({ "jsonrpc": "2.0", "method": "notifications/progress", "params": { "progressToken": token, "progress": done, "total": 100, "message": progress.label(model) } }));
            sent = Some(done);
        });
        finished.store(true, Ordering::Relaxed);
        self.running.lock().unwrap().remove(&key);
        let outcome = outcome.map_err(|message| if over.load(Ordering::Relaxed) { format!("Stopped after {} minutes. Ask for fewer or smaller pictures.", CALL_BUDGET.as_secs() / 60) } else { message });
        let result = match outcome {
            Ok(text) => json!({ "content": [{ "type": "text", "text": text }], "isError": false }),
            Err(message) => json!({ "content": [{ "type": "text", "text": message }], "isError": true }),
        };
        self.reply(id, result);
    }

    fn generate(&self, params: &Value, cancel: &AtomicBool, on_progress: &mut dyn FnMut(&images::Progress, &images::ImageModel)) -> Result<String, String> {
        let name = params.get("name").and_then(Value::as_str).unwrap_or_default();
        if name != TOOL {
            return Err(format!("local-images has no tool {name}"));
        }
        let args = params.get("arguments").cloned().unwrap_or(Value::Null);
        let (model, request) = request(&self.home, &args)?;
        on_progress(&images::Progress::new(request.count), model);
        match images::generate(&self.home, model, &self.root, &request, cancel, &mut |progress| on_progress(progress, model)) {
            Ok(made) => Ok(images::reply(model, &self.root, &request, &made, None, true)),
            Err(RunError::Cancelled) => Err("Stopped before the picture was finished.".into()),
            Err(RunError::Failed(message)) => Err(message),
        }
    }
}

/// A request's progress in hundredths: 0 until it can be measured, at most
/// 99 until the pictures are saved, 100 once they are.
fn progress_value(progress: &images::Progress) -> u64 {
    if progress.stage == images::Stage::Done {
        return 100;
    }
    progress.fraction().map_or(0, |fraction| ((fraction * 100.0).floor() as u64).min(99))
}

/// A tool call's arguments as a request, and the model it runs on.
fn request(home: &ImageHome, args: &Value) -> Result<(&'static images::ImageModel, ImageRequest), String> {
    images::readiness(home)?;
    parse(&home.installed(), args)
}

/// The arguments against the models installed.
fn parse(installed: &[&'static images::ImageModel], args: &Value) -> Result<(&'static images::ImageModel, ImageRequest), String> {
    let prompt = args.get("prompt").and_then(Value::as_str).map(str::trim).unwrap_or_default();
    if prompt.is_empty() {
        return Err("Describe the picture to make in prompt: what it shows, its style and colours.".into());
    }
    let number = |key: &str| args.get(key).and_then(Value::as_u64);
    let side = |key: &str| number(key).map(|pixels| images::side(u32::try_from(pixels).unwrap_or(u32::MAX))).unwrap_or(images::DEFAULT_SIDE);
    let model = match args.get("model").and_then(Value::as_str).map(str::trim).filter(|id| !id.is_empty()) {
        Some(id) => installed.iter().copied().find(|model| model.id == id.strip_prefix(images::PREFIX).unwrap_or(id)).ok_or_else(|| {
            format!("{id} is not installed here. Installed: {}.", installed.iter().map(|model| model.id).collect::<Vec<_>>().join(", "))
        })?,
        None => installed.first().copied().ok_or("No image model is installed here.")?,
    };
    let seed = match number("seed") {
        Some(seed) => Some(u32::try_from(seed).map_err(|_| "seed must be at most 4294967295.")?),
        None => None,
    };
    let references: Vec<String> = args.get("references").and_then(Value::as_array).map(|list| list.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default();
    // The workspace's own pictures only: an agent names other files with its own tools.
    if let Some(outside) = references.iter().find(|path| Path::new(path).is_absolute()) {
        return Err(format!("references are workspace-relative paths; {outside} is not."));
    }
    let request = ImageRequest {
        prompt: prompt.to_string(),
        width: side("width"),
        height: side("height"),
        count: number("count").map_or(1, |count| count.clamp(1, u64::from(images::MAX_COUNT)) as u32),
        seed,
        save_as: args.get("save_as").and_then(Value::as_str).map(str::trim).filter(|path| !path.is_empty()).map(str::to_string),
        references,
    };
    Ok((model, request))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[derive(Clone, Default)]
    struct Sink(Arc<Mutex<Vec<u8>>>);

    impl Write for Sink {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn run(home: &ImageHome, root: &Path, lines: &[Value]) -> Vec<Value> {
        let input = lines.iter().map(Value::to_string).collect::<Vec<_>>().join("\n");
        let sink = Sink::default();
        serve(Cursor::new(input), Box::new(sink.clone()), home.clone(), root.to_path_buf());
        let bytes = sink.0.lock().unwrap().clone();
        String::from_utf8(bytes).unwrap().lines().map(|line| serde_json::from_str(line).unwrap()).collect()
    }

    /// Input that stays open, as an agent's does, until `until` has been
    /// written to the sink.
    struct HoldOpen {
        bytes: Cursor<Vec<u8>>,
        sink: Sink,
        until: String,
    }

    impl std::io::Read for HoldOpen {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let count = self.bytes.read(buf)?;
            if count > 0 {
                return Ok(count);
            }
            while !String::from_utf8_lossy(&self.sink.0.lock().unwrap()).contains(&self.until) {
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            Ok(0)
        }
    }

    fn result(out: &[Value], id: u64) -> &Value {
        out.iter().find(|message| message.get("id") == Some(&json!(id))).unwrap()
    }

    #[test]
    fn it_introduces_one_tool_and_says_when_image_generation_is_not_set_up() {
        let dir = tempfile::tempdir().unwrap();
        let home = ImageHome(dir.path().to_path_buf());
        let out = run(&home, dir.path(), &[
            json!({"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"t","version":"1"}}}),
            json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
            json!({"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}),
            json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"generate_image","arguments":{"prompt":"A red fox"}}}),
            json!({"jsonrpc":"2.0","id":3,"method":"resources/list","params":{}}),
        ]);
        assert_eq!(result(&out, 0)["result"]["protocolVersion"], json!("2025-03-26"), "the client's version is kept");
        assert_eq!(result(&out, 0)["result"]["serverInfo"]["name"], json!("local-images"));
        let tools = result(&out, 1)["result"]["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0]["name"], json!("generate_image"));
        assert_eq!(tools[0]["inputSchema"]["required"], json!(["prompt"]));
        assert!(tools[0]["description"].as_str().unwrap().contains("none yet"));
        let call = &result(&out, 2)["result"];
        assert_eq!(call["isError"], json!(true));
        let said = call["content"][0]["text"].as_str().unwrap();
        assert!(said.contains("Local Image Generation") || said.contains("Apple silicon"), "{said}");
        assert!(result(&out, 3).get("error").is_some());
        assert_eq!(out.len(), 4, "a notification gets no reply");
    }

    /// A folder that looks set up: the engine marker and a model's files.
    fn ready_home(dir: &Path) -> ImageHome {
        let home = ImageHome(dir.to_path_buf());
        std::fs::create_dir_all(dir.join("engine/bin")).unwrap();
        std::fs::write(dir.join("engine/bin/python"), "").unwrap();
        std::fs::write(dir.join("engine/thingmaker-engine.json"), r#"{"mflux":"0.24.0"}"#).unwrap();
        let flux = images::model("flux2-klein-4b").unwrap();
        std::fs::create_dir_all(dir.join(format!("hf/hub/models--{}/snapshots/{}", flux.repo.replace('/', "--"), flux.revision))).unwrap();
        std::fs::create_dir_all(dir.join("models")).unwrap();
        std::fs::write(dir.join("models/flux2-klein-4b.json"), "{}").unwrap();
        home
    }

    #[test]
    fn arguments_become_a_request_on_an_installed_model() {
        let flux = [images::model("flux2-klein-4b").unwrap()];
        let (model, request) = parse(&flux, &json!({"prompt":" A knight sprite ","width":500,"height":9000,"count":9,"seed":7,"save_as":"art/knight.png","references":["refs/a.png"]})).unwrap();
        assert_eq!(model.id, "flux2-klein-4b");
        assert_eq!(request, ImageRequest { prompt: "A knight sprite".into(), width: 496, height: images::MAX_SIDE, count: images::MAX_COUNT, seed: Some(7), save_as: Some("art/knight.png".into()), references: vec!["refs/a.png".into()] });
        let (_, plain) = parse(&flux, &json!({"prompt":"A cat"})).unwrap();
        assert_eq!((plain.width, plain.height, plain.count, plain.seed, plain.save_as), (images::DEFAULT_SIDE, images::DEFAULT_SIDE, 1, None, None));
        assert!(parse(&flux, &json!({"prompt":"A cat","model":"z-image-turbo"})).unwrap_err().contains("not installed"));
        assert!(parse(&flux, &json!({"prompt":"  "})).is_err());
        assert!(parse(&flux, &json!({"prompt":"A cat","seed":5_000_000_000u64})).is_err());
        assert!(parse(&flux, &json!({"prompt":"A cat","references":["/etc/hosts.png"]})).unwrap_err().contains("workspace-relative"));
        assert!(parse(&[], &json!({"prompt":"A cat"})).is_err());

        // The tool lists what is installed, where pictures can be made.
        if images::unsupported_reason().is_some() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let home = ready_home(dir.path());
        let tools = run(&home, dir.path(), &[json!({"jsonrpc":"2.0","id":1,"method":"tools/list"})]);
        let tool = &result(&tools, 1)["result"]["tools"][0];
        assert_eq!(tool["inputSchema"]["properties"]["model"]["enum"], json!(["flux2-klein-4b"]));
        assert!(tool["description"].as_str().unwrap().contains("flux2-klein-4b (FLUX.2 [klein] 4B, takes references)"));
    }

    #[test]
    fn a_call_is_stopped_when_the_agent_goes_away_or_cancels_it() {
        // Not set up, so each call ends at once; what matters is that the
        // cancellation finds the call and that every call is answered.
        let dir = tempfile::tempdir().unwrap();
        let home = ImageHome(dir.path().to_path_buf());
        let out = run(&home, dir.path(), &[
            json!({"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"generate_image","arguments":{"prompt":"A cat"}}}),
            json!({"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":7}}),
            json!({"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"generate_image","arguments":{"prompt":"A dog"}}}),
        ]);
        assert_eq!(result(&out, 7)["result"]["isError"], json!(true));
        assert_eq!(result(&out, 8)["result"]["isError"], json!(true));
    }

    #[test]
    fn progress_climbs_and_reaches_100_only_once_saved() {
        use images::{Progress, Stage};
        let one = Progress::new(1);
        let values: Vec<u64> = [
            one,
            Progress { stage: Stage::Drawing, step: 0, steps: 4, ..one },
            Progress { stage: Stage::Drawing, step: 2, steps: 4, ..one },
            Progress { stage: Stage::Saving, step: 4, steps: 4, ..one },
            Progress { stage: Stage::Done, step: 4, steps: 4, ..one },
        ]
        .iter()
        .map(progress_value)
        .collect();
        assert_eq!(values, [0, 0, 50, 99, 100]);
        assert_eq!(progress_value(&Progress { stage: Stage::Failed, ..one }), 0);
    }

    #[test]
    fn the_entry_starts_this_server_for_the_workspace() {
        let entry = server_entry(Path::new("/Applications/ThingMaker.app/Contents/MacOS/thingmaker-desktop"), &ImageHome("/data/images".into()), Path::new("/w"));
        assert_eq!(entry["name"], json!("local-images"));
        assert_eq!(entry["args"], json!([MCP_ARG]));
        assert_eq!(entry["env"][0], json!({"name": images::HOME_ENV, "value": "/data/images"}));
        assert_eq!(entry["env"][1], json!({"name": ROOT_ENV, "value": "/w"}));
    }

    /// Against a real image folder, when `THINGMAKER_REAL_IMAGES` names one
    /// with the engine and a model installed.
    #[test]
    fn a_real_call() {
        let Some(dir) = std::env::var_os("THINGMAKER_REAL_IMAGES") else { return };
        let home = ImageHome(PathBuf::from(dir));
        let root = tempfile::tempdir().unwrap();
        let call = json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"generate_image","arguments":{"prompt":"A blue teapot, studio photo","width":512,"height":512,"save_as":"teapot.png","seed":3},"_meta":{"progressToken":"p1"}}});
        let sink = Sink::default();
        let input = HoldOpen { bytes: Cursor::new(format!("{call}\n").into_bytes()), sink: sink.clone(), until: "\"id\":5".into() };
        serve(std::io::BufReader::new(input), Box::new(sink.clone()), home.clone(), root.path().to_path_buf());
        let out: Vec<Value> = String::from_utf8(sink.0.lock().unwrap().clone()).unwrap().lines().map(|line| serde_json::from_str(line).unwrap()).collect();
        let call = &result(&out, 5)["result"];
        eprintln!("{call}");
        assert_eq!(call["isError"], json!(false));
        assert!(call["content"][0]["text"].as_str().unwrap().starts_with("![A blue teapot, studio photo](teapot.png)"));
        let sent: Vec<u64> = out.iter().filter(|message| message["method"] == json!("notifications/progress")).map(|message| message["params"]["progress"].as_u64().unwrap()).collect();
        assert!(sent.windows(2).all(|pair| pair[0] < pair[1]) && sent.last() == Some(&100), "{sent:?}");
        assert!(std::fs::read(root.path().join("teapot.png")).unwrap().starts_with(b"\x89PNG"));
    }
}
