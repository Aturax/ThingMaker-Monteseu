# Gemini member resources (design, v3)

Status: **v3.1 after three independent reviews** (Systems Coder, Codex `gpt-6.2-sol`, read-only). v1, v2 and v3 were each REJECTed; every finding is accepted and traced in §10. v3 removed the riskiest parts of v2 (persistent history store, billable runtime probe). The third review found **no blocker against delivery steps 1 and 2** (it states step 1 is independently shippable); its two blockers concern **activation** (step 3) and are now explicit gates (§8, §9). Nothing is implemented. Targeted at `main` (`03564a3`), not at the local Aturax branch.

Evidence tags: **[V]** verified by a test I ran (agy 1.5.30, Windows 11; scripts in `gemini-member-resources-evidence/`); **[C]** verified by reading code; **[D]** official docs or changelog; **[H]** hypothesis, must be checked before it is relied on. The [V] results come from my runs, which the reviewer could not repeat; step 3 turns them into a repeatable test.

## 0. Update 2026-12-23: agy 1.6.3 results and build plan (overrides the sections below where they differ)

**Status 2026-12-24: implemented on `build/aturax-2.8`, not yet tried in the installed app.** Independent review: no path to the real history; its two "should fix" and the minors were fixed. Passed on the real agy 1.6.3: the no-turn check (`verify.rs`, ignored test) and the whole path from catalog to an MCP tool call and cleanup (`tests/real_gemini.rs`, `a_worker_with_custom_resources_sees_and_uses_only_those`). Path-based `exclude` also verified.

Not verified: a real Codex-to-Gemini switch in the installed app; a normal `agy` writing the history at the same time; macOS and Linux (blocked). Known limits: Local images always blocks Gemini on Windows; `~` inside `.gitconfig` and `credential.helper=store` point at the private home; skills that come from plugins are not covered by the leak check.

**Verified on agy 1.6.3, Windows** (`v163_contract.py`, `v163_kill.py`; fake shared history, default account):
- Three concurrent stream-json workers with relocated homes each saw only their own selected skill and MCP server (plus built-ins); each real MCP tool call returned its own nonce. No shared server process appeared, so `--no-server` is not needed today.
- `skills.json` `exclude` still hides workspace skills. A workspace `.agents/mcp_config.json` still loads (still a refusal).
- `conversations`, `brain`, `knowledge`, `implicit` linked by junction: concurrent writes, a resume, and killing one worker mid-turn while another ran left every database intact and the killed conversation resumable. `conversation_summaries.db`, `presence/`, `cache/`, `mcp/`, logs stay private to the run home. This closes S2 for these cases; a normal real-home `agy` writing in parallel was not tested.
- agy now opens MCP with `server/discover`: a server that never answers unknown methods hangs the turn.

**Decisions**
- Built as one feature on `build/aturax-2.8`, not in separate deliveries. The start check from `wip/gemini-member-resources` (ca35ab0) is ported with its final rules.
- The exact-version allow-list becomes a **minimum version (1.6.3) on Windows** plus the deterministic sanity check of section 5.2 (no model turn) once per executable path and mtime. agy updates itself, so an exact list would switch the feature off at each update. Other platforms stay blocked.
- The quota picker, `list_workers`, routing and launch use the same check.
- A selected resource that only works inside Codex or Claude (for example `skill:codex-system:imagegen`) blocks Gemini with a reason naming it. Nothing is dropped silently.

## 1. Problem

A team member can carry *Custom* resources (`resources: {skills, mcps}`, possibly empty) or *Inherit* them (`resources` absent). Claude Code and Codex honour Custom. For Gemini, `resolve_for` rejects it (`apps/desktop/src-tauri/src/commands/member_resources.rs:120-125`; the catalog command at `:89-90`) and `list_workers` still reports the member available, because availability looks only at quota [C] (`delegation/jobs.rs`: synchronous on `main`, holds the state lock, quota only).

"Gemini" here is Antigravity's CLI `agy`, not the Gemini CLI. Its customization surface is `skills/<name>/SKILL.md`, `skills.json`, `mcp_config.json` and plugins under a Gemini home [D]. There is no `GEMINI_CLI_HOME`, extension list or allow-list.

## 2. Goals, scope, non-goals

