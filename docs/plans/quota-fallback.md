# Quota fallback (account and provider rotation)

Status: **phase A implemented in the Aturax build** (see `aturax-continuity.md`); phase B is a proposal. Opt-in, off by default. No saved team (`teamPresets`) or `combo` is ever rewritten: the substitute is resolved at run time, per turn.

## 1. What already exists (build on it, do not duplicate)

| Area | Existing piece | Where |
|---|---|---|
| Quota state | `QuotaBook`: latest snapshot per `AccountKey(provider, id)`, `is_spent` honours `resets_at`, `note_refusal`, `block_capability` | `delegation/combo.rs:189` |
| Gemini pools | `bucket_of()` sends `claude*`/`gpt*` to `3p-*` windows (UI label "Claude/GPT · 5h/7d"), everything else to `gemini-*`; `spent_for`/`pressure_for` are bucket-aware | `combo.rs:259`, `agents/gemini/quota.rs:236`, `store.ts:992` |
| `delegate` | `route()` with `exclude`; on a rate limit with no output the job moves to another worker once per account; waits and retries per `state.retry` | `delegation/jobs.rs:987` |
| Big Thing workers | same `delegate`/`route()` path | `bigthing/dispatch.rs:148,199,331` |
| Big Thing coordinator | `failover_target` / `perform_move` moves a parked, idle goal to another account (`MoveTarget::Account`) or provider (`failover_decision`), opens a new CLI via `OpenSpec` | `bigthing/engine.rs:563,825`, `decide.rs:178` |
| Chat | `prepareQuotaContinuation` opens a new session and leaves brief + draft ready; the **user presses Send**. `continueOnProvider` sends brief with the message. `continuations`/`continuationHistory` keep the visual link | `store.ts:735,786,3345,3560`, `continuity.rs` |
| Detection | `isQuotaExhaustion` (text), `quota` events, `projection.ts:325,350`; Rust `errorKind: rate_limit` is flattened to text in `acp/errors.rs:64` | |
| Settings | `SettingsPanel.tsx` + `settings/controls.tsx` (`SettingGroup`, `SettingRow`, `Switch`, `Segmented`, `Select`); persisted in `NotificationSettings` (contracts, `app.rs`, `settings_set`) | |
| Migrations | versioned SQL with backup and `user_version` | `storage/migrations.rs:144,167` |

## 2. Gaps this feature closes

1. Chat never rotates by itself; there is no setting for any of this.
2. `route()` chooses between *workers*, not between *accounts of one worker's provider*, and never keeps model and effort while changing account.
3. Cooldowns are in memory only, keyed by account, not by `(account, pool)`; the TS store and the Rust `QuotaBook` are separate readings.
4. No preventive threshold, no cross-provider equivalence, no visibility of a fallback in a turn.

## 3. Design

### 3.1 One resolver, one cooldown book (Rust)

`QuotaBook` gains a pool dimension and becomes the single source of cooldowns:

```
CooldownKey { provider, account_id, pool }   // pool: "default" | "gemini" | "3p"
Cooldown    { until_unix_ms, reason, source: Reactive | Preventive }
```

- Pool comes from the existing `bucket_of(provider, model)`; Claude/Codex use `"default"`.
- Written by: reactive refusals (typed, see 3.3), preventive readings over the threshold, and reset passing. An entry is **ignored once `until` has passed** (no timer needed, that is the "back to primary").
- Persisted in a new table `quota_cooldowns` (migration, additive, `CREATE TABLE IF NOT EXISTS`), loaded at start and pruned of expired rows. Old databases without it open unchanged.
- Concurrent workers: all writes go through the book's existing lock; `note` keeps the newer observation, so N parallel refusals collapse into one entry.

New pure module `quota_fallback/` (`resolve.rs`):

```
resolve(turn: Wanted{provider, model, effort, preferred_account}, settings, book, accounts, now, visited)
  -> Resolved{ target: Target{provider, account_id, model, effort}, hop: Option<Hop{from, to, reason}> } | Exhausted{earliest_reset}
```

Order: (1) the preferred/primary account if its pool is free; (2) other **subscription** accounts of the same provider, same model and effort, in chain order; (3) only if mode = `cross_provider`, equivalents (Phase B). `visited` carries the keys already tried in this turn: **one pass over the chain per turn**, then a clean `Exhausted` failure naming the earliest reset.

Invariant tested: only accounts with `AccountKind::Subscription` are ever candidates. An API-key account (pay-per-use) is never a fallback target, regardless of settings.

### 3.2 Settings (Phase A subset)

New `SettingGroup` "Quota fallback" inside **Default Models** (no new tab, so `SettingsTab` and its test are untouched). Stored as optional fields on `NotificationSettings` (contracts + `app.rs` + validation in `settings_set`), so existing settings files load unchanged:

