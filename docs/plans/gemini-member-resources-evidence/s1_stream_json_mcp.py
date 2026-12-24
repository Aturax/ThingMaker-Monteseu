import subprocess, sys, json, threading, time, os, shutil
S=sys.argv[1]; PY=sys.executable.replace("\\","/"); R=f"{S}/s1"
shutil.rmtree(R, ignore_errors=True)
W=f"{R}/ws"; H=f"{R}/home"; K=f"{R}/marks"
for d in [f"{W}/.agents",f"{H}/.gemini/config",f"{H}/AppData/Roaming",f"{H}/AppData/Local",K]: os.makedirs(d)
def cfg(n,m): return {"mcpServers":{n:{"command":PY,"args":[f"{S}/probe/sentinel.py",f"{K}/{m}"]}}}
json.dump(cfg("home-sentinel","home"), open(f"{H}/.gemini/config/mcp_config.json","w"))
json.dump(cfg("ws-sentinel","workspace"), open(f"{W}/.agents/mcp_config.json","w"))
env=dict(os.environ, HOME=H, USERPROFILE=H, APPDATA=f"{H}/AppData/Roaming", LOCALAPPDATA=f"{H}/AppData/Local")
p=subprocess.Popen(["agy","-p=","--input-format","stream-json","--output-format","stream-json","--mode","plan","--effort","low"],stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=subprocess.PIPE,cwd=W,env=env,text=True,encoding="utf-8",errors="replace",bufsize=1)
lines=[]; threading.Thread(target=lambda:[lines.append(l) for l in p.stdout],daemon=True).start()
p.stdin.write(json.dumps({"event":"user","message":{"content":"Without using tools, reply with one line: the names of any MCP servers or MCP tools you can see, or NONE."}})+"\n"); p.stdin.flush()
t=time.time()
while time.time()-t<90 and not any('"result"' in l for l in lines): time.sleep(1)
time.sleep(2); p.kill()
res=[json.loads(l)["result"].get("response") for l in lines if '"event": "result"' in l or '"event":"result"' in l]
print("marks started:", sorted(os.listdir(K))); print("model says:", res)