Goals
1. A Gemini member loads only the skills and MCP servers selected for it.
2. Empty Custom means no optional resources (no user skills, no user MCP servers).
3. *Inherited* behaves exactly as today (regression-tested).
4. `list_workers`, the selector and routing report a member startable only if it can start with its real configuration, and say why not.

Stage 1 scope (explicit)
- Workers launched through delegation (stream-json) on the **effective default Gemini account**, on a **verified** `agy` version and platform (§5.2).
- Everything else gets a typed refusal from the same check: extra Gemini accounts, direct sessions (`session_open`, including phone and Big Thing requests), ACP leaders, unverified versions or platforms.

- **Existing conversations of a Custom Gemini worker are not reopenable or forkable in stage 1** (D8). The sidebar shows the reason instead of offering the actions, because resume and fork go through `session_open`/`restore_setup`, which restore the saved selection and would hit the typed refusal (`commands/session.rs:453-480,508-509`; the revision guard exists only on the delegation path, `commands/delegation.rs:281-287`).

Non-goals, stated in the UI
- `agy` built-in skills cannot be removed [V].
- Workspace instruction files (`AGENTS.md`, `GEMINI.md`) cannot be filtered [V]. Claude and Codex do not filter them either.
- **Project-defined MCP servers cannot be filtered in stream-json** [V] (§3). Claude (`strictMcpConfig`) and Codex do exclude them, so this is a real parity gap. A Custom member whose workspace defines MCP servers is **refused** (`WorkspaceDefinesMcp`, naming the file) instead of loading more than selected. Workspace plugins get the same treatment until proven otherwise (spike S6).

## 3. What `agy` allows

| Fact | Evidence |
| --- | --- |
| Global customizations live under the user home (`~/.gemini/config/{skills,mcp_config.json,plugins}`, `~/.gemini/skills`, `~/.agents/skills`). | [D] [V] |
| Relocating `HOME`/`USERPROFILE`/`APPDATA`/`LOCALAPPDATA` to an empty folder removes all global skills in **stream-json**; only the seeded skill plus built-ins were visible (model-reported). | [V] `sj.py` |
| `--gemini-dir` does the same but exists only in `agy acp`. | [V] help; `gemini-account-review.md` |
| Workspace `.agents/skills` still loads; top-level `exclude` in `<home>/.gemini/config/skills.json` hides it (name or path). | [V] ACP and stream-json |
| Workspace `AGENTS.md` still reaches the model. | [V] `sj.py` |
| stream-json loads MCP servers from the relocated home's `.gemini/config/mcp_config.json`. | [V] `s1_stream_json_mcp.py` |
| stream-json **also starts the workspace's `.agents/mcp_config.json`** servers (ACP did not). | [V] same run; `mcp_matrix.py` T1/T2/T5 for ACP |
| A same-name entry in the home with `disabled: true` or `enabled: false` does **not** stop the workspace server. | [V] `s1b_workspace_mcp_shadow.py` |
| `agy mcp list` reads the relocated home (deterministic, no model). ACP `available_commands_update` lists discovered skills (deterministic, no model). | [V] |
| Default account authenticated with an empty `HOME` (Windows). | [V] result, [H] mechanism (OS credential store) |
| Extra Gemini accounts already run in stream-json with a relocated home whose `conversations`, `brain`, `knowledge`, `implicit` directories are junction-linked to the main profile; credentials, cache and settings stay private. | [C] `agents/accounts.rs:185,311`, shipped and CI-tested with agy 1.5.9 |

The MCP-through-ACP-`session/new` route also works [V] but workers do not use ACP; it is not part of stage 1.

## 4. Product decisions

