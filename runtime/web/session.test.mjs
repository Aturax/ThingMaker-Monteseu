import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { once } from "node:events";
import { createServer } from "node:http";
import { createInterface } from "node:readline";
import { fileURLToPath } from "node:url";
import test from "node:test";

test("user and agent interact with the same live page without switching control", { timeout: 60000 }, async () => {
  let releaseMutation, mutationObserved;
  const mutate = new Promise(resolve => { releaseMutation = resolve; });
  const mutated = new Promise(resolve => { mutationObserved = resolve; });
  const site = createServer((req, res) => {
    res.setHeader("Content-Type", "text/html; charset=utf-8");
    if (req.url === "/dynamic") {
      res.end(`<input autofocus id="before"><script>
        fetch("/release").then(() => {
          document.body.innerHTML = '<input id="after">';
          document.getElementById("after").focus();
          fetch("/mutated");
        });
      </script>`);
      return;
    }
    if (req.url === "/release") { mutate.then(() => res.end("ok")); return; }
    if (req.url === "/mutated") { mutationObserved(); res.end("ok"); return; }
    if (req.url === "/chart") {
      res.end(`<body style="margin:0">Quarterly totals<div style="height:900px"></div>
        <canvas width="500" height="240"></canvas>
        <script>const ctx = document.querySelector("canvas").getContext("2d");
        [60, 180, 90].forEach((h, i) => ctx.fillRect(40 + 100*i, 200-h, 70, h));</script></body>`);
      return;
    }
    if (req.url === "/source") {
      res.end(`<body>Loading<script>
        fetch("/reference").then(r => r.text()).then(code => {
          document.body.textContent = code + " " + (localStorage.getItem("draft") || "isolated");
        });
      </script></body>`);
      return;
    }
    if (req.url === "/reference") {
      setTimeout(() => res.end("TM-431"), 200);
      return;
    }
    res.end('<script>localStorage.setItem("draft","private")</script><label>Category<select onchange="document.querySelector(\'button\').textContent=this.value"><option>All</option><option>Books</option></select></label><button onclick="this.textContent+=\' opened\'">All</button>');
  });
  site.listen(0,"127.0.0.1");
  await once(site,"listening");
  const child = spawn(process.execPath,[fileURLToPath(new URL("./session.mjs",import.meta.url))], {
    env:{ ...process.env, THINGMAKER_WEB_ENABLED:"0", THINGMAKER_WEB_TEST_LOOPBACK:"1", WEB_SCOUT_ENV_FILE:"none", WEB_SCOUT_LLM_PROVIDER:"none" }, windowsHide:true
  });
  child.stderr.pipe(process.stderr);
  const lines = createInterface({ input:child.stdout })[Symbol.asyncIterator]();
  let seq = 0;
  try {
    const { port, token } = JSON.parse((await lines.next()).value);
    const rpc = async (method, params) => {
      const resp = await fetch("http://127.0.0.1:"+port+"/mcp", { method:"POST",
        headers: { Authorization:"Bearer "+token, "Content-Type":"application/json", Accept:"application/json, text/event-stream" },
        body:JSON.stringify({jsonrpc:"2.0",id:++seq,method,params})
      });
      assert.equal(resp.status,200);
      const json = await resp.json();
      assert.ok(!json.error,JSON.stringify(json.error)); return json.result;
    };
    const call = (name,args={}) => rpc("tools/call",{name,arguments:args});
    const rawUi = async action => {
      child.stdin.write(JSON.stringify({id:++seq,action})+"\n");
      return JSON.parse((await lines.next()).value);
    };
    const ui = async action => {
      const reply = await rawUi(action);
      assert.ok(!reply.error,reply.error); return reply.value;
    };
    assert.ok((await rpc("tools/list",{})).tools.some(t => t.name === "web_search"));
    const url = "http://127.0.0.1:"+site.address().port;
    assert.ok((await call("web_open",{url})).isError);
    assert.ok((await call("web_read",{url:url+"/source"})).isError);
    await ui({kind:"enable"});
    assert.match((await call("web_open",{url})).content[0].text,/Category/);
    let frame = await ui({kind:"frame"});
    assert.ok(frame.image);
    frame = await ui({kind:"key",key:"Tab",revision:frame.revision,navigation:frame.navigation});
    assert.equal(frame.choices[1].label,"Books");
    frame = await ui({kind:"select",value:"Books",revision:frame.revision,navigation:frame.navigation});
    const source = await call("web_read",{url:url+"/source"});
    assert.equal(source.content[0].text,url+"/source\nTM-431 isolated");
    const chart = url+"/chart";
    const textOnly = await call("web_read", {url:chart});
    assert.deepEqual(textOnly.content, [{type:"text", text:chart+"\nQuarterly totals"}]);
    const capture = async scroll_y => {
      const result = await call("web_read", {url:chart, screenshot:true, scroll_y});
      assert.equal(result.content[0].text, chart);
      const image = result.content[1];
      assert.equal(image.type, "image");
      assert.equal(image.mimeType, "image/png");
      const png = Buffer.from(image.data, "base64");
      assert.equal(png.subarray(1,4).toString(), "PNG");
      assert.equal(png.readUInt32BE(16), 960);
      assert.equal(png.readUInt32BE(20), 720);
      return image.data;
    };
    assert.notEqual(await capture(0), await capture(900));
    const after = await ui({kind:"frame"});
    assert.equal(after.url,frame.url);
    assert.equal(after.revision,frame.revision);
    const action = {action:"click",role:"button",name:"Books"};
    assert.match((await call("web_page")).content[0].text,/button "Books"/);
    assert.match((await call("web_act",action)).content[0].text,/Books opened/);
    const stale = await rawUi({kind:"click",x:10,y:10,revision:after.revision,navigation:after.navigation});
    assert.match(stale.error,/Page changed/);
    const current = await ui({kind:"frame"});
    assert.notEqual(current.revision,after.revision);
    await ui({kind:"key",key:"Tab",revision:current.revision,navigation:current.navigation});
    assert.equal(after.storeUrl, "https://chromewebstore.google.com/detail/browse/mfnicocicmmlkpjnaffgihfjhdgjkdjg");
    const before = await ui({kind:"open",url:url+"/dynamic"});
    releaseMutation();
    await mutated;
    // The page replaced its controls: a click aimed at the old frame is refused.
    const staleClick = await rawUi({kind:"click",x:10,y:10,revision:before.revision,navigation:before.navigation});
    assert.match(staleClick.error,/Page changed/);
    const fresh = await ui({kind:"frame"});
    await ui({kind:"text",text:"fresh",revision:fresh.revision,navigation:fresh.navigation});
    // Typing aimed at a page from before a navigation is refused too.
    const typedStale = await rawUi({kind:"text",text:"elsewhere",revision:fresh.revision,navigation:frame.navigation});
    assert.match(typedStale.error,/Page changed/);
    assert.match((await call("web_page")).content[0].text,/fresh/);
  } finally { releaseMutation(); child.stdin.end(); site.close(); }
});

