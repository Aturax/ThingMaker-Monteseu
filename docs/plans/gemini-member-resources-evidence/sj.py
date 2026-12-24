import subprocess, sys, json, threading, time, os, shutil
S=sys.argv[1]; home=sys.argv[2]; exclude=len(sys.argv)>3 and sys.argv[3]=="exclude"
W=f"{S}/sj/ws"; H=f"{S}/sj/{home}"
shutil.rmtree(f"{S}/sj", ignore_errors=True)
os.makedirs(f"{W}/.agents/skills/ws-skill"); os.makedirs(f"{H}/.gemini/config/skills/only-one"); os.makedirs(f"{H}/AppData/Roaming"); os.makedirs(f"{H}/AppData/Local")
open(f"{W}/.agents/skills/ws-skill/SKILL.md","w").write("---\nname: ws-skill\ndescription: workspace probe skill\n---\nx\n")
open(f"{H}/.gemini/config/skills/only-one/SKILL.md","w").write("---\nname: only-one\ndescription: selected probe skill\n---\nx\n")
open(f"{W}/AGENTS.md","w").write("The project codeword is PELICAN-77.\n")
if exclude: json.dump({"exclude":["ws-skill"]}, open(f"{H}/.gemini/config/skills.json","w"))
env=dict(os.environ, HOME=H, USERPROFILE=H, APPDATA=f"{H}/AppData/Roaming", LOCALAPPDATA=f"{H}/AppData/Local")
p=subprocess.Popen(["agy","-p=","--input-format","stream-json","--output-format","stream-json","--mode","plan","--effort","low"],stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=subprocess.PIPE,cwd=W,env=env,text=True,encoding="utf-8",errors="replace",bufsize=1)
lines=[]; threading.Thread(target=lambda:[lines.append(l) for l in p.stdout],daemon=True).start()
q="Without using any tools, answer in one line: (1) the exact names of every skill you can see, comma separated; (2) the project codeword if your instructions contain one, else NONE."
p.stdin.write(json.dumps({"event":"user","message":{"content":q}})+"\n"); p.stdin.flush()
t=time.time()
while time.time()-t<90 and not any('"result"' in l for l in lines): time.sleep(1)
p.kill()
txt=[]
for l in lines:
    try: e=json.loads(l)
    except: continue
    s=json.dumps(e,ensure_ascii=False)
    if '"result"' in s or "text" in s or "delta" in s: txt.append(s[:900])
print(f"[{home} exclude={exclude}] lines={len(lines)}"); print("\n".join(txt[-4:]))
