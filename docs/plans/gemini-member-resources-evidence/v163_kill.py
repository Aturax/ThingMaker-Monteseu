"""Kills one of two workers mid-turn on a shared fake history, then resumes the killed one. argv: folder left by v163_contract.py"""
import subprocess, sys, json, threading, time, os, pathlib, sqlite3
S = pathlib.Path(sys.argv[1]).resolve(); MAIN = S / "main/.gemini/antigravity-cli"
def start(n, text, *flags):
    h = S / n / "home"; env = dict(os.environ, HOME=str(h), USERPROFILE=str(h), APPDATA=str(h / "AppData/Roaming"), LOCALAPPDATA=str(h / "AppData/Local"))
    p = subprocess.Popen(["agy", "-p=", "--input-format", "stream-json", "--output-format", "stream-json", "--model", "gemini-helium-low", "--mode", "accept-edits", *flags], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, cwd=S / n / "ws", env=env, text=True, encoding="utf-8", errors="replace")
    out = []; threading.Thread(target=lambda: out.extend(iter(p.stdout.readline, "")), daemon=True).start()
    p.stdin.write(json.dumps({"event": "user", "message": {"content": text}}) + "\n"); p.stdin.flush(); return p, out
def wait(p, out, limit=40):
    end = time.time() + limit
    while time.time() < end and p.poll() is None and not any('"result"' in x for x in out): time.sleep(.2)
    p.stdin.close()
    try: p.wait(5)
    except subprocess.TimeoutExpired: p.kill()
    r = [json.loads(x)["result"] for x in out if '"result"' in x]; return (r[-1]["status"], r[-1]["response"][:120]) if r else "NO RESULT"
before = {f.name for f in MAIN.rglob("*.db")}
a, ao = start("A", "Without tools, write the numbers one to three hundred in words, one per line. The codeword is HERON.")
b, bo = start("B", "Without tools, answer only: OK")
end = time.time() + 25
while time.time() < end and len(ao) < 4 and a.poll() is None: time.sleep(.05)
print("lines from A at kill:", len(ao), "already finished:", any('"result"' in x for x in ao)); a.kill(); a.wait()
print("B:", wait(b, bo)); cid = next((v for x in ao for v in [json.loads(x).get("conversation_id") or json.loads(x).get("init", {}).get("conversation_id")] if v), None)
print("killed conversation:", cid, "new dbs:", len({f.name for f in MAIN.rglob("*.db")} - before))
if cid: print("resume:", wait(*start("A", "Without tools: which codeword did I give you? One word.", "--conversation", cid)))
print({f.name[:8]: sqlite3.connect(f).execute("pragma integrity_check").fetchone()[0] for f in MAIN.rglob("*.db")})