test("a sign-in made in one session's Web tab is there in the next, at the panel's size", { timeout: 60000 }, async () => {
  const { mkdtemp, rm } = await import("node:fs/promises");
  const { tmpdir } = await import("node:os");
  const { join } = await import("node:path");
  const profile = await mkdtemp(join(tmpdir(), "web-profile-test-"));
  const key = (await import("node:crypto")).randomBytes(32).toString("hex");
  const site = createServer((req, res) => {
    res.setHeader("Content-Type", "text/html; charset=utf-8");
    if (req.url === "/login") { res.setHeader("Set-Cookie", "sid=42; Path=/; HttpOnly; Max-Age=3600"); res.end("<p>Welcome</p>"); return; }
    const who = /(?:^|; )sid=(\w+)/.exec(req.headers.cookie || "")?.[1] || "nobody";
    res.end(`<p>Signed in as ${who}</p><script>document.body.insertAdjacentHTML("beforeend", "<p>Width " + innerWidth + "</p>")</script>`);
  });
  site.listen(0, "127.0.0.1");
  await once(site, "listening");
  const url = "http://127.0.0.1:" + site.address().port;
  async function session(work) {
    const child = spawn(process.execPath, [fileURLToPath(new URL("./session.mjs", import.meta.url))], {
      env: { ...process.env, THINGMAKER_WEB_ENABLED: "1", THINGMAKER_WEB_TEST_LOOPBACK: "1", THINGMAKER_WEB_PROFILE_DIR: profile,
        WEB_SCOUT_ENV_FILE: "none", WEB_SCOUT_LLM_PROVIDER: "none" }, windowsHide: true,
    });
    child.stderr.pipe(process.stderr);
    const lines = createInterface({ input: child.stdout })[Symbol.asyncIterator]();
    const { port, token } = JSON.parse((await lines.next()).value);
    // As the desktop does: the key first, over the pipe.
    child.stdin.write(JSON.stringify({ profileKey: key }) + "\n");
    let seq = 0;
    const text = async () => {
      const resp = await fetch("http://127.0.0.1:" + port + "/mcp", { method: "POST",
        headers: { Authorization: "Bearer " + token, "Content-Type": "application/json", Accept: "application/json, text/event-stream" },
        body: JSON.stringify({ jsonrpc: "2.0", id: ++seq, method: "tools/call", params: { name: "web_page", arguments: {} } }) });
      return (await resp.json()).result.content[0].text;
    };
    const ui = async action => {
      child.stdin.write(JSON.stringify({ id: ++seq, action }) + "\n");
      const reply = JSON.parse((await lines.next()).value);
      assert.ok(!reply.error, reply.error);
      return reply.value;
    };
    try { await work(ui, text); } finally {
      child.stdin.end();
      await once(child, "exit");
    }
  }
  try {
    await session(async ui => {
      const before = await ui({ kind: "signIns" });
      assert.equal(before.signIns.available, true);
      assert.equal(before.signIns.sites, 0);
      await ui({ kind: "open", url: url + "/login" });
    });
    await session(async (ui, text) => {
      const sized = await ui({ kind: "viewport", width: 1200, height: 500 });
      assert.deepEqual([sized.width, sized.height], [1200, 500]);
      await ui({ kind: "open", url: url + "/whoami" });
      assert.match(await text(), /Signed in as 42/);
      assert.match(await text(), /Width 1200/);
      assert.equal((await ui({ kind: "signIns" })).signIns.sites, 1);
      // The page inside shows what the panel holds, and the next sign-out starts clean.
      const { width, height } = await ui({ kind: "viewport", width: 100, height: 99999 });
      assert.deepEqual([width, height], [480, 1400]);
      const forgotten = await ui({ kind: "forgetSignIns" });
      assert.equal(forgotten.signIns.sites, 0);
      assert.equal(forgotten.image, null);
    });
    await session(async (ui, text) => {
      await ui({ kind: "open", url: url + "/whoami" });
      assert.ok((await ui({ kind: "frame" })).image);
      assert.match(await text(), /Signed in as nobody/);
    });
  } finally { site.close(); await rm(profile, { recursive: true, force: true }); }
});