- **D1.** Workers keep stream-json; isolation is by relocated home (the extra-accounts mechanism, reused).
- **D2.** Effective default account only. Extra accounts are refused with a reason: their `config`, skills and plugins are junction-linked to the main profile (writing there edits the user's real configuration) and their sign-in is a private token that must not be copied or linked (`accounts.rs`).
- **D3.** "No skills" means no *user* skills (built-ins remain).
- **D4.** Workspace skills are excluded unless selected.
- **D5.** Instruction files out of scope; project MCP/plugins cause a refusal (§2).
- **D6.** Tools in the relocated home do not see `~/.ssh`. Non-secret tool configuration (git, npm, gh, cargo, rustup) is passed through by path. SSH is a documented limitation until spike S4.
- **D8.** A Custom Gemini worker's saved conversation is read-only history in stage 1 (not reopened, not forked), with the reason shown. An authorised reopen path (account, revision and workspace detector) is a later feature.
- **D7.** Unverified `agy` versions or platforms are blocked, not probed with a model turn. A contributor can opt in with an environment switch to run the contract test on macOS or Linux and report the result.

## 5. Design

### 5.1 One check, used everywhere

`WorkerLauncher::can_start(orchestrator, root, slot) -> Result<(), StartBlock>` beside `revision()` (`delegation/jobs.rs:191-198`, `commands/delegation.rs:242-264`). **Step 1 as built:** its default body calls the pure `delegation::start_block(provider, model, selection)` (new `delegation/start.rs`), which `resolve_for` also calls, so what is offered and what starts share one rule; `HostLauncher` does not override it yet. Later steps override it in the host. It is a **cache read plus file reads**: it resolves the selection as `revision()` already does and reads cached verification state. It never starts a model turn and never blocks on the network, so `list_workers` stays the read-only, no-external-interaction tool that `delegation/mcp.rs:34-38` describes.

`StartBlock` is typed: `ProviderUnsupported`, `ExtraAccountUnsupported`, `DirectSessionUnsupported`, `CliUnverified(version)`, `PlatformUnverified`, `EnvironmentCheckFailed(reason)`, `ResourceMissing(id)`, `WorkspaceDefinesMcp(path)`, `WorkspaceUnreadable(path)`. One user-facing sentence each.

Semantics:
- **Listing.** `list_workers` snapshots the combo and `Orchestrator.root` under the lock (`jobs.rs:340-345,1366-1377`), releases it, then evaluates. Output adds `startable: bool`, `blocked: "reason"|null` and `quota` (the previous quota text). **`availability` now reflects both**: it is `"cannot start: <reason>"` for a blocked member and the quota text otherwise. The orchestrator model chooses by `availability`, so leaving it quota-only would keep the original bug. Blocked slots stay listed so the reason can be shown.
- **Routing.** Slot choice, queue wake-up and provider-rejection rerouting (`jobs.rs:598-610,695-720,823-853,944-980` on `main`) skip blocked slots. A request that **names** a blocked worker gets the reason instead of a silent reroute, preserving pin and capability semantics (`combo.rs:283-320`). Evaluation happens again at launch.
- **Preflight is not acquisition.** `can_start` must not call `resolve()` as is: it takes `lock_shared()` on the imported-skills root and holds it until ThingMaker ends (`member_resources.rs:743`, `imported.rs:178-188`). A side-effect-free resolution is split out for preflight; acquisition happens only at launch.
- **Names and queues.** The name the user asked for is distinguished from the name internal rerouting uses to look up capabilities after a provider rejection (`jobs.rs:951-963`). A queued worker that becomes blocked returns its reason; it does not become another quota wait (`jobs.rs:823-853`).
- **Other consumers.** `resolve_for` and the catalog command replace the blanket provider rejection with the typed refusals (non-Gemini behaviour unchanged). The selector receives effective account, workspace context and selection, and disables Custom with the reason. The MCP tool description in `delegation/mcp.rs` and its tests are updated for the new fields.
- **Quota fallback** exists only on the local branch; it will filter candidates by `can_start` as a follow-up dependency, not part of the `main` change.

### 5.2 Verification: versions, not runtime model turns

- **Allow-list** `(agy version, OS)` of combinations on which the contract test (§7) has passed. Initially `1.5.30` on Windows. Anything else is `CliUnverified` or `PlatformUnverified`. This follows the existing precedent of gating accounts on a verified CLI version (`gemini-account-review.md`).
- **Environment sanity check**, once per executable path and mtime, in the background, no model and no quota: with the relocated home seeded with one sentinel skill and one sentinel MCP server, (a) `agy mcp list` shows the sentinel and nothing else, (b) an ACP `available_commands_update` equals an empty-home baseline plus the sentinel. A failure gives `EnvironmentCheckFailed`. It owns no tasks beyond a single deduplicated background job in the launcher, cancelled at shutdown and retried with expiry.
- **Contract test** (development and release time, real `agy`, authenticated, a few model turns): uses structured events, not free text. The sentinel MCP server answers `initialize` and `tools/list` and exposes a `canary` tool returning a nonce; the test asserts the **completed** tool event carries that nonce (visible in `rawOutput`, `gemini/bridge.rs:552-579`), that the server completed the MCP handshake (a start marker alone is not enough: `sentinel.py` marks before `initialize`), and that no unselected server started. Excluded skills are asserted from stream-json observation, not only from model text or ACP inventory. Skills are asserted both by ACP discovery and by the model naming a nonce held in the selected skill. Negative controls: unselected global skill and MCP, excluded workspace skill. It must fail explicitly when `agy`, credentials or the opt-in are missing in a release build (§10), not return early as `tests/real_gemini.rs:28-30` does today.

### 5.3 Per-run profile (no persistent store)

`<data>/member-runs/<run-id>/` is created per launch:
- **Private, rewritten each run:** `.gemini/config/skills/<name>/` (copies, not links; precedent `copy_skill_files`; tree hash verified like `skill_directory_hash`), `.gemini/config/skills.json` with `exclude` for every other skill the workspace walk finds (§5.7), `.gemini/config/mcp_config.json` with only the selected servers in agy's schema, empty `AppData/{Roaming,Local}` on Windows.
- **Linked from the real home** (junction on Windows, symlink elsewhere, same helper and same names as `accounts.rs:185`): `.gemini/antigravity-cli/{conversations,brain,knowledge,implicit}`. Worker conversations therefore live in the user's normal Gemini history, so the sidebar and recovery find the transcript (`commands/session.rs:135-146,1107-1117`) and `launch::conversation_path` is unchanged. Finding it is not reopening it (D8). `mcp`, `plugin_data`, `builtin`, `bin` are **not** linked (private, empty).
- **Safe creation.** If a target directory is absent in the real home, it is created there (private mode) **before** linking. The extra-account code keeps a private directory and publishes it later (`accounts.rs:188`, `publish_private_directory`), which would lose a first conversation in an ephemeral profile.
- **Shared-write gate.** Which files `agy` 1.5.30 writes outside those four directories (`conversation_summaries.db`, `conversation_metadata*`, locks, temp files) is not known. Only directories that pass the write-map and concurrency test (S2) are linked; if one fails, it is dropped from the list and its consequence (for example no sidebar title) is documented.
- No conversation→home references and no durable job index: `continue_job` persistence across restarts is out of scope (`JobRecord` is in memory, `jobs.rs:348-375`).

### 5.4 Environment and authentication

`AgentLaunch::Gemini` gets a separate `member_home`; it is **not** `account_home`, which triggers the extra-account token checks and file-auth markers (`launch.rs:49,89,133`). The default account skips those checks today (`state.rs:382-387`) and keeps skipping them. The environment sets `HOME`, `USERPROFILE`, `APPDATA`, `LOCALAPPDATA` to the run directory and re-injects `RUSTUP_HOME`, `CARGO_HOME`, `GIT_CONFIG_GLOBAL` like `account_environment`, plus npm, gh and docker config paths. `member_home` appears only when **building the environment**; file-auth preparation, token checks and the 1.5.9 gate stay reserved for `account_home`. The verification must not call `read_status_for_account(Some(member_home))`, which demands a private token and version 1.5.9 (`gemini/probe.rs:73-110,213-228`). Identity under the relocated environment (spike S3) is checked cold and after a relaunch with the same binary and effective environment; the account email, where the status payload provides it, must match.

### 5.5 Lifecycle, secrets, cleanup

- **Lease.** The lease is acquired **before** the directory is published and is a separate guard from the existing `Arc<TempDir>` values. It is tied to a guarantee that the whole process tree has ended, not only the actor: on Windows the transport's `taskkill` is best effort and can return without an exit status (`transport/stdio.rs:368-401,449-458`) and the bridge replaces processes on relaunch (`gemini/bridge.rs:177-195`), so the agent process is placed in a Windows Job Object (kill-on-close) that also covers a ThingMaker crash, with an equivalent on Unix. The run directory contains a lock file held open exclusively by that guard. The sweeper removes only run directories whose lock it can acquire and which are older than a limit; it also reconciles after a crash at startup. It never follows links: it detects and removes junctions with the helpers in `accounts.rs:348-372`, then deletes the directory, retrying locked deletes.
- **Ownership.** `SessionActorConfig.resource_files` (`Arc<TempDir>`, `session_actor.rs:129`) becomes a run-directory guard that holds the lease; it no longer implies "delete on drop" for linked directories (links are removed, targets never).
- **Secrets.** `mcp_config.json` can contain tokens (the resolver expands environment values, `member_resources.rs:754-768`). The directory is created with a restrictive ACL/mode **before** anything is written, files are written atomically, and nothing from the run directory is logged. The bridge forwards stderr as `StderrLine` and the actor publishes it as output (`gemini/bridge.rs:464-466,600`, `session_actor.rs:1333-1338`): for these launches stderr is filtered to a safe structured subset and scrubbed of configured values. ACL behaviour on Windows is spike S5.

### 5.6 Saved teams and imports

`None` (inherit) and `Some(empty)` (Custom, nothing) must survive team import/export, provider switches and catalog installs (`teamFile.ts`, `teamRoles.ts`, `catalogInstall.ts`, `CatalogExport.tsx`, `memberResourceDependencies.ts`). The selector gets the same context the launch will use (workspace, effective account) rather than the preview workspace and Claude/Codex accounts it uses now (`MemberResources.tsx:48-78`). The phone and Big Thing reach `session_open` and receive the same typed refusal.

### 5.7 Workspace customization detector

One function `workspace_customizations(root) -> Result<Found, ReadError>` used both to build the `exclude` list and for `WorkspaceDefinesMcp`. It walks from the workspace root up to the repository root (`.git` or `.jj`), checks the four directory names agy recognises (`.agents`, `.agent`, `_agents`, `_agent`) [D], and reports skills (directories and `skills.json` manifests), MCP servers with at least one entry, plugins, and rules. It does not reuse `build()` as is: that walk stops at the user's home and examines `.agents/skills` only among the aliases (`integrations/member_resources.rs:339-354,389-395`). Read errors fail closed (`WorkspaceUnreadable`). A change between check and launch is caught by a second pass at launch. Unit tests cover parents, worktrees, all four names, unreadable files and empty configs.

## 6. Files

Rust: new `integrations/member_resources/gemini_home.rs` (profile builder, lease, sweeper), new `integrations/member_resources/workspace_scan.rs`, new `agents/gemini/verify.rs` (allow-list, sanity check); `integrations/member_resources.rs` (apply_to_launch arm), `agents/gemini/launch.rs`, `agents/gemini/bridge.rs` (stderr filter), `agents/mod.rs`, `agents/accounts.rs` (expose link helpers), `delegation/jobs.rs`, `delegation/combo.rs`, `delegation/mcp.rs`, `commands/delegation.rs`, `commands/member_resources.rs`, `commands/session.rs`, `commands/bigthing.rs`, `remote/dispatch.rs`, `state.rs`, `supervisor/session_actor.rs`, `lib.rs` (sweeper start).
Frontend: `MemberResources.tsx`, `ipc.ts`, `memberResourceDependencies.ts`, `teamFile.ts`, `teamRoles.ts`, `catalogInstall.ts`, `CatalogExport.tsx`, `toolSteps.ts` (list_workers fields).
Tests: `tests/delegation.rs`, `tests/gemini_peer.rs`, `tests/gemini_leader.rs`, `tests/real_gemini.rs` (+ new real isolation test), `launch.rs` and `accounts.rs` unit tests, `memberResources.test.tsx`, `.github/workflows/gemini-accounts.yml` (integration targets beyond `--lib`).
Estimate: **1,000 to 1,600 lines including tests**, four PRs.

## 7. Test plan

1. Selected skills / empty / inherited: ACP discovery and contract test show built-ins plus exactly the selection; Inherited launch arguments and environment byte-identical to today.
2. MCP: selected server's canary tool is called; unselected global one never starts; project that defines MCP is refused with the file named, in the workspace and in a parent.
3. `can_start` matrix for every `StartBlock` against real launch outcomes; `list_workers` evaluated outside the lock; routing, queue wake-up and rerouting never pick a blocked slot; a named blocked worker returns its reason; JSON contract.
4. Resume: same resources, changed resources; conversation visible in sidebar, recovery and fork; two jobs of one member; two workspaces; concurrent sessions.
5. Lifecycle: normal exit, crash, locked file, junction not followed and targets intact, lease held by live sessions.
6. Secrets: no token in logs, events, stderr output.
7. Round trip of `None` vs empty Custom through team files and provider switches.
8. Token measurement: fixed prompt, `usage.input_tokens` before/after on a machine with many global skills (baseline with an empty home ≈ 11.1k [V]).
9. Merge into a throwaway branch with the unreleased quota-fallback work and run its tests.

## 8. Open spikes (answered before the dependent step)

- **S2 (gates step 3)** Write map of `agy` 1.5.30 for the shared directories and the files beside them; integrity after concurrent runs (two workers, and a normal `agy` writing in parallel), forced termination and reopen; which directories are safe to link.
- **S3** Default-account identity under the relocated environment (credential store keying, per OS).
- **S4** SSH and credential helpers under a relocated home.
- **S5** Windows ACL of the run directory; stderr leakage.
- **S6** Workspace plugins and parent `.agents/` folders: do they add skills or servers that `exclude` cannot hide?
- Closed: S1 (stream-json loads the relocated home's MCP config, and the workspace's; the latter cannot be shadowed) [V].

## 9. Delivery and release conditions

1. **`can_start` and honest availability.** Typed refusals (`StartBlock`, one variant so far), `startable`/`blocked`/`quota` in `list_workers`, and routing, queue wake-up, quota-refusal rerouting and follow-ups that skip or refuse blocked members, plus the MCP description. **Built without frontend changes:** the selector already shows the refusal and `memberResources.test.tsx:73-77` pins that message, which `StartBlock::reason()` keeps word for word; per-case selector reasons arrive with later steps. Changes observable routing on `main`, so it ships with its own tests and the MCP contract. Gemini Custom stays blocked. **Cleared by review as independently shippable.**
2. **Run profiles, lease, sweeper, stderr filter**, behind the block (inert), with simulated-launch tests covering creation, cleanup and crash recovery.
3. **Activation.** Contract test, allow-list entry, detector, S2/S3/S5/S6 closed, selector enabled, limits shown in the UI. Ships only with an authenticated contract test passing for the allow-listed version; the release workflow distinguishes executed, skipped and failed, and a skip fails a release that enables the feature.
4. **Token measurement** and documentation.

## 10. Review log

Round 1 (v1 → v2)

| # | Finding | Resolution |
| --- | --- | --- |
| 1 blocker | Probe validated ACP, not the stream-json launch | §3, §5.2 contract test on stream-json, allow-list |
| 2 blocker | Auth profile must be separate from resource home; default account has no `account_home` | §5.4 `member_home`; default account only |
| 3 major | Check must precede routing; `list_workers` sync, under lock | §5.1 |
| 4 major | Fallback not on `main` | §5.1 follow-up |
| 5 major | Revision alone does not reopen history | v3: history stays in the real home (§5.3), no store |
| 6 major | Retention, locking, secrets | §5.5 |
| 7 major | Selector, saved teams, `session_open` callers | §2, §5.1, §5.6 |
| 8 minor | Acceptance tests with activation | §9 |

Round 3 (v3 → v3.1): verdict REJECT of activation only; step 1 shippable

| # | Finding | Resolution |
| --- | --- | --- |
| 1 blocker | Four linked directories form a new write profile; first conversation can be lost; write map unknown | §5.3 safe creation, shared-write gate; S2 gates step 3 |
| 2 blocker | Finding a transcript is not reopening it; stage 1 contradicts sidebar actions | D8: read-only history in stage 1, reason shown |
| 3 major | Contract must run the exact published profile; do not reuse the account probe | §5.4, §5.2 |
| 4 major | Step 1: `resolve()` takes a long-lived lock; name vs rerouting; queued blocked | §5.1 preflight split, names and queues; §9 step 1 tests |
| 5 major | Lease must outlive processes, not just the actor | §5.5 Job Object, lease before publish |

Round 2 (v2 → v3)

| # | Finding | Resolution |
| --- | --- | --- |
| B1 blocker | Persistent store invisible to sidebar/recovery/fork; job index in memory | §5.3: history linked into the real home, nothing new to find; `continue_job` persistence out of scope |
| B2 blocker | Probe could false-positive (free text, sentinel marking before handshake) | §5.2 structured canary, nonce, negative controls; detector spec §5.7 |
| B3 major | A "read" tool would start billable work | §5.1 cache-only `can_start`; no runtime model turn; D7 |
| B4 major | Filtering slots loses context/reasons | §5.1 semantics |
| B5 major | Cleanup needs mutual exclusion and output control | §5.5 lease, link-safe sweeper, stderr filter |
| B6 major | Delivery steps need release conditions | §9 |
| Partials 3, 5, 6, 7, 8 | Contract, history, cleanup, context, release gate | as above |
