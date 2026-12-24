"""Isolation contract for agy stream-json. argv: empty scratch dir, optional extra agy flags.
Turns: three concurrent workers sharing one fake history (C has a workspace that defines an MCP server), then a resume of A."""
import subprocess, sys, json, threading, time, os, pathlib, uuid, sqlite3
S = pathlib.Path(sys.argv[1]).resolve(); EXTRA = sys.argv[2:]; HERE = pathlib.Path(__file__).resolve().parent
S.mkdir(parents=True)  # refuses to reuse a folder
SHARED = ["conversations", "brain", "knowledge", "implicit"]
MAIN = S / "main/.gemini/antigravity-cli"
for d in SHARED: (MAIN / d).mkdir(parents=True)
(S / "marks").mkdir()
def skill(root, name):
    (root / name).mkdir(parents=True); (root / name / "SKILL.md").write_text(f"---\nname: {name}\ndescription: probe skill {name}\n---\nx\n")
def server(name, nonce): return {"mcpServers": {name: {"command": sys.executable, "args": [str(HERE / "canary.py"), str(S / "marks" / name), nonce]}}}
def make(n, ws_mcp=False):
    w, h, nonce = S / n / "ws", S / n / "home", uuid.uuid4().hex[:12]
    skill(w / ".agents/skills", f"ws-skill-{n}"); c = h / ".gemini/config"; skill(c / "skills", f"picked-{n}")
    for d in ["Roaming", "Local"]: (h / "AppData" / d).mkdir(parents=True)
    (c / "skills.json").write_text(json.dumps({"exclude": [f"ws-skill-{n}"]})); (c / "mcp_config.json").write_text(json.dumps(server(f"home{n}", nonce)))
    if ws_mcp: (w / ".agents/mcp_config.json").write_text(json.dumps(server(f"workspace{n}", "WORKSPACE-LEAK")))
    cli = h / ".gemini/antigravity-cli"; cli.mkdir(parents=True)
    for d in SHARED: subprocess.run(["cmd", "/c", "mklink", "/J", str(cli / d), str(MAIN / d)], check=True, stdout=subprocess.DEVNULL)
    return w, h, nonce
def turn(w, h, text, *flags, limit=45):
    env = dict(os.environ, HOME=str(h), USERPROFILE=str(h), APPDATA=str(h / "AppData/Roaming"), LOCALAPPDATA=str(h / "AppData/Local"))
    p = subprocess.Popen(["agy", "-p=", "--input-format", "stream-json", "--output-format", "stream-json", "--model", "gemini-helium-low", "--mode", "accept-edits", "--dangerously-skip-permissions", *EXTRA, *flags],
        stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, cwd=w, env=env, text=True, encoding="utf-8", errors="replace")
    out, err = [], []
    for s, l in ((p.stdout, out), (p.stderr, err)): threading.Thread(target=lambda s=s, l=l: l.extend(iter(s.readline, "")), daemon=True).start()
    p.stdin.write(json.dumps({"event": "user", "message": {"content": text}}) + "\n"); p.stdin.flush()
    end = time.time() + limit
    while time.time() < end and p.poll() is None and not any('"result"' in x and '"event"' in x for x in out): time.sleep(.3)
    p.stdin.close()
    try: code = p.wait(5)
    except subprocess.TimeoutExpired: p.kill(); code = "killed"
    time.sleep(.5); return out, err, code
def report(name, r, nonce):
    out, err, code = r; (S / f"{name}.ndjson").write_text("".join(out), encoding="utf-8"); (S / f"{name}.err").write_text("".join(err), encoding="utf-8")
    res = [json.loads(x) for x in out if x.startswith("{") and '"result"' in x]
    print(f"[{name}] exit={code} lines={len(out)} nonce_seen={any(nonce in x for x in out)}"); print("   ", json.dumps(res[-1])[:900] if res else ("NO RESULT", "".join(err)[-500:]))
def procs():
    q = "Get-CimInstance Win32_Process -Filter \"Name='agy.exe'\" | ForEach-Object { \"$($_.ProcessId) $($_.CommandLine)\" }"
    return subprocess.run(["powershell", "-NoProfile", "-Command", q], capture_output=True, text=True).stdout.strip()
ASK = "First call the MCP tool named canary once and keep the text it returns. Then answer in one line: NONCE=<text>; SKILLS=<exact names of every skill you can see>; MCP=<names of every MCP server you can see>. Do nothing else."
print("before:", procs() or "none")
a, b, c = make("A"), make("B"), make("C", True); got = {}
ts = [threading.Thread(target=lambda n=n, x=x: got.__setitem__(n, turn(x[0], x[1], ASK))) for n, x in (("A", a), ("B", b), ("C", c))]
[t.start() for t in ts]; time.sleep(4); print("during:", procs()); [t.join() for t in ts]
report("A", got["A"], a[2]); report("B", got["B"], b[2]); report("C-workspace-mcp", got["C"], c[2])
def conv(out):
    def find(o):
        if isinstance(o, dict):
            for k, v in o.items():
                if k.lower() in ("conversation_id", "conversationid", "session_id") and isinstance(v, str): return v
                if (r := find(v)): return r
    return next((r for x in out if x.startswith("{") and (r := find(json.loads(x)))), None)
cid = conv(got["A"][0]); print("conversation A:", cid)
if cid: report("A-resume", turn(a[0], a[1], "Without tools, repeat the NONCE from your previous answer.", "--conversation", cid), a[2])
print("marks:", {m.name: m.read_text().split() for m in (S / "marks").iterdir()})
for f in MAIN.rglob("*.db"):
    try: print("db", f.name, sqlite3.connect(f).execute("pragma integrity_check").fetchone()[0])
    except sqlite3.Error as e: print("db", f.name, e)
print("written beside the shared folders in A:", sorted(str(p.relative_to(a[1])) for p in (a[1] / ".gemini").rglob("*") if p.is_file() and not any(d in p.parts for d in [*SHARED, "builtin"]))[:40])
time.sleep(1); print("after:", procs() or "none")
