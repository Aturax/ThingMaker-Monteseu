# ThingMaker — brief for workers

Desktop app (Tauri 2 + React) that runs several AI providers (Claude, Codex, Gemini...) as teams in one place. Rust supervisor engine, TypeScript interface, an Android app and a Cloudflare relay. Version: see `Cargo.toml`. The repo is written in English; talk to the user in Spanish.

## Non-negotiable rules
- Read the matching ADR in `docs/adr/` before changing what it covers: `ADR-003` privileged work stays in Rust, `ADR-004` local ACP has no listener, `ADR-007` convenience vs enforcement, `ADR-009` providers run through their official programs.
- `packages/contracts` mirrors the supervisor's serde output: change both together.
- `pnpm dev` runs **ThingMaker Dev**, a separate identity with its own data. Never touch the installed app's data.
- Live tests against real providers are opt-in and spend tokens (`THINGMAKER_REAL_CLAUDE`, `_CODEX`, `_GEMINI`, `_DELEGATION`, `_BIGTHING`). Never set them unless the task asks.
- Minimal, local changes: no refactors, renames or new dependencies on the way.
- Never say something works that you did not run: separate **verified** from **assumed / pending**. **No commit, push or PR** unless the task asks.

## Layout
- `apps/desktop/` Tauri app: `src/` React interface, `src-tauri/` thin host command layer.
- `crates/thingmaker-supervisor/` the engine: transport, ACP client, provider bridges (`agents/`), delegation, Big Thing (`bigthing/`), session actors, storage, review, workspace, security.
- `crates/thingmaker-voice/`, `crates/thingmaker-appcontainer/` smaller Rust crates.
- `packages/contracts/` desktop API types · `packages/test-fixtures/` mock providers captured from the real programs · `packages/ui/` shared UI.
- `apps/android/` phone app (`pnpm phone`) · `apps/relay/` Cloudflare relay.
- `runtime/` the `big-thing` skill the agents load and the Claude Code delegate definition.
- `docs/` architecture, ADRs, release notes, plans.

## Verify (cheapest first)
```bash
cargo test -p thingmaker-supervisor <test_name>        # one Rust test
pnpm --filter @thingmaker/desktop exec vitest run <file>  # one interface test
pnpm typecheck && pnpm test                            # TypeScript, all
cargo test --workspace --exclude thingmaker-desktop    # Rust, all
cargo clippy --workspace --all-targets -- -D warnings  # lint
```

## Environment (this Windows machine)
- `.nvmrc` pins Node 24 and `packageManager` is pnpm 10.10.0. The docs say jsdom rejects Node 25. The default `node` here is v26, so if `pnpm test` fails on jsdom, say so and use Node 24 instead of changing code.
- The docs say Python 3 is needed for the mock ACP peers. `python` on this PATH is Python 3.12; `python3` is the Microsoft Store shim, so call `python`. If a test needs Python and cannot run, report it as not verified.
- A `%SystemDrive%\ProgramData` folder exists at the repo root: a tool ran without `SystemDrive` and `ProgramData` set. Before any build, set `SystemDrive=C:` and `ProgramData=C:\ProgramData` if empty, and never commit that folder.
- `cargo` is not on PATH in agent sessions: the Rust build and test recipes for this machine are in `docs/plans/aturax-continuity.md`. If they cannot run, report the tests as not run.
- PowerShell 5.1 has no `&&`: use `;` and `if ($?) { ... }`, or Git Bash.

## What to read (only the section that applies)
- `README.md` is 424 lines: read only the *Development* table (`## Development`).
- `docs/architecture.md`: *Layout*, *Commands*, and the provider/feature status table for the area you touch.
- `docs/release.md` only for releases. `docs/plans/` for the plan of the feature you are on.
If this brief and the task already give the constraints and the verification command, do not read the README.
