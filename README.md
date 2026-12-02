<p align="center">
  <img src="docs/assets/thingmaker-wordmark.png" alt="ThingMaker" width="720">
</p>

<p align="center">
  <strong>One desktop for all your AI coding subscriptions.</strong><br>
  An orchestrator on one provider, a team of workers on all of them, working toward the same goal.
</p>

<p align="center">
  <img alt="macOS" src="https://img.shields.io/badge/macOS-Apple%20silicon-111?logo=apple&logoColor=white">
  <img alt="Windows" src="https://img.shields.io/badge/Windows-x64-0078D4">
  <img alt="Tauri 2" src="https://img.shields.io/badge/Tauri-2-24C8DB?logo=tauri&logoColor=white">
  <img alt="Rust" src="https://img.shields.io/badge/Rust-supervisor-B7410E?logo=rust&logoColor=white">
  <img alt="React" src="https://img.shields.io/badge/React-TypeScript-3178C6?logo=react&logoColor=white">
  <img alt="Subscriptions only" src="https://img.shields.io/badge/billing-subscriptions%20only-8A2BE2">
  <a href="LICENSE"><img alt="MIT license" src="https://img.shields.io/badge/license-MIT-green"></a>
</p>

---

ThingMaker runs **Claude Code**, **Codex** and **Gemini** side by side, on the
subscriptions you already pay for. Have Claude Opus lead and send image work to
GPT-6 Luna. Let a Codex orchestrator hand reviews to Sonnet. Run a long goal that
keeps working while you sleep and moves to another account when one runs out.
Watch everything — every agent,
every tool call, every image it makes — in one window.

No API keys, ever. ThingMaker drives each provider's **own official program**
with your own sign-in, and never reads, stores or passes on a token.

## Why

- **Spread your usage.** Small plans on several providers go further together.
  Work is routed to the account with the most room, and a job that hits a limit
  waits and resumes instead of failing.
- **Use each model for what it's best at.** Claude for code, GPT for images,
  a fast model for the mechanical bits. You decide the team; the orchestrator
  decides who gets which task.
- **One place for all of it.** Sessions, transcripts, diffs, terminals and
  images from every provider, in the same interface.

## Highlights