- `quotaFallbackEnabled` (default `false`)
- `quotaFallbackMode`: `"same_provider"` (default) | `"cross_provider"` (Phase B; control hidden until then)
- `quotaFallbackThreshold`: `null` = only when exhausted/refused, or 50..99 %
- Live list "Cooling down": account, pool label ("Claude/GPT · 5h"), time to reset, per-row Reset and "Reset all" (`quota_cooldowns_get`, `quota_cooldowns_reset`).

Deferred to Phase B: chain builder per account (Phase A: chain = account order as listed), equivalence editor, per-preset override.

### 3.3 Reactive detection, typed

Keep the rate-limit as a typed signal through `acp/errors.rs:64` → `session_actor.rs:2137` (`Submission::Rejected { kind: RateLimit, reset_at? }`) instead of re-parsing text. Text matching (`isQuotaExhaustion`) stays as a fallback for CLIs that only give text. Contracts mirror the new field.

### 3.4 Where the resolver is applied

- **Normal sessions**: at turn start in the supervisor (`session_actor`), before the prompt is sent. If the target differs from the session's account, the actor performs the switch of section 4 and the turn runs on the target. If a refusal arrives and **no tool ran** in the turn, one resolver pass and a resend of the same prompt; if tools had run or output was produced, **no blind retry**: the turn is left as failed, the target account is prepared and a handoff brief carries the state (the existing `prepareQuotaContinuation` behaviour, now selecting the resolved account).
- **`delegate`**: replace the ad-hoc `excluded` list in `jobs.rs:987` with the resolver (`visited` = `excluded`); extend to the start-failure path (`jobs.rs:924`). A step is not failed while the resolver still returns a target. `produced`/`continue_job` rules stay as they are.
- **Big Thing**: workers inherit `delegate`. For the coordinator, `failover_target` consults the same book/resolver for its account choice, keeping its rule "only parked and idle". Its provider-level failover stays governed by its own setting; this feature only adds account candidates and persisted cooldowns.

### 3.5 Visibility

`Hop` is recorded on the turn and emitted as an event: a badge "Claude · acct-c2fe… → Claude · default (5h limit)" in the message card (`SessionPanel` `MessageActions` area / `TeamChat`), a line in `delegate` job views (`rerouted_from` already exists, reuse and add account), and a log line.

## 4. Account change without cross-account resume

Problem: `agent_session_id` belongs to one `(provider, account)` profile. Claude and Codex keep history inside the account's profile directory, and Gemini rejects a resume of another account's history (confirmed in store.ts ~786). A cross-account `session/load` / `--resume` must therefore never happen.

Rule: the stored native session id is tagged with the `(provider, accountId)` that created it. `resume` is allowed only when it equals the target; otherwise a **new native session** is opened and seeded.

Normal sessions (same visual thread):
1. Resolver says target ≠ session account.
2. Supervisor archives the visible conversation with the existing `continuity.rs` (bound to workspace, provider, account, session) and opens a **new native session** on the target account with the same model and effort.
3. The first message carries the continuity brief (recent excerpt, same size limits as today) plus the user's prompt, via the existing `continueOnProvider`-style path. `continuations`/`continuationHistory` keep the UI thread; the visible session id does not change for the user.
4. The previous native id stays stored against the original account, so returning to the primary after reset can resume it (same account, so valid). If that is not wanted, a new session is still correct, just with a brief.

Big Thing:
- Workers: a rerouted job already starts with `worker_session = None`, `agent_session_id = None` (`jobs.rs:1000`); the job re-runs its task text on the new account. A `continue_job` follow-up stays on its worker (unchanged).
- Coordinator: `perform_move` already opens a fresh CLI through `OpenSpec` and re-attaches the goal; it will receive the account from the resolver and must not pass a resume id when the account differs. Covered by a test.

## 5. Phase B: cross-provider

### 5.1 Claude models Gemini exposes today

Measured with `agy models` on this machine (read-only listing):

```
claude-opus-5-5-low | -medium | -high        (Claude Opus 5.5)
claude-sonnet-5-5-low | -medium | -high      (Claude Sonnet 5.5)
```

No `haiku`, no GPT/Codex models, and **no `xhigh`/`max`**. Effort is baked into the model id (suffix), not a separate parameter. The list depends on the account and changes, so the table must be validated against the live probe (`models_from_list`) at resolve time, never hard-coded as truth.

### 5.2 Default equivalence table (editable in Settings)

