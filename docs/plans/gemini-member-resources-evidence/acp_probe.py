import subprocess, sys, json, threading, time, os
args = ["agy","acp"] + sys.argv[2:]
cwd = sys.argv[1]
env = dict(os.environ)
p = subprocess.Popen(args, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, cwd=cwd, env=env, text=True, bufsize=1, encoding="utf-8", errors="replace")
out=[]
def rd():
    for l in p.stdout: out.append(l)
threading.Thread(target=rd,daemon=True).start()
def send(i,m,pr): p.stdin.write(json.dumps({"jsonrpc":"2.0","id":i,"method":m,"params":pr})+"\n"); p.stdin.flush()
send(1,"initialize",{"protocolVersion":1,"clientCapabilities":{}})
time.sleep(3)
send(2,"session/new",{"cwd":cwd,"mcpServers":[]})
time.sleep(14)
p.kill()
names=set(); err=[]
for l in out:
    try: m=json.loads(l)
    except: continue
    if "error" in m: err.append(m["error"])
    u=m.get("params",{}).get("update",{})
    if u.get("sessionUpdate")=="available_commands_update":
        for c in u.get("availableCommands",[]): names.add(c["name"])
print("errors:",err)
print("commands:",len(names),sorted(names)[:80])