test("a dialog that scrolls on its own scrolls again and again from the same frame, and to its end", { timeout: 60000 }, async () => {
  const site = createServer((req, res) => {
    res.setHeader("Content-Type", "text/html; charset=utf-8");
    // Like a cookie notice: the page is locked and only the dialog scrolls.
    res.end(`<body style="margin:0;overflow:hidden"><div style="height:3000px">Behind</div>
      <div id="dialog" style="position:fixed;inset:20px;overflow-y:auto;background:#fff">
        <div style="height:1500px">Terms</div><button onclick="document.title='accepted'">Accept all</button></div></body>`);
  });
  site.listen(0, "127.0.0.1");
  await once(site, "listening");
  const child = spawn(process.execPath, [fileURLToPath(new URL("./session.mjs", import.meta.url))], {
    env: { ...process.env, THINGMAKER_WEB_ENABLED: "1", THINGMAKER_WEB_TEST_LOOPBACK: "1", WEB_SCOUT_ENV_FILE: "none", WEB_SCOUT_LLM_PROVIDER: "none" }, windowsHide: true,
  });
  child.stderr.pipe(process.stderr);
  const lines = createInterface({ input: child.stdout })[Symbol.asyncIterator]();
  await lines.next();
  let seq = 0;
  const ui = async action => {
    child.stdin.write(JSON.stringify({ id: ++seq, action }) + "\n");
    const reply = JSON.parse((await lines.next()).value);
    assert.ok(!reply.error, reply.error);
    return reply.value;
  };
  try {
    await ui({ kind: "viewport", width: 500, height: 600 });
    const first = await ui({ kind: "open", url: "http://127.0.0.1:" + site.address().port });
    // The dialog, not the locked page behind it.
    assert.deepEqual(first.scroll, { top: 0, height: 1500 + 21, view: 560 });
    const once1 = await ui({ kind: "scroll", x: 250, y: 300, dy: 300, revision: first.revision, navigation: first.navigation });
    // The same frame again: scrolling changed the page, and must not refuse the next tick.
    const once2 = await ui({ kind: "scroll", x: 250, y: 300, dy: 300, revision: first.revision, navigation: first.navigation });
    assert.deepEqual([once1.scroll.top, once2.scroll.top], [300, 600]);
    const end = await ui({ kind: "scrollTo", fraction: 1, navigation: first.navigation });
    assert.equal(end.scroll.top, end.scroll.height - end.scroll.view);
  } finally { child.stdin.end(); site.close(); }
});