| Source (Claude Code) | Gemini target | Notes |
|---|---|---|
| `opus` + low / medium / high | `claude-opus-5-5-{low,medium,high}` | exact |
| `opus` + xhigh / max | `claude-opus-5-5-high` | clamp, shown as degraded in the badge |
| `sonnet` + low / medium / high | `claude-sonnet-5-5-{low,medium,high}` | exact |
| `sonnet` + xhigh / max | `claude-sonnet-5-5-high` | clamp |
| `haiku` | **no equivalent: step is skipped** | explicit rule; never silently upgraded to Sonnet/Opus (cost and behaviour change) |
| any model absent from the live probe | skipped | |

The table maps model *family* and effort to a target id, then checks the id is in the probe list. Skips are reported in the failure message ("no equivalent for haiku on Gemini"). A user may add a rule `haiku → claude-sonnet-5-5-low` explicitly; that is their decision.

Cross-provider target availability uses `spent_for(account, Some(target_model))`, so a Gemini account whose `gemini-*` pool is full but `3p-*` is free is a valid target, and the reverse is not. A `Claude/GPT` window at 100 % must not disable Gemini-model routing (existing property, regression-tested).

Cross-provider always follows section 4 (new native session + brief), plus: no tool execution is replayed; the target must be able to run the same workspace permissions (Gemini bridge already satisfies this; if a turn needed a tool the target lacks, hand off instead of retry).

## 6. Tests

Rust unit: resolver ordering and `visited` single pass; subscription-only invariant; pool isolation (`gemini-*` full ≠ `3p-*` full and vice versa); cooldown expiry returns to primary; persistence round trip and old DB opens; equivalence table incl. `haiku` skip and effort clamp against a fake model list.
Rust integration (mock providers from `packages/test-fixtures`): same-provider rotation keeping model/effort; Gemini `Claude/GPT` jump; N parallel `delegate` refusals produce one cooldown and no duplicate hops; reroute never passes a resume id across accounts; return to primary after `resets_at`; whole chain exhausted fails cleanly with earliest reset; refusal after tools ran produces handoff, not retry.
TS (vitest): Settings group (toggle, dependent controls hidden, cooldown list and reset), badge rendering, `projection` typed rate-limit.
Live provider tests stay opt-in and are not run.

## 7. Phasing and risk

- **Phase A**: sections 3.1–3.5 and 4 for same-provider rotation, Settings subset, tests for rotation, concurrency, return to primary, exhausted chain, no cross-account resume.
- **Phase B**: 5, chain builder, equivalence editor, per-preset override, Gemini pool tests.

Risks: (a) preventive threshold depends on probe freshness (stale readings; mitigate with reading age check as `PARKED_RESAMPLE_MS` does); (b) Big Thing coordinator behaviour must stay unchanged when the feature is off (golden test); (c) the typed rate-limit change touches the serialized event, so contracts and Rust change together.

## 8. Review outcome and resolutions

Reviewer: Systems Coder (Codex `gpt-6.2-sol`), read-only, as a stand-in. `Architect & Reviewer` (Gemini) could not be launched: the team tool refused with "Custom member resources require Claude Code or Codex". Re-run with the Architect once that is fixed. Verdict: **APPROVE WITH CHANGES**. Resolutions, which override the sections above where they differ:

1. **Positive evidence before any automatic resend.** (`session_actor.rs:1168,2093,2137`, `jobs.rs:1278-1339`, `commands/session.rs:802-825`). `OutcomeUnknown` is not a refusal. Phase A auto-resends only before the prompt is written, or on an unambiguous refusal before execution (no text, no tool seen, event stream intact). Anything else prepares a handoff for the user to confirm. The quota signal is typed in both the submit result and the turn settle; outbox dedup stays.
2. **Provenance, pin and continuity are separate.** Record `(provider, accountId)` when the native id is created; old rows count as *unknown* and never resume across accounts. Rule enforced in Rust. `(provider, accountId)` equality is necessary, not sufficient: also workspace, live profile, history availability and no concurrent open. On return to primary, open a fresh session with recent context if the original branch is stale. Persist the visual link if it must survive restart (today `continuationHistory` is in memory).
3. **Resolver filters and orders; flows keep their policies.** `delegate` keeps capabilities, `block_capability` and `continue_job` affinity (including a worker started on a substitute account). Big Thing keeps `UsageBook` for probes and goal decisions and consults the shared cooldown both when deciding to wait and when choosing a target; a pinned provider may realign while idle even if the goal is not parked. `accountQuotas` stays a persisted UI projection for the phone, not a source of truth.
4. **Concurrent decisions.** Define precedence (newer observation wins; ties favour *spent*), expiry with no known reset (short TTL, then re-probe), and manual reset semantics (clears the row, wins over older observations). Conditional writes and re-validation at launch; optional per-(account, pool) admission to limit bursts. Test: one hop per target **per job** plus one persisted row per key.
5. **Table and phases corrected.** `AccountKind::Subscription` does not exist: eligibility is derived from the official CLI's own sign-in signals (`agents/auth.rs`, `accounts.rs`); a target whose subscription cannot be confirmed is skipped. `spent_for` checks the global rejection first, then the pool. Moved to **Phase A**: Gemini/`3p` pool isolation, eligibility, typed start failures. Moved to **Phase B**: preventive threshold, cross-provider. The live model catalogue is fetched before the pure resolver is called. A model equivalence does not imply equal permissions or tools. Gemini cannot lead Big Thing.
6. **Migration safety.** Additive, registered migration; upgrade test with existing data and backup; transactional failure; documented rollback (older app versions reject a newer schema). With the feature off, chat, `delegate` and Big Thing behave exactly as today (golden tests).