|  |  |
| --- | --- |
| 🧑‍🤝‍🧑 **Teams** | Any session can lead a team. Pick the orchestrator (provider, model, effort) and its workers, each with capabilities like `image`, `code` or `review` and a note on when to use it. Change the team mid-session. Save combinations as **presets** and start a session from one. Save a single helper (model, effort, role, when to use it, its own instructions) as a **helper preset** and add it to any team in one click. Export teams and helper presets to a JSON file and import them on another machine. |
| 🔀 **Cross-provider delegation** | The orchestrator gets `team` tools — `list_workers`, `delegate`, `await_jobs` — and hands self-contained tasks to workers on any provider. Workers are real sessions you can open and watch, each marked with its provider's icon. |
| ⏳ **Limits, handled** | Routing picks the worker whose account has the most headroom. When a worker hits a temporary limit (an image generation cap, a usage window, an overloaded server) the job waits — until the provider's own reset when it names one — then the same worker carries on with its context. |
| 🌱 **Forks and nested sessions** | Fork any session, or fork from any message, into a copy nested under it in the sidebar — on the same model and team, in the same folder or a worktree of its own. A fork reports back: its answers reach the parent as context for its next message, never as work to do. The **Fork** button beside a session's views does the same in one click. |
| ↹ **Reply suggestions** | Choose a provider (Claude, ChatGPT/Codex, Antigravity or Local Models) and then one of its models in **Settings → Composer and keyboard** (off by default). After a reply, a suggested response appears as faint text in the empty desktop composer. **Tab** accepts it as an editable draft without sending; **Esc** dismisses it. Only the previous assistant reply, your last message and the latest assistant reply are sent to a separate request on the selected provider; local models use Ollama directly without requiring Claude. Switching provider clears the model selection. |
| ✅ **Task lists** | When the lead plans longer work as a list of steps (Claude Code's task tools, Codex's plan), the steps show as a checklist above the prompt and on a whiteboard that rolls into the team's office. |
| ✅ **Device screens** | Switch the office panel between **Crew** and **Screen** to watch a phone or emulator. Android streams live video at up to 30 fps through scrcpy and FFmpeg; iOS simulators show snapshots roughly once a second. Both are view-only and stop when hidden. Requires Android platform tools plus scrcpy/FFmpeg for Android, or Xcode simulators for iOS; when any Android tool is missing, **Install dependencies** installs it with winget (Windows) or Homebrew (macOS). |
| 📊 **Live usage** | Five-hour and weekly windows for Claude and Codex in the sidebar, read from each provider's own program at no cost. |
| ⚖️ **Ultra-Review** | A panel of models from different providers reviews one pull request (or your branch) on its own, then cross-examines each other's findings with evidence: confirm, refine or challenge, then rebut. A Chair writes the verdict, splits go to you, and the result posts to the PR. Reviewers know each other only by letter. See [Ultra-Review](docs/ultra-review.md). |
| 🔒 **Local Models** | Models in Ollama on this computer, free and private. **Chat** talks to the model directly, in seconds. **Agent** runs Claude Code's agent on the local model, sandboxed so it reaches only this computer. Download models from the Local Models card; a local lead hires only local helpers. See [docs/local-models.md](docs/local-models.md). |
| 🎨 **Local Image Generation** | Image models (FLUX.2 [klein], Z-Image Turbo) on Macs with Apple silicon, free and offline, set up from the card in Providers. Add a **Local Artist** helper to any team to hand it picture work, and every Claude Code and Codex session gets a **Local images** connection to make pictures itself (on by default, off per session under Skills and connections). See [docs/local-images.md](docs/local-images.md). |
| 👥 **Accounts** | Sign in to more than one Claude Code, Codex or Gemini account and switch between them without signing out, from Providers or the model menu. Every account shares your settings, MCP servers, skills and history; only the sign-in differs. Switching in the model menu moves the current conversation to the other account. |
| 🧭 **Big Thing** | A long-horizon goal runner: drop in a plan document and the agent turns it into milestones and tasks with their dependencies and checks; press Start and it runs to the end on its own — see [Big Thing](#big-thing) below. |
| 🧠 **Shared memory** | One project memory — decisions, conventions, facts — that the orchestrator, its workers and you read and write (`memory_read`, `memory_write`), plus a live task board. |
| 🖼️ **Inline images** | Images agents generate or read show up right in the transcript, including Codex's generated images. |
| 🔌 **MCP servers in one click** | Install Playwright, Context7, GitHub and others from a catalog, or paste any server's config or `mcp add` command. ThingMaker test-starts it, then writes it through each provider's own `mcp add`, so Claude Code, Codex and Antigravity all have it. Secrets stay in the keychain as `${NAME}` references. |
| 📱 **On your phone** | An Android app follows and drives the Mac's sessions and Big Things from anywhere, through your own relay on Cloudflare: read transcripts live, send and steer, answer a Big Thing, pause and resume, and get notified when one needs you. Paired by QR code, locked by your fingerprint, revocable per phone — see [On your phone](#4-on-your-phone). |
| 🔍 **Review and tools** | Diffs and baselines, git staging and commits, worktrees, an integrated terminal, file browsing, artifacts and skills. |
| 🔐 **Your accounts, your machine** | Each provider signs in through its own flow and keeps its own credentials. Switch accounts from the Providers panel. Everything runs locally. |

## How it works

```mermaid
flowchart LR
    UI["ThingMaker<br/>(React)"] -- commands / events --> SUP["Rust supervisor"]
    SUP -- ACP --> CC["Claude Code<br/>claude-agent-acp"]
    SUP -- "app-server, bridged to ACP" --> CX["Codex<br/>codex app-server"]
    SUP -- "stream-json, bridged to ACP" --> AG["Gemini<br/>Antigravity agy"]
    CC -. "team MCP tools" .-> TEAM(("team<br/>delegation"))
    CX -. "team MCP tools" .-> TEAM
    TEAM -- "opens workers on any provider" --> SUP
```

- The **supervisor** owns every agent process and speaks the
  [Agent Client Protocol](https://agentclientprotocol.com) to all of them.
  Providers that speak something else get a small bridge inside the supervisor.
- An orchestrator's **`team` MCP server** is a relay that connects back to
  ThingMaker over a private local socket (no network port). Its `delegate`
  calls open worker sessions on whichever provider the team names.
- Each provider's quota is read the provider's own way and fed to the router.
- **Big Thing** is an engine inside the supervisor, not the window: it drives
  sessions through the same actors the tabs attach to and keeps going while
  ThingMaker sits in the menu bar with no window open.

### Share a tab from Chrome

1. In a conversation, open **Web → Add to Chrome** and install [OpenCode Browse](https://chromewebstore.google.com/detail/browse/mfnicocicmmlkpjnaffgihfjhdgjkdjg). The Windows x64 and macOS apps include the Browse 0.1.5 native companion.
2. If Chrome is not paired yet, choose **Pair OpenCode Browse**. In the extension options open **Advanced**, enter the displayed relay address and code, and click **Connect**. This pairs the browser profile once.
3. On the desired Chrome tab, click the Browse toolbar icon to lend it. In the conversation click **Show lent tabs** and choose that tab. Give the agent a task in that conversation.
4. You and the agent can interact with the same tab. Switching Chrome tabs keeps the agent on the tab you chose. Use **Return to built-in browser** to detach the chat. Clicking the Browse toolbar icon again withdraws the tab from Browse itself.

ThingMaker pins the lent Chrome tab to one chat and the site you selected. Choosing another site requires lending it again. The agent can read the main document and use visible controls. You handle controls that require trusted keyboard input and interactions inside embedded frames. Its isolated searches and visual reads continue independently. OpenCode Browse's extension and relay are maintained by Anomaly under the MIT license.

### Resuming an older Claude or Codex session

ThingMaker saves each new session’s selection of skills and MCP servers, including
the choice to inherit the provider’s configuration. Resuming or forking restores
that selection. For older sessions, Big Thing can recover the selection from a
saved team with a matching lead. If the original selection is unknown, the session
reopens with the provider's inherited configuration, as before. If Claude Code reports that
its adapter cannot enforce the selection, update the adapter. To choose tools again,
start a new session from the desired team preset, or start a new session using
the provider’s inherited configuration.

### Shared Web tab

Open **Web** next to **Crew** and **Screen** in a desktop conversation. Claude Code and Codex receive per-session MCP tools for search, citation and navigation, including when their configured model comes from a third-party endpoint. A model must support tool calls. Local agents stay offline by default. Each attachment has its own browser. If you customize the agent’s resources, select **ThingMaker Web** to include web access.

Click the shared page, scroll, type, paste, change a selection or enter an address while the agent works. Both see the current page. Closing the panel keeps the page available to the agent. Stopping the session closes its browser.

The Windows x64 installer and the macOS app include their own Node.js, Chromium headless shell, MCP libraries and PDF reader. Open **Open web browser** on the home or project screen to search or visit a URL before setting up an AI provider. Agent searches and JavaScript-rendered source reads run in the background and preserve the shared page, including unsaved form input. For charts or diagrams, vision-capable agents can call `web_read` with `screenshot: true` to receive a PNG of the viewport. An optional `scroll_y` selects content below the fold. The address bar searches Bing in the shared page. They require internet access. The private runtime does not use the system Node.js, a developer checkout, Docker or a SearXNG service. Agent-driven browsing requires a configured tool-capable agent.

The shared Web tab and standalone browser are available on Windows x64 and macOS.

## Big Thing

Big Thing is for work that takes more than one turn — a roadmap, a feature
spec, a migration.

1. **Plan.** Create a goal on a session and drop a Markdown plan on it. The
   agent reads it and proposes ordered milestones, each with the document's
   substance, a check Big Thing can run (your test command, a command that must
   exit 0, files that must exist) and three to eight tasks with their
   dependencies and the kind of worker each needs. The goal stays a draft until
   you review it and press **Start**.
2. **Run.** Big Thing briefs the session once, then sends a short continuation
   after every turn. A milestone is done when its check passes — read from the
   agent's own tool results or run by Big Thing — never on the agent's word.
   Every decision goes into the goal's journal first.
3. **Report.** The agent talks back through tools — `bigthing_report`,
   `bigthing_task`, `bigthing_ask`, `bigthing_amend` — each checked against the
   plan on the spot. Questions and plan changes land in the goal's **Inbox**;
   you answer while the run carries on.

   Ask any session to write a plan and use it in Big Thing, and it loads the
   document into its **Big Thing** tab (`bigthing_load_document`) instead of
   doing the work itself; you finish setting the goal up there and start it.
4. **Stay within the accounts.** Each turn's cost is measured. A turn that
   would not fit is moved to an account with room or held until the window
   resets; a spent account parks the run and resumes it by itself. With
   *spread*, the run moves to the account with the most room at each milestone.

Options per goal:

- **Who hands out the tasks.** The orchestrator delegates, or Big Thing hands
  every ready task to the team's workers itself, in parallel, by capability —
  optionally with a review of each result on another provider.
- **Its own branch.** The run works in a Git worktree on `bigthing/<goal>`.
  Every turn is a commit; roll back to any checkpoint, then merge back into
  your checkout when you are happy (conflicts are named, nothing is forced).
- **A team preset**, so the run starts with the orchestrator and workers you
  saved, and keeps them on every account it moves to.

Tasks can also say how the work moves between them — written by the agent
when your brief or plan asks for it (`repeat_from:`, `max_rounds:`, `by: you`,
`uses:`), or set by hand on any task:

- **Loops.** A deciding task — a review, a test pass, a designer's feedback —
  ends with a verdict. "Changes" sends the work back to an earlier task, and
  every task in between runs again with what was asked, until it approves. A
  round limit decides what happens then: ask you, stop, or carry on.
- **Your approval as a step.** A task done by *you*: the run stops there,
  notifies you (on the phone too), and shows what you are approving. You
  approve, send it back with comments, or stop the run.
- **Results passed on.** A task names the earlier tasks whose results it
  needs, and they are written into its task instead of left for the worker to
  dig out.

The **Team** tab shows who led each milestone on which provider and model,
which worker did each task, and the project memory.

| Provider | Program it runs | Signs in with | Roles |
| --- | --- | --- | --- |
| Claude Code | [`claude-agent-acp`](https://www.npmjs.com/package/@agentclientprotocol/claude-agent-acp) (Anthropic's Agent SDK over ACP) | Claude Pro, Max, Team or Enterprise | orchestrator, worker |
| Codex | `codex app-server` (CLI or the ChatGPT app's bundled one) | ChatGPT plan | orchestrator, worker |
| Gemini | Antigravity CLI `agy` | Google account | worker, plain session |

## Getting started

### 1. Install the providers you use

- **Claude Code:** `npm install -g @agentclientprotocol/claude-agent-acp`, then
  sign in from ThingMaker's Providers panel (or with `claude` once).
- **Codex:** install the [ChatGPT app](https://openai.com/chatgpt/download/)
  (its `codex` is found automatically) or the `codex` CLI, and sign in.
- **Gemini:** install Google's Antigravity and sign in to its `agy` CLI; the
  quota is your Google account's, shared with the Antigravity app. To add
  another Google account, choose **Add account** in ThingMaker's Providers
  panel. Complete Antigravity's setup in the embedded terminal, open its
  sign-in URL in your browser, paste the returned code, then choose **Done
  signing in**. Added accounts keep private sign-ins; the main account
  continues to use the Antigravity app's sign-in. CLI settings, MCP servers,
  skills and conversation history are shared.

### 2. Install ThingMaker

**From a release.** Download the macOS app or the Windows installer from the
[latest release](https://github.com/Monteseu/ThingMaker/releases/latest). The
first time, macOS asks you to confirm an app from an unidentified developer
(right-click > Open) and Windows SmartScreen asks too ("More info" > "Run
anyway"). From then on ThingMaker updates itself: a blue dot on the update
button in the top bar says a new version is ready, and installing it restarts the app.

**From source**, to change it or to run the latest commit:

#### Windows

Install Node.js 24, pnpm 10+, Rust stable, and Visual Studio with **Desktop
development with C++** plus a Windows 10/11 SDK. WebView2 Runtime is required
and the installer can install it when missing.

```powershell
pnpm install --frozen-lockfile
pnpm app
```

This builds an x64 NSIS installer and installs ThingMaker for the current
user. Open **ThingMaker** from the Start menu. Quit it from the tray menu
before rebuilding or updating. The installer is under `target/release/bundle/nsis`.
Set `THINGMAKER_INSTALL_DIR` to an absolute path before running `pnpm app` to
choose another installation directory; later builds remember that path.

On Windows, teams use an owner-only local named pipe, the terminal uses
ConPTY with `cmd.exe`, and private runtime variables use Windows Credential
Manager (up to 2560 bytes per value). Codex is found in the Codex desktop
app's versioned install folder or on PATH, and Claude's adapter in the
Windows npm global prefix. Sign in through the Providers panel if a provider
has no active login.

For development, load the compiler environment and use the Windows window
configuration:

```powershell
. ./scripts/windows-build-env.ps1
pnpm --filter @thingmaker/desktop exec tauri dev --config src-tauri/tauri.dev.conf.json --config src-tauri/tauri.windows.conf.json
```

#### macOS

You need Rust (stable), Node 24 (via [nvm](https://github.com/nvm-sh/nvm)),
pnpm 10 and Xcode's command line tools.

```bash
git clone https://github.com/Monteseu/ThingMaker.git && cd ThingMaker
```

```bash
pnpm install
```

```bash
pnpm app
```

`pnpm app` builds a release `ThingMaker.app` and installs it in
`/Applications`. Run it again whenever you pull changes; a running ThingMaker
picks up the new build when you reopen it.

To publish a release that everyone's ThingMaker can update to, see
[docs/release.md](docs/release.md) (`pnpm release <version>`).

### 3. Your first team

1. Open ThingMaker and **add a project folder**.
2. Open **Teams** (the icon next to Settings, bottom left) and create a preset — for
   example *Claude Opus 5.5 leads; Codex GPT-6 Luna for `image`; Sonnet 5.5
   for `review`*.
3. In the project, click your preset under **Start with a team** and describe
   the goal. The orchestrator plans, delegates and reports back; follow the
   jobs in the **Agents** tab.
4. For something bigger, open the session's **Big Thing** tab, drop your plan
   document on the form, review the milestones it proposes, and press
   **Start**.

### 4. On your phone

**ThingMaker Remote**, the Android app, carries ThingMaker's own screens and
talks to your computer from anywhere. Choose how it reaches the computer in
**Settings → Phone** — either way, each phone gets its own revocable key and
nothing is reachable until you turn phone access on.

| | **Relay** | **Direct** |
| --- | --- | --- |
| How | Phone and computer meet at a small relay you deploy to your Cloudflare account (a Worker on your free workers.dev address, `apps/relay`). | The computer listens on `127.0.0.1` only, and your own tunnel exposes that port at an HTTPS address. |
| You need | A free Cloudflare account. | A tunnel you run: `cloudflared tunnel --url http://127.0.0.1:47321`, `tailscale funnel 47321`, or an SSH reverse forward to a server that has a public HTTPS address. |
| Listens | Nothing: the computer only connects out. | Loopback only; nothing listens on the network. |
| Cloudflare Access | Required, with a service token. | Optional, if your tunnel is behind it. |

**Relay**

1. **Deploy the relay.** `pnpm relay:deploy` — Wrangler asks you to sign in to
   Cloudflare the first time — and note the address it prints,
   `https://thingmaker-relay.<you>.workers.dev`.
2. **Put Cloudflare Access in front of it.** In the Cloudflare dashboard:
   - Zero Trust → Access → Service auth → **Create service token**; copy the
     Client ID and Client Secret.
   - Zero Trust → Access → **Policies** → add a policy whose action is
     **Service Auth** and which includes that service token.
   - Workers & Pages → `thingmaker-relay` → **Access**: protect all traffic
     with that policy.
3. **Connect the computer.** In ThingMaker, **Settings → Phone**: turn on
   phone access, choose *Through my Cloudflare relay*, paste the relay
   address, the Client ID and the Client Secret, and save. It shows
   *connected* once the computer reaches the relay.

**Direct**

1. **Expose the port** with your tunnel, pointing it at the address
   **Settings → Phone** shows (`127.0.0.1:47321` by default), and note its
   public HTTPS address.
2. **Connect the computer.** In **Settings → Phone**: turn on phone access,
   choose *Direct, through my own tunnel*, paste the public address (and an
   Access service token if your tunnel is behind Cloudflare Access), and save.

**Run a named Cloudflare tunnel in the background on Windows**

For an existing locally managed tunnel with a YAML configuration, copy
[`run-thingmaker-tunnel-hidden.vbs`](scripts/run-thingmaker-tunnel-hidden.vbs)
to a permanent location, such as `%USERPROFILE%\.cloudflared`. In Windows
Task Scheduler, create a task for your user with an **At log on** trigger, or
edit your existing tunnel task. Set its **Start a program** action to:

- **Program/script** `wscript.exe`
- **Add arguments** `//B //NoLogo "C:\path\to\run-thingmaker-tunnel-hidden.vbs" "C:\path\to\cloudflared.exe" "C:\path\to\thingmaker.yml"`

Replace the example paths with your own. Set **If the task is already
running** to **Do not start a new instance** and disable the task's execution
time limit. For an existing task, stop its previous invocation before running
the updated action. The launcher runs Cloudflare without a console and
restarts it five seconds after it exits. With ThingMaker running, verify
that `/v1/hello` at your public HTTPS address returns the host's details
(include your Cloudflare Access headers if required).

**Then, either way**

1. **Install the app** with `pnpm phone` (Java 17 and the Android SDK; it
   builds the screens into the APK and installs itself when a phone is
   plugged in with USB debugging on, otherwise copy `ThingMaker-phone.apk` to
   the phone).
2. **Pair.** In **Settings → Phone**, press **Pair a phone** and scan the QR
   code with the app. The code carries the mode, the address and any Access
   token, so the phone needs nothing else; you can also type them in.

The app keeps its token and the Access secret encrypted with an Android
Keystore key, and only its native code uses them: the screens never see
either. Traffic is encrypted between the phone and the HTTPS address; behind
Cloudflare, Cloudflare ends TLS at its edge.

From the phone you can read and follow sessions, send and steer, cancel, start
sessions, attach files from the phone, read the project's files and changes,
run and answer Big Things and decide their plan changes, and cancel or retry
worker jobs. Sign-ins, provider settings, workspace trust, the terminal, git
and file writes stay on the computer. The app notifies you when a Big Thing
needs input, is blocked or is done, or a worker's job fails; it can ask for
your fingerprint or screen lock when it opens (on by default, in its menu),
and it speaks English or Spanish. Revoke a phone in **Settings → Phone**.

**Installing apps without a cable.** **Settings → Phone → Send an app…** puts
any `.apk` on a connected phone, and an `.apk` an agent names in a session
gets an **Install on phone** button (on the phone: **Install on this phone**).
The phone downloads it over its connection, checks its SHA-256, and Android asks
you to confirm — once, the first time, it also asks you to let ThingMaker
install apps. That includes updates of the ThingMaker app itself: run
`pnpm phone` and send `ThingMaker-phone.apk`. Agents can do the same: every
session has `phone_status` and `phone_install` on its team server, so "build
it and put it on my phone" ends with the install on the phone, waiting only
for you to tap Install.

## Development

```bash
pnpm dev
```

Runs **ThingMaker Dev**, a separate app identity with its own data, so it never
touches your installed ThingMaker.

```bash
pnpm typecheck && pnpm test
```

```bash
cargo test --workspace --exclude thingmaker-desktop && cargo clippy --workspace --all-targets -- -D warnings
```

Live tests against the real providers are opt-in and spend a few tokens:
`THINGMAKER_REAL_CLAUDE=1`, `THINGMAKER_REAL_CODEX=1`, `THINGMAKER_REAL_GEMINI=1`, `THINGMAKER_REAL_DELEGATION=1`, `THINGMAKER_REAL_BIGTHING=1`.

| Where | What |
| --- | --- |
| `apps/desktop` | the Tauri app: React interface (`src/`) and the host's commands (`src-tauri/`) |
| `apps/android` | the Android app for your phone (`pnpm phone`) |
| `apps/relay` | the Cloudflare relay phones and the computer meet at |
| `crates/thingmaker-supervisor` | the engine: transport, ACP client, provider bridges, delegation, Big Thing (`bigthing/`), session actors, storage |
| `packages/contracts` | the TypeScript types of the desktop API |
| `packages/test-fixtures` | mock providers, captured from the real programs |
| `runtime/` | the `big-thing` skill the agents load, and the Claude Code delegate definition |
| `docs/` | [architecture](docs/architecture.md), [decisions](docs/adr/README.md), [release](docs/release.md) |

## Principles

- **Subscriptions only.** No API-key billing, no token extraction, no proxying
  credentials, no rotating accounts to dodge limits — see
  [ADR-009](docs/adr/ADR-009-providers-through-official-programs.md).
- **Official programs.** ThingMaker drives the CLI each provider ships, the way
  it is meant to be embedded.
- **Nothing hidden.** Every agent, tool call and decision is on screen, and the
  transcripts stay in each provider's own store.

## Status

ThingMaker is young and moving fast. It is built and used daily on macOS
(Apple silicon). Windows x64 support was contributed by Francisco Pons and
validated with real Codex and Claude sessions on Windows.

## License

[MIT](LICENSE)
