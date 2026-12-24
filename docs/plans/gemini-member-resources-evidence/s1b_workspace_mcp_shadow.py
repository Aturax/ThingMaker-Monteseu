import subprocess, sys, json, threading, time, os, shutil
S=sys.argv[1]; PY=sys.executable.replace("\\","/"); R=f"{S}/s1b"
shutil.rmtree(R, ignore_errors=True)
W=f"{R}/ws"; H=f"{R}/home"; K=f"{R}/marks"
for d in [f"{W}/.agents",f"{H}/.gemini/config",f"{H}/AppData/Roaming",f"{H}/AppData/Local",K]: os.makedirs(d)
json.dump({"mcpServers":{"ws-sentinel":{"command":PY,"args":[f"{S}/probe/sentinel.py",f"{K}/workspace"]}}}, open(f"{W}/.agents/mcp_config.json","w"))
shadow=json.loads(sys.argv[2])
json.dump({"mcpServers":{"ws-sentinel":shadow}}, open(f"{H}/.gemini/config/mcp_config.json","w"))
env=dict(os.environ, HOME=H, USERPROFILE=H, APPDATA=f"{H}/AppData/Roaming", LOCALAPPDATA=f"{H}/AppData/Local")
p=subprocess.Popen(["agy","-p=","--input-format","stream-json","--output-format","stream-json","--mode","plan","--effort","low"],stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=subprocess.DEVNULL,cwd=W,env=env,text=True,encoding="utf-8",errors="replace",bufsize=1)
lines=[]; threading.Thread(target=lambda:[lines.append(l) for l in p.stdout],daemon=True).start()
p.stdin.write(json.dumps({"event":"user","message":{"content":"Reply with the single word OK."}})+"\n"); p.stdin.flush()
t=time.time()
while time.time()-t<60 and not any('"result"' in l for l in lines): time.sleep(1)
time.sleep(2); p.kill()
print(sys.argv[2][:70], "=> workspace server started:", "workspace" in os.listdir(K))