## 9. Ask mode (user decision, 2026-12-23)

The user prefers to be asked, because which subscription is freer changes by day. `quotaFallbackMode` becomes a three-way choice; Automatic is for unattended hours.

- **Values**: `"off"` | `"ask"` | `"auto"`. Missing mode: `quotaFallbackEnabled: true` reads as `auto`, otherwise `off`. `off` and `auto` behave exactly as before this section. The setting is read live, never captured when a job starts.
- **Pause**: in `ask`, a job whose account is out of quota (before launch, at start, or mid-turn) stays unfinished as `Waiting` with a typed pending choice. No timeout, no automatic retry at the reset, no reroute, and no `max_wait_secs` failure. `await_jobs`/`job_status` tell the orchestrator that the user is deciding and that it must not re-delegate the task.
- **Choices**: any signed-in account of any provider with model and effort (a suggested model is preselected, never applied silently), wait for the reset, or cancel. Each target shows used percentage and reset time; one that is spent, signed out or unable to run the member is disabled with the reason. The choice is validated again in Rust when applied.
- **Scope**: this job only, or everything using the spent `(account, pool)` until it resets. The second also resolves other jobs already paused on it.
- **Mode changed while paused**: to `auto`, paused jobs go through the automatic resolver at once; if it finds no target they follow the existing `auto` outcome. To `off`, they follow the existing `off` outcome.
- **Safety**: section 4 and resolution 1 hold. A new account or provider means a new native session, never a resume id across accounts. If work may have been done, the new worker is told to inspect the existing state first and never blindly repeats the task; the user's explicit choice is what permits the move.
- **Restart**: a pending choice follows whatever unfinished jobs do today on app restart; it must not run by itself.
- **Order**: (1) workers in Rust + contracts, (2) UI and notification, (3) orchestrator chat using the same picker. Big Thing's coordinator keeps its present behaviour in `ask` (no automatic account move) until step 3.

### Step 1 status

- A done. Missing mode uses the legacy boolean. An explicit changed mode wins. An echoed mode with a changed legacy boolean is treated as a legacy toggle. For an explicit mode the legacy boolean is true only for Auto.
- B done. The job publishes a typed choice and waits on changes without a timer. MCP reports the choice while internal waiters still await completion.
- C done. Use `delegation_job_quota_targets` and `delegation_job_quota_resolve` with the pending choice id. Account-scope redirects are in memory until the source pool resets (the cooldown expiry is used when no reset is reported). The target is validated for each job and an invalid target leaves that job waiting for a fresh choice.
- D added focused tests for the three pause points, cancel, account scope, stale answers, both mode transitions, a fresh cross-provider session with inspect-first prompting, and settings precedence. Existing Off/Auto regression tests remain in place. Supervisor tests and desktop type-check with Cargo. Contracts and desktop pass `tsc --noEmit`. The full delegation binary passed all 39 tests after fixing follow-up revision lookup. It now uses the original team member as the lookup key and keeps the selected account and provider for the running session. Tests cover same-provider and cross-provider follow-ups, ordinary reuse, and rejection after a team configuration edit.

### Steps 2 and 3 status

- Step 2: Desktop options and the shared account/model picker are in place. Jobs on the same account are grouped beside the composer. Each choice gets one needs-input alert under the existing notification policy. The phone shows a read-only note.
- Step 3: In Ask, an exhausted chat opens the same picker immediately. Desktop lists and rechecks subscription targets through the shared Rust catalogue. A switch opens a fresh native session with the selected model, effort, context and team. It sends once if the actor proves the refusal was before work and the exact submitted prompt is still available in the renderer. Otherwise the user reviews and sends a draft. Waiting uses the existing reset scheduler. The phone is read-only and Big Thing keeps its current coordinator flow.
- Open jobs, including paused ones, block the handoff and stay attached to the original session. Once they finish, the team configuration follows the continuation. Job history stays with the original session.
