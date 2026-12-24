import subprocess, sys, json, threading, time, os, shutil
S = sys.argv[1]; PY = sys.executable.replace("\\","/")
M = S+"/m"; shutil.rmtree(M, ignore_errors=True)
for d in ["gdA/config","gdB","ws/.agents","marks"]: os.makedirs(f"{M}/{d}")
def cfg(name, mark): return {"mcpServers":{name:{"command":PY,"args":[f"{S}/probe/sentinel.py",f"{M}/marks/{mark}"]}}}
json.dump(cfg("gl-sentinel","global"), open(f"{M}/gdA/config/mcp_config.json","w"))
json.dump(cfg("ws-sentinel","workspace"), open(f"{M}/ws/.agents/mcp_config.json","w"))
def run(label, gdir, cwd, acp_mcp=None, wait=15):
    for f in os.listdir(f"{M}/marks"): os.remove(f"{M}/marks/{f}")
    p = subprocess.Popen(["agy","acp","--gemini-dir",gdir,"--app-data-dir","antigravity-cli"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, cwd=cwd, text=True, encoding="utf-8", errors="replace", bufsize=1)
    out=[]; threading.Thread(target=lambda:[out.append(l) for l in p.stdout],daemon=True).start()
    def send(i,m,pr): p.stdin.write(json.dumps({"jsonrpc":"2.0","id":i,"method":m,"params":pr})+"\n"); p.stdin.flush()
    send(1,"initialize",{"protocolVersion":1,"clientCapabilities":{}}); time.sleep(3)
    send(2,"session/new",{"cwd":cwd,"mcpServers":acp_mcp or []}); time.sleep(wait); p.kill()
    errs=[json.loads(l).get("error") for l in out if '"error"' in l]
    print(f"{label}: started={sorted(os.listdir(M+'/marks'))} errors={[e for e in errs if e]}")
run("T1 gemini-dir A(global MCP) + workspace MCP", f"{M}/gdA", f"{M}/ws")
run("T2 gemini-dir B(vacio)      + workspace MCP", f"{M}/gdB", f"{M}/ws")
os.remove(f"{M}/ws/.agents/mcp_config.json")
run("T3 gemini-dir B + MCP via session/new", f"{M}/gdB", f"{M}/ws", [{"name":"acp-sentinel","command":PY,"args":[f"{S}/probe/sentinel.py",f"{M}/marks/acp"],"env":[]}])
run("T4 gemini-dir A + MCP via session/new", f"{M}/gdA", f"{M}/ws", [{"name":"acp-sentinel","command":PY,"args":[f"{S}/probe/sentinel.py",f"{M}/marks/acp"],"env":[]}])
# T5: workspace de confianza
os.makedirs(f"{M}/ws/.agents", exist_ok=True)
json.dump(cfg("ws-sentinel","workspace"), open(f"{M}/ws/.agents/mcp_config.json","w"))
os.makedirs(f"{M}/gdC/antigravity-cli", exist_ok=True)
json.dump({"trustedWorkspaces":[f"{M}/ws", f"{M}/ws".replace("/","\\")]}, open(f"{M}/gdC/antigravity-cli/settings.json","w"))
run("T5 gemini-dir C(trustedWorkspaces) + workspace MCP", f"{M}/gdC", f"{M}/ws")
