//! A session's team, and which worker a task goes to.
//!
//! The orchestrator is the session itself; the combo is everything it may
//! hand work to. It is plain data the user edits in the picker and can change
//! at any time: the next `delegate` reads whatever the combo says then.
//!
//! Routing is by the orchestrator's choice first (a named worker), then by
//! capability, then by headroom. A worker whose provider has said it is spent
//! is skipped, and among the rest the one whose account is least used wins,
//! so one subscription is not drained while another has room (goal G1 in
//! docs/research/multi-provider-viability.md).

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::agents::{
    Provider,
    events::{QuotaSnapshot, QuotaStatus},
};
use crate::storage::{Storage, StorageError};

/// Capabilities the picker offers. Free text is accepted too; these are the
/// ones the orchestrator's guidance explains.
pub const KNOWN_CAPABILITIES: [&str; 6] = ["code", "image", "fast", "review", "research", "ui"];

/// One worker the orchestrator may delegate to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkerSlot {
    /// Unique within the combo; what the orchestrator names it by.
    pub name: String,
    pub provider: Provider,
    /// A locally configured account. An absent value follows the existing account policy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_id: Option<String>,
    /// By the provider's own id; `None` is the account default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    /// What this worker is for (`code`, `image`, `fast`, …).
    #[serde(default)]
    pub capabilities: Vec<String>,
    /// A line for the orchestrator: when to use this worker.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// The user's own standing instructions for this worker, sent with every
    /// new task it is given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    /// None inherits the provider's setup; Some(empty) enables no optional resources.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resources: Option<crate::integrations::member_resources::ResourceSelection>,
}

/// How much of a worker's own instructions is sent with a task.
pub const WORKER_PROMPT_CHARS: usize = 4_000;

impl WorkerSlot {
    /// Whether it is a local image model: it makes one picture per task
    /// from a description and has no tools, chat or project brief.
    pub fn is_local_image(&self) -> bool {
        self.provider == Provider::Local && self.model.as_deref().is_some_and(crate::agents::local::images::is_image_model)
    }

    pub fn has(&self, capability: &str) -> bool {
        self.capabilities.iter().any(|own| own.eq_ignore_ascii_case(capability))
    }

    /// `Codex · gpt-6-luna · low`, for a report or an error.
    pub fn describe(&self) -> String {
        let mut text = self.provider.label().to_string();
        if let Some(model) = &self.model {
            text.push_str(" · ");
            text.push_str(model);
        }
        if let Some(effort) = &self.effort {
            text.push_str(" · ");
            text.push_str(effort);
        }
        text
    }
}

/// Who on a team may message the others directly (`chat_send`).
///
/// A local model runs sandboxed and offline; a message to a cloud member is
/// a way out of that, so local members are left out unless the team says
/// otherwise.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentChat {
    /// Nobody: members only report to the orchestrator.
    Off,
    /// Members on cloud providers. The default.
    #[default]
    Cloud,
    /// Everyone, local models included.
    All,
}

impl AgentChat {
    /// Whether a member on `provider` takes part.
    pub fn includes(self, provider: Provider) -> bool {
        match self {
            Self::Off => false,
            Self::Cloud => provider != Provider::Local,
            Self::All => true,
        }
    }

    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// The team behind one orchestrator session.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Combo {
    #[serde(default)]
    pub workers: Vec<WorkerSlot>,
    /// Whether the orchestrator may also start its own provider's subagents
    /// (Claude's `Agent`/`Task`, Codex's multi-agent). Off by default once
    /// there is a worker, so the combo is the truth about who works. Read
    /// when the session starts: the providers take it at launch only.
    #[serde(default)]
    pub native_subagents: bool,
    /// Who may use the team chat. Read at each message, so it can change
    /// while the session runs.
    #[serde(default, skip_serializing_if = "AgentChat::is_default")]
    pub agent_chat: AgentChat,
}

impl Combo {
    /// Names made unique and non-empty, blank capabilities dropped. What the
    /// picker sends is trusted to be close, not exact.
    pub fn normalized(mut self) -> Self {
        let mut seen: HashMap<String, usize> = HashMap::new();
        for (index, worker) in self.workers.iter_mut().enumerate() {
            let mut base = worker.name.trim().to_string();
            if base.is_empty() {
                base = worker.model.clone().unwrap_or_else(|| format!("{}-{}", worker.provider.as_str(), index + 1));
            }
            let count = seen.entry(base.to_ascii_lowercase()).or_insert(0);
            *count += 1;
            worker.name = if *count == 1 { base } else { format!("{base}-{count}") };
            worker.prompt = worker.prompt.take().map(|prompt| prompt.trim().chars().take(WORKER_PROMPT_CHARS).collect::<String>()).filter(|prompt| !prompt.is_empty());
            worker.capabilities.retain(|capability| !capability.trim().is_empty());
            for capability in &mut worker.capabilities {
                *capability = capability.trim().to_ascii_lowercase();
            }
        }
        self
    }

    /// Whether the orchestrator's native subagents are withheld: only when
    /// there is someone else to hand work to.
    pub fn withholds_native_subagents(&self) -> bool {
        !self.workers.is_empty() && !self.native_subagents
    }

    pub fn worker(&self, name: &str) -> Option<&WorkerSlot> {
        self.workers.iter().find(|worker| worker.name.eq_ignore_ascii_case(name.trim()))
    }
}

/// The provider and local account whose quota is being used.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct AccountKey {
    pub provider: Provider,
    pub id: String,
}

impl AccountKey {
    pub fn new(provider: Provider, id: impl Into<String>) -> Self {
        Self { provider, id: id.into() }
    }

    pub fn default_for(provider: Provider) -> Self {
        Self::new(provider, crate::agents::accounts::DEFAULT_ACCOUNT)
    }

    pub fn for_slot(slot: &WorkerSlot) -> Self {
        Self::new(slot.provider, slot.account_id.as_deref().unwrap_or(crate::agents::accounts::DEFAULT_ACCOUNT))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CooldownPool {
    Default,
    Gemini,
    #[serde(rename = "3p")]
    ThirdParty,
}

impl CooldownPool {
    pub const ALL: [Self; 3] = [Self::Default, Self::Gemini, Self::ThirdParty];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Gemini => "gemini",
            Self::ThirdParty => "3p",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Default => "",
            Self::Gemini => "Gemini",
            Self::ThirdParty => "Claude/GPT",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CooldownKey {
    pub provider: Provider,
    pub account_id: String,
    pub pool: CooldownPool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CooldownSource {
    Preventive,
    Reactive,
}

impl CooldownSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Preventive => "preventive",
            Self::Reactive => "reactive",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cooldown {
    pub until_unix_ms: u64,
    pub reason: String,
    pub source: CooldownSource,
    pub observed_at_unix_ms: u64,
}

impl Cooldown {
    fn is_spent(&self) -> bool {
        self.until_unix_ms > self.observed_at_unix_ms
    }

    fn precedence(&self) -> (u64, bool, CooldownSource, u64) {
        (self.observed_at_unix_ms, self.is_spent(), self.source, self.until_unix_ms)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct CooldownScope {
    pub provider: Option<Provider>,
    pub account_id: Option<String>,
    pub pool: Option<CooldownPool>,
}

impl CooldownScope {
    fn matches(&self, key: &CooldownKey) -> bool {
        self.provider.is_none_or(|provider| key.provider == provider)
            && self.account_id.as_ref().is_none_or(|id| key.account_id == *id)
            && self.pool.is_none_or(|pool| key.pool == pool)
    }
}

pub const UNKNOWN_RESET_TTL_MS: u64 = 15 * 60 * 1000;

impl CooldownKey {
    fn for_account(account: &AccountKey, pool: CooldownPool) -> Self {
        Self { provider: account.provider, account_id: account.id.clone(), pool }
    }
}

impl CooldownPool {
    pub(super) fn for_model(account: &AccountKey, model: Option<&str>) -> Self {
        match bucket_of(account.provider, model) {
            Some("3p-") => Self::ThirdParty,
            Some(_) => Self::Gemini,
            None => Self::Default,
        }
    }
}

/// The latest quota per account and capabilities with a separate limit.
#[derive(Debug, Default)]
pub struct QuotaBook {
    latest: HashMap<AccountKey, QuotaSnapshot>,
    blocked: HashMap<(AccountKey, String), u64>,
    cooldowns: HashMap<CooldownKey, Cooldown>,
    resets: HashMap<CooldownScope, u64>,
    storage: Option<Storage>,
}

impl QuotaBook {
    /// Owns the connection used for cooldowns. The live book is serialized
    /// independently of delegation state and the host's storage handle.
    pub fn with_storage(storage: Storage, now: u64) -> Result<Self, StorageError> {
        let cooldowns = storage.quota_cooldowns_load(now)?;
        Ok(Self { cooldowns: cooldowns.into_iter().collect(), storage: Some(storage), ..Self::default() })
    }

    pub(crate) fn routing_snapshot(&self, include_cooldowns: bool) -> Self {
        let cooldowns = if include_cooldowns { self.cooldowns.clone() } else { HashMap::new() };
        Self { latest: self.latest.clone(), blocked: self.blocked.clone(), cooldowns, ..Self::default() }
    }

    /// An until at or before observation time stands for a free pool.
    pub fn record_cooldown(&mut self, key: CooldownKey, cooldown: Cooldown) -> Result<(), StorageError> {
        if self.resets.iter().any(|(scope, reset)| scope.matches(&key) && cooldown.observed_at_unix_ms <= *reset)
            || self.cooldowns.get(&key).is_some_and(|existing| existing.precedence() >= cooldown.precedence())
        {
            return Ok(());
        }
        if let Some(storage) = &self.storage {
            if cooldown.is_spent() {
                storage.quota_cooldown_upsert(&key, &cooldown)?;
            } else if self.cooldowns.get(&key).is_some_and(Cooldown::is_spent) {
                storage.quota_cooldowns_delete(&CooldownScope {
                    provider: Some(key.provider), account_id: Some(key.account_id.clone()), pool: Some(key.pool),
                })?;
            }
        }
        self.cooldowns.insert(key, cooldown);
        Ok(())
    }

    pub fn cooldown_for(&self, account: &AccountKey, model: Option<&str>, now: u64) -> Option<&Cooldown> {
        let key = CooldownKey::for_account(account, CooldownPool::for_model(account, model));
        self.cooldowns.get(&key).filter(|cooldown| cooldown.is_spent() && cooldown.until_unix_ms > now)
    }

    pub fn active_cooldowns(&self, now: u64) -> Vec<(&CooldownKey, &Cooldown)> {
        let mut active: Vec<_> = self.cooldowns.iter()
            .filter(|(_, cooldown)| cooldown.is_spent() && cooldown.until_unix_ms > now)
            .collect();
        active.sort_unstable_by_key(|(key, _)| *key);
        active
    }

    pub fn reset_cooldowns(&mut self, scope: CooldownScope, now: u64) -> Result<(), StorageError> {
        if let Some(storage) = &self.storage {
            storage.quota_cooldowns_delete(&scope)?;
        }
        self.cooldowns.retain(|key, _| !scope.matches(key));
        // In-flight observations only exist in this process. Keep a watermark
        // even for an empty scope match so a first report cannot undo the reset.
        let watermark = self.resets.entry(scope).or_default();
        *watermark = (*watermark).max(now);
        Ok(())
    }

    /// Records a model-scoped refusal with its observation time and known reset.
    pub fn record_refusal(&mut self, account: &AccountKey, model: Option<&str>, reason: String, reset_unix_ms: Option<u64>, observed_at_unix_ms: u64) -> Result<(), StorageError> {
        self.record_cooldown(
            CooldownKey::for_account(account, CooldownPool::for_model(account, model)),
            Cooldown {
                until_unix_ms: reset_unix_ms.filter(|until| *until > observed_at_unix_ms)
                    .unwrap_or_else(|| observed_at_unix_ms.saturating_add(UNKNOWN_RESET_TTL_MS)),
                reason,
                source: CooldownSource::Reactive,
                observed_at_unix_ms,
            },
        )
    }

    /// Keeps the newer of two reports for an account.
    pub fn note(&mut self, account: AccountKey, snapshot: QuotaSnapshot) {
        if account.provider == snapshot.provider {
            let pools: &[(CooldownPool, Option<&str>)] = if account.provider == Provider::Gemini {
                &[(CooldownPool::Gemini, Some("gemini-")), (CooldownPool::ThirdParty, Some("3p-"))]
            } else {
                &[(CooldownPool::Default, None)]
            };
            for &(pool, prefix) in pools {
                if let Some(cooldown) = observed_cooldown(&snapshot, prefix)
                    && let Err(error) = self.record_cooldown(CooldownKey::for_account(&account, pool), cooldown)
                {
                    tracing::warn!(%error, "could not record quota observation");
                }
            }
        }
        self.note_snapshot(account, snapshot);
    }

    fn note_snapshot(&mut self, account: AccountKey, snapshot: QuotaSnapshot) {
        match self.latest.get(&account) {
            Some(existing) if existing.observed_at_unix_ms > snapshot.observed_at_unix_ms => {}
            _ => {
                self.latest.insert(account, snapshot);
            }
        }
    }

    /// Marks an account spent now, from a turn that failed as a rate limit
    /// before any quota report said so.
    pub fn note_refusal(&mut self, account: &AccountKey, now_unix_ms: u64) {
        self.note_refusal_for_model(account, None, now_unix_ms);
    }

    pub fn note_refusal_for_model(&mut self, account: &AccountKey, model: Option<&str>, now_unix_ms: u64) {
        self.note_refusal_with_reset(account, model, None, now_unix_ms);
    }

    pub(crate) fn note_refusal_with_reset(&mut self, account: &AccountKey, model: Option<&str>, reset_unix_ms: Option<u64>, now_unix_ms: u64) {
        let windows = self.latest.get(account).map(|snapshot| snapshot.windows.clone()).unwrap_or_default();
        let snapshot = QuotaSnapshot { provider: account.provider, status: QuotaStatus::Rejected, windows, plan: None, observed_at_unix_ms: now_unix_ms };
        let reset = reset_unix_ms.or_else(|| match bucket_of(account.provider, model) {
            Some(prefix) => full_window_reset(&snapshot, Some(prefix), now_unix_ms).flatten(),
            None => snapshot.available_again_at().map(|reset| reset.saturating_mul(1000)),
        });
        if let Err(error) = self.record_refusal(account, model, "Rate limit".into(), reset, now_unix_ms) {
            tracing::warn!(%error, "could not record quota cooldown");
        }
        self.note_snapshot(account.clone(), snapshot);
    }

    pub fn get(&self, account: &AccountKey) -> Option<&QuotaSnapshot> {
        self.latest.get(account)
    }

    /// Records that an account cannot do one capability until `until`.
    pub fn block_capability(&mut self, account: &AccountKey, capability: &str, until_unix_ms: u64) {
        self.blocked.insert((account.clone(), capability.to_ascii_lowercase()), until_unix_ms);
    }

    /// Until when an account cannot do a capability, if it cannot now.
    pub fn capability_blocked(&self, account: &AccountKey, capability: &str, now_unix_ms: u64) -> Option<u64> {
        self.blocked.get(&(account.clone(), capability.to_ascii_lowercase())).copied().filter(|until| *until > now_unix_ms)
    }

    /// When the account is usable again, for a spent one: in milliseconds.
    pub fn available_again_ms(&self, account: &AccountKey, now_unix_ms: u64) -> Option<u64> {
        if !self.is_spent(account, now_unix_ms) {
            return None;
        }
        self.latest.get(account).and_then(QuotaSnapshot::available_again_at).map(|reset| reset.saturating_mul(1000))
    }

    /// Whether the account is spent at `now`: it said so, and the reset it
    /// named (if any) has not passed.
    pub fn is_spent(&self, account: &AccountKey, now_unix_ms: u64) -> bool {
        let Some(snapshot) = self.latest.get(account) else { return false };
        if snapshot.status != QuotaStatus::Rejected {
            return false;
        }
        match snapshot.available_again_at() {
            Some(reset) => reset.saturating_mul(1000) > now_unix_ms,
            None => true,
        }
    }

    /// How much of the account's tightest window is used, 0–100; 0 when it
    /// has not said.
    pub fn pressure(&self, account: &AccountKey) -> f64 {
        self.pressure_for(account, None)
    }

    /// Whether a worker running `model` on `account` is out of quota at
    /// `now`, and until when (milliseconds; `None` inside when no reset was
    /// named). The whole account when it said it is spent; for Antigravity,
    /// also the bucket `model` draws on, which fills on its own.
    pub fn spent_for(&self, account: &AccountKey, model: Option<&str>, now_unix_ms: u64) -> Option<Option<u64>> {
        if self.is_spent(account, now_unix_ms) {
            return Some(self.latest.get(account).and_then(QuotaSnapshot::available_again_at).map(|reset| reset.saturating_mul(1000)));
        }
        let bucket = bucket_of(account.provider, model)?;
        let snapshot = self.latest.get(account)?;
        full_window_reset(snapshot, Some(bucket), now_unix_ms)
    }

    pub(super) fn reset_for(&self, account: &AccountKey, model: Option<&str>) -> Option<u64> {
        let bucket = bucket_of(account.provider, model);
        self.get(account)?.windows.iter()
            .filter(|window| bucket.is_none_or(|prefix| window.kind.starts_with(prefix)))
            .filter_map(|window| window.resets_at.map(|reset| reset.saturating_mul(1000)))
            .filter(|reset| *reset > super::jobs::now_unix_ms())
            .min()
    }

    /// `pressure`, counting only the windows `model` draws on.
    pub fn pressure_for(&self, account: &AccountKey, model: Option<&str>) -> f64 {
        self.usage_for(account, model).unwrap_or(0.0).max(0.0)
    }

    pub(super) fn usage_for(&self, account: &AccountKey, model: Option<&str>) -> Option<f64> {
        let bucket = bucket_of(account.provider, model);
        self.latest.get(account)?.windows.iter()
            .filter(|window| bucket.is_none_or(|prefix| window.kind.starts_with(prefix)))
            .filter_map(|window| window.used_percent)
            .reduce(f64::max)
    }
}

/// Whether any matching window is still full, and, once all reset times
/// are known, the latest of those resets.
fn full_window_reset(snapshot: &QuotaSnapshot, prefix: Option<&str>, now: u64) -> Option<Option<u64>> {
    let mut full = snapshot.windows.iter()
        .filter(|window| prefix.is_none_or(|prefix| window.kind.starts_with(prefix)) && window.used_percent.is_some_and(|used| used >= 100.0))
        .map(|window| window.resets_at.map(|reset| reset.saturating_mul(1000)))
        .filter(|reset| reset.is_none_or(|at| at > now));
    let first = full.next()?;
    Some(full.fold(first, |latest, reset| latest.zip(reset).map(|(a, b)| a.max(b))))
}

fn observed_cooldown(snapshot: &QuotaSnapshot, prefix: Option<&str>) -> Option<Cooldown> {
    let observed_at_unix_ms = snapshot.observed_at_unix_ms;
    let reset = if snapshot.status == QuotaStatus::Rejected {
        Some(snapshot.available_again_at().map(|reset| reset.saturating_mul(1000)))
    } else {
        if let Some(prefix) = prefix
            && !snapshot.windows.iter().any(|window| window.kind.starts_with(prefix) && window.used_percent.is_some())
        {
            return None;
        }
        full_window_reset(snapshot, prefix, observed_at_unix_ms)
    };
    let until_unix_ms = match reset {
        Some(Some(until)) => until,
        Some(None) => observed_at_unix_ms.saturating_add(UNKNOWN_RESET_TTL_MS),
        None => observed_at_unix_ms,
    };
    Some(Cooldown { until_unix_ms, reason: "Quota exhausted".into(), source: CooldownSource::Reactive, observed_at_unix_ms })
}

/// The quota bucket a model draws on, for a provider that splits one
/// account's quota by model family. Antigravity reports "gemini-…" windows
/// for its own models and "3p-…" windows for the Claude and GPT models it
/// hosts; a full one stops only the models it counts. No model means agy's
/// default, a Gemini model.
fn bucket_of(provider: Provider, model: Option<&str>) -> Option<&'static str> {
    if provider != Provider::Gemini {
        return None;
    }
    let model = model.unwrap_or_default().trim().to_ascii_lowercase();
    Some(if model.starts_with("claude") || model.starts_with("gpt") { "3p-" } else { "gemini-" })
}

/// Where a task goes, and why.
#[derive(Debug, Clone, PartialEq)]
pub struct Route {
    pub slot: WorkerSlot,
    pub account: AccountKey,
    /// Set when the worker asked for was passed over, with the reason.
    pub rerouted_from: Option<String>,
}

/// Picks the worker for a task.
///
/// - A named worker is used unless its account is spent; then another
///   worker with one of its capabilities is found instead, and the result
///   says so.
/// - Otherwise the workers with the capability asked for (all of them when
///   none is asked for) are ranked by headroom.
/// - `exclude` names accounts to skip, for a retry after a refusal.
pub fn route(combo: &Combo, worker: Option<&str>, capability: Option<&str>, quotas: &QuotaBook, exclude: &[AccountKey], now_unix_ms: u64, account_for: impl Fn(&WorkerSlot) -> AccountKey) -> Result<Route, String> {
    route_with(combo, worker, capability, quotas, exclude, &[], now_unix_ms, account_for)
}

/// [`route`], also passing over members that cannot start with the
/// configuration saved for them. `blocked` holds `(worker name, reason)`.
/// A worker asked for by name that cannot start is refused with its reason,
/// not silently replaced: a member with its own resources is not
/// interchangeable with another, unlike one that is only out of quota.
#[allow(clippy::too_many_arguments)]
pub fn route_with(combo: &Combo, worker: Option<&str>, capability: Option<&str>, quotas: &QuotaBook, exclude: &[AccountKey], blocked: &[(String, String)], now_unix_ms: u64, account_for: impl Fn(&WorkerSlot) -> AccountKey) -> Result<Route, String> {
    if combo.workers.is_empty() {
        return Err("This session has no workers. The user adds them in ThingMaker's team panel; until then, do the work yourself.".into());
    }
    let wanted = capability.filter(|capability| !capability.trim().is_empty());
    let block_of = |slot: &WorkerSlot| blocked.iter().find(|(name, _)| *name == slot.name).map(|(_, reason)| reason.as_str());
    let usable = |slot: &WorkerSlot| {
        let account = account_for(slot);
        block_of(slot).is_none()
            && !exclude.contains(&account)
            && quotas.spent_for(&account, slot.model.as_deref(), now_unix_ms).is_none()
            && wanted.is_none_or(|capability| quotas.capability_blocked(&account, capability, now_unix_ms).is_none())
    };
    // A picture goes to Codex's own image model first and to a local image
    // model last: local pictures are free but slower and plainer, so they
    // are made when asked for by name or when nobody else can take one.
    let pictures = wanted.is_some_and(|capability| capability.trim().eq_ignore_ascii_case("image"));
    let tier = |slot: &WorkerSlot| -> u8 {
        if !pictures || slot.provider == Provider::Codex {
            0
        } else if slot.is_local_image() {
            2
        } else {
            1
        }
    };
    let rank = |candidates: Vec<&WorkerSlot>| -> Option<WorkerSlot> {
        let mut ordered: Vec<(usize, &WorkerSlot)> = candidates.into_iter().enumerate().collect();
        // Stable: equal pressure keeps the user's order.
        ordered.sort_by(|(a_index, a), (b_index, b)| {
            tier(a)
                .cmp(&tier(b))
                .then(
                    quotas
                        .pressure_for(&account_for(a), a.model.as_deref())
                        .partial_cmp(&quotas.pressure_for(&account_for(b), b.model.as_deref()))
                        .unwrap_or(std::cmp::Ordering::Equal),
                )
                .then(a_index.cmp(b_index))
        });
        ordered.first().map(|(_, slot)| (*slot).clone())
    };
    let spent_note = |slot: &WorkerSlot| {
        let account = account_for(slot);
        if let Some(capability) = wanted
            && let Some(until) = quotas.capability_blocked(&account, capability, now_unix_ms)
        {
            return format!("{}'s {capability} limit is spent until {}", slot.provider.label(), format_reset(until / 1000));
        }
        spent_reason(quotas, &account, slot, now_unix_ms)
    };

    if let Some(name) = worker.filter(|name| !name.trim().is_empty()) {
        let Some(named) = combo.worker(name) else {
            let names: Vec<&str> = combo.workers.iter().map(|worker| worker.name.as_str()).collect();
            return Err(format!("No worker is called {name:?}. The team is: {}.", names.join(", ")));
        };
        if let Some(reason) = block_of(named) {
            return Err(format!("{} cannot take the task: it cannot start. {reason}", named.name));
        }
        if usable(named) {
            return Ok(Route { account: account_for(named), slot: named.clone(), rerouted_from: None });
        }
        let reason = if exclude.contains(&account_for(named)) { format!("{} refused the task", named.provider.label()) } else { spent_note(named) };
        let alternatives: Vec<&WorkerSlot> = combo
            .workers
            .iter()
            .filter(|slot| slot.name != named.name && usable(slot))
            .filter(|slot| named.capabilities.is_empty() || named.capabilities.iter().any(|capability| slot.has(capability)))
            .collect();
        return match rank(alternatives) {
            Some(slot) => Ok(Route { account: account_for(&slot), rerouted_from: Some(format!("{} ({reason})", named.name)), slot }),
            None => Err(format!("{} cannot take the task: {reason}, and no other worker has its capabilities.", named.name)),
        };
    }

    let candidates: Vec<&WorkerSlot> = match capability.filter(|capability| !capability.trim().is_empty()) {
        Some(capability) => {
            let fit: Vec<&WorkerSlot> = combo.workers.iter().filter(|slot| slot.has(capability)).collect();
            if fit.is_empty() {
                let names: Vec<String> = combo.workers.iter().map(|worker| format!("{} [{}]", worker.name, worker.capabilities.join(", "))).collect();
                return Err(format!("No worker has the capability {capability:?}. The team is: {}.", names.join("; ")));
            }
            fit
        }
        None => combo.workers.iter().collect(),
    };
    let open: Vec<&WorkerSlot> = candidates.iter().copied().filter(|slot| usable(slot)).collect();
    match rank(open) {
        Some(slot) => Ok(Route { account: account_for(&slot), slot, rerouted_from: None }),
        None => {
            let reasons: Vec<String> = candidates
                .iter()
                .map(|slot| match block_of(slot) {
                    Some(reason) => format!("{}: cannot start ({reason})", slot.name),
                    None => format!("{}: {}", slot.name, spent_note(slot)),
                })
                .collect();
            // A reset helps only a worker held back by its quota.
            if candidates.iter().all(|slot| block_of(slot).is_some()) {
                return Err(format!("Every worker that fits cannot start ({}). Do the task yourself, or ask the user to fix their configuration.", reasons.join("; ")));
            }
            Err(format!("Every worker that fits is unavailable ({}). Do the task yourself or wait for a reset.", reasons.join("; ")))
        }
    }
}

/// Why a worker cannot work now, for a spent one, as the orchestrator reads it.
pub fn spent_reason(quotas: &QuotaBook, account: &AccountKey, slot: &WorkerSlot, now_unix_ms: u64) -> String {
    format!("the {} account is {}", slot.provider.label(), spent_detail(quotas, account, slot, now_unix_ms))
}

/// "out of quota", with the model when only its bucket is full and the reset
/// when one was named.
pub fn spent_detail(quotas: &QuotaBook, account: &AccountKey, slot: &WorkerSlot, now_unix_ms: u64) -> String {
    let until = quotas.spent_for(account, slot.model.as_deref(), now_unix_ms).flatten();
    let when = until.map(|reset| format!(" until {}", format_reset(reset / 1000))).unwrap_or_default();
    if quotas.is_spent(account, now_unix_ms) {
        format!("out of quota{when}")
    } else {
        format!("out of quota for {}{when}", slot.model.as_deref().unwrap_or("its default model"))
    }
}

/// A reset time as the orchestrator reads it: UTC, to the minute.
pub fn format_reset(unix_seconds: u64) -> String {
    let days = unix_seconds / 86_400;
    let seconds = unix_seconds % 86_400;
    let (year, month, day) = civil_from_days(days as i64);
    format!("{year:04}-{month:02}-{day:02} {:02}:{:02} UTC", seconds / 3600, (seconds % 3600) / 60)
}

/// Howard Hinnant's days-to-civil.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::events::QuotaWindow;

    fn slot(name: &str, provider: Provider, capabilities: &[&str]) -> WorkerSlot {
        WorkerSlot {
            name: name.into(),
            provider,
            account_id: None,
            model: None,
            effort: None,
            capabilities: capabilities.iter().map(|c| c.to_string()).collect(),
            note: None,
            prompt: None, resources: None,
        }
    }

    fn quota(provider: Provider, status: QuotaStatus, used: f64, resets_at: u64) -> QuotaSnapshot {
        QuotaSnapshot {
            provider,
            status,
            windows: vec![QuotaWindow { kind: "primary".into(), used_percent: Some(used), window_minutes: Some(300), resets_at: Some(resets_at) }],
            plan: None,
            observed_at_unix_ms: 1,
        }
    }

    fn team() -> Combo {
        Combo {
            workers: vec![slot("sonnet", Provider::Claude, &["code", "review"]), slot("luna", Provider::Codex, &["image", "fast", "code"])],
            native_subagents: false,
            ..Default::default()
        }
    }

    #[test]
    fn cooldown_observations_and_manual_resets_have_stable_precedence() {
        let mut book = QuotaBook::default();
        let account = AccountKey::new(Provider::Claude, "work");
        let key = CooldownKey::for_account(&account, CooldownPool::Default);
        let free = |now| Cooldown {
            until_unix_ms: now, reason: String::new(), source: CooldownSource::Reactive, observed_at_unix_ms: now,
        };
        book.record_cooldown(key.clone(), free(10)).unwrap();
        book.note_refusal(&account, 10);
        book.record_cooldown(key.clone(), free(10)).unwrap();
        book.record_refusal(&account, None, "stale".into(), Some(20), 9).unwrap();
        assert_eq!(book.cooldown_for(&account, None, 15).unwrap().until_unix_ms, 10 + UNKNOWN_RESET_TTL_MS);
        assert!(book.cooldown_for(&account, None, 10 + UNKNOWN_RESET_TTL_MS).is_none());
        book.record_cooldown(key, free(16)).unwrap();
        assert!(book.cooldown_for(&account, None, 17).is_none());

        book.reset_cooldowns(CooldownScope { provider: Some(account.provider), ..Default::default() }, 30).unwrap();
        let unseen = AccountKey::new(account.provider, "unseen");
        let other_provider = AccountKey::new(Provider::Codex, "unseen");
        book.note_refusal(&unseen, 30);
        book.note_refusal(&other_provider, 29);
        assert!(book.cooldown_for(&unseen, None, 31).is_none());
        assert!(book.cooldown_for(&other_provider, None, 31).is_some());
        book.note_refusal(&unseen, 31);
        assert!(book.cooldown_for(&unseen, None, 31).is_some());
    }

    #[test]
    fn quota_cooldowns_survive_reopen_and_prune_expired_rows() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("quota.db");
        let account = AccountKey::new(Provider::Gemini, "work");
        {
            let mut book = QuotaBook::with_storage(Storage::open(&path).unwrap(), 0).unwrap();
            book.record_refusal(&account, Some("gemini-pro"), "expired".into(), Some(20), 10).unwrap();
            book.record_refusal(&account, Some("gpt-model"), "old".into(), Some(25), 10).unwrap();
            book.record_refusal(&account, Some("claude-model"), "active".into(), Some(30), 11).unwrap();
        }
        let mut book = QuotaBook::with_storage(Storage::open(&path).unwrap(), 20).unwrap();
        assert_eq!(book.active_cooldowns(20).len(), 1);
        assert_eq!(book.cooldown_for(&account, Some("gpt-model"), 20).unwrap(),
            &Cooldown { until_unix_ms: 30, reason: "active".into(), source: CooldownSource::Reactive, observed_at_unix_ms: 11 });
        let storage = Storage::open(&path).unwrap();
        assert_eq!(storage.quota_cooldowns_load(0).unwrap().len(), 1, "expired row was deleted");
        book.reset_cooldowns(CooldownScope { account_id: Some(account.id.clone()), pool: Some(CooldownPool::Gemini), ..Default::default() }, 20).unwrap();
        assert_eq!(book.active_cooldowns(20).len(), 1);
        book.reset_cooldowns(CooldownScope::default(), 21).unwrap();
        assert!(book.active_cooldowns(21).is_empty());
        assert!(storage.quota_cooldowns_load(0).unwrap().is_empty());
    }

    #[test]
    fn gemini_observations_and_refusals_only_cool_their_pool() {
        let account = AccountKey::new(Provider::Gemini, "work");
        let other = AccountKey::new(Provider::Gemini, "personal");
        for ((pool, blocked), (other_pool, available)) in [
            (("3p", "CLAUDE-opus"), ("gemini", "gemini-pro")),
            (("gemini", "gemini-pro"), ("3p", "gpt-model")),
        ] {
            let mut book = QuotaBook::default();
            book.note(account.clone(), QuotaSnapshot {
                provider: account.provider, status: QuotaStatus::Warning, plan: None, observed_at_unix_ms: 10,
                windows: [(pool, 100.0), (other_pool, 0.0)].into_iter().map(|(pool, used)| QuotaWindow {
                    kind: format!("{pool}-weekly"), used_percent: Some(used), window_minutes: None, resets_at: Some(2),
                }).collect(),
            });
            assert!(book.cooldown_for(&account, Some(blocked), 500).is_some());
            assert!(book.cooldown_for(&account, Some(available), 500).is_none());
            assert!(book.cooldown_for(&other, Some(blocked), 500).is_none());
            book.note_refusal_for_model(&account, Some(blocked), 900);
            assert!(book.cooldown_for(&account, Some(available), 999).is_none());
            assert_eq!(book.cooldown_for(&account, Some(blocked), 999).unwrap().until_unix_ms, 2000);
            assert!(book.cooldown_for(&account, Some(blocked), 2000).is_none());
        }
    }

    #[test]
    fn a_spent_account_does_not_block_another_account_of_the_same_provider() {
        let mut first = slot("claude-a", Provider::Claude, &["code"]);
        first.account_id = Some("account-a".into());
        let mut second = slot("claude-b", Provider::Claude, &["code"]);
        second.account_id = Some("account-b".into());
        let first_key = AccountKey::for_slot(&first);
        let second_key = AccountKey::for_slot(&second);
        let team = Combo { workers: vec![first, second], ..Default::default() };
        let mut quotas = QuotaBook::default();
        quotas.note(first_key.clone(), quota(Provider::Claude, QuotaStatus::Rejected, 100.0, 60));
        quotas.note(second_key.clone(), quota(Provider::Claude, QuotaStatus::Allowed, 15.0, 60));
        let picked = route(&team, Some("claude-a"), None, &quotas, &[], 1_000, AccountKey::for_slot).unwrap();
        assert_eq!(picked.account, second_key);
        assert_eq!(picked.slot.name, "claude-b");
        assert_eq!(quotas.pressure(&second_key), 15.0);
        quotas.block_capability(&first_key, "code", 90_000);
        assert_eq!(quotas.capability_blocked(&second_key, "code", 1_000), None);
        let retry = route(&team, Some("claude-a"), None, &QuotaBook::default(), &[first_key], 1_000, AccountKey::for_slot).unwrap();
        assert_eq!(retry.account, second_key);
    }

    #[test]
    fn a_named_worker_is_used_and_a_capability_finds_its_workers() {
        let quotas = QuotaBook::default();
        assert_eq!(route(&team(), Some("LUNA"), None, &quotas, &[], 0, AccountKey::for_slot).unwrap().slot.name, "luna");
        assert_eq!(route(&team(), None, Some("image"), &quotas, &[], 0, AccountKey::for_slot).unwrap().slot.name, "luna");
        assert_eq!(route(&team(), None, Some("review"), &quotas, &[], 0, AccountKey::for_slot).unwrap().slot.name, "sonnet");
        let unknown = route(&team(), Some("gemini"), None, &quotas, &[], 0, AccountKey::for_slot).unwrap_err();
        assert!(unknown.contains("sonnet, luna"), "{unknown}");
        assert!(route(&team(), None, Some("audio"), &quotas, &[], 0, AccountKey::for_slot).unwrap_err().contains("luna [image, fast, code]"));
        assert!(route(&Combo::default(), None, None, &quotas, &[], 0, AccountKey::for_slot).unwrap_err().contains("no workers"));
    }

    #[test]
    fn the_least_used_account_takes_the_work_and_a_spent_one_is_passed_over() {
        let mut quotas = QuotaBook::default();
        quotas.note(AccountKey::new(Provider::Claude, "default"), quota(Provider::Claude, QuotaStatus::Allowed, 80.0, 10_000));
        quotas.note(AccountKey::new(Provider::Codex, "default"), quota(Provider::Codex, QuotaStatus::Allowed, 10.0, 10_000));
        assert_eq!(route(&team(), None, Some("code"), &quotas, &[], 0, AccountKey::for_slot).unwrap().slot.name, "luna", "spread: Codex has more room");

        quotas.note(AccountKey::new(Provider::Codex, "default"), QuotaSnapshot { observed_at_unix_ms: 2, ..quota(Provider::Codex, QuotaStatus::Rejected, 100.0, 10_000) });
        let rerouted = route(&team(), Some("luna"), None, &quotas, &[], 5_000_000, AccountKey::for_slot).unwrap();
        assert_eq!(rerouted.slot.name, "sonnet");
        assert!(rerouted.rerouted_from.unwrap().contains("the Codex account is out of quota until 1970-01-01 02:46 UTC"));
        // Nobody else can make images.
        let error = route(&team(), None, Some("image"), &quotas, &[], 5_000_000, AccountKey::for_slot).unwrap_err();
        assert!(error.contains("luna: the Codex account is out of quota"), "{error}");
        // Once the window has reset, Codex is back.
        assert_eq!(route(&team(), None, Some("image"), &quotas, &[], 10_000_001, AccountKey::for_slot).unwrap().slot.name, "luna");
        // A refusal the stream reported excludes the provider for the retry.
        let retry = route(&team(), None, Some("code"), &QuotaBook::default(), &[AccountKey::new(Provider::Claude, "default")], 0, AccountKey::for_slot).unwrap();
        assert_eq!(retry.slot.name, "luna");
    }

    #[test]
    fn a_picture_goes_to_codex_first_and_to_a_local_image_model_last() {
        let artist = WorkerSlot { model: Some("@image/flux2-klein-4b".into()), ..slot("local-artist", Provider::Local, &["image"]) };
        let combo = Combo {
            workers: vec![artist.clone(), slot("claude-artist", Provider::Claude, &["image", "ui"]), slot("luna", Provider::Codex, &["image"])],
            native_subagents: false,
            ..Default::default()
        };
        // Codex's account is the busier one, yet it still takes the picture.
        let mut quotas = QuotaBook::default();
        quotas.note(AccountKey::default_for(Provider::Codex), quota(Provider::Codex, QuotaStatus::Allowed, 90.0, 10_000));
        assert!(artist.is_local_image());
        assert_eq!(route(&combo, None, Some("Image"), &quotas, &[], 0, AccountKey::for_slot).unwrap().slot.name, "luna");
        // Codex's image limit spent: another agent, then the local model.
        quotas.block_capability(&AccountKey::default_for(Provider::Codex), "image", 10_000);
        assert_eq!(route(&combo, None, Some("image"), &quotas, &[], 5_000, AccountKey::for_slot).unwrap().slot.name, "claude-artist");
        assert_eq!(route(&combo, None, Some("image"), &quotas, &[AccountKey::default_for(Provider::Claude)], 5_000, AccountKey::for_slot).unwrap().slot.name, "local-artist");
        // Asked for by name, the local model takes it.
        assert_eq!(route(&combo, Some("local-artist"), None, &QuotaBook::default(), &[], 0, AccountKey::for_slot).unwrap().slot.name, "local-artist");
        // Other work keeps the plain order by headroom.
        assert_eq!(route(&combo, None, Some("ui"), &QuotaBook::default(), &[], 0, AccountKey::for_slot).unwrap().slot.name, "claude-artist");
    }

    #[test]
    fn a_member_that_cannot_start_is_never_chosen_and_never_waited_for() {
        let combo = Combo { workers: vec![slot("flash", Provider::Gemini, &["code"]), slot("sonnet", Provider::Claude, &["code"])], native_subagents: false, ..Default::default() };
        let blocked = [("flash".to_string(), "Not on this computer.".to_string())];
        let quotas = QuotaBook::default();
        let pick = |worker, capability, quotas: &QuotaBook, blocked: &[(String, String)], now| route_with(&combo, worker, capability, quotas, &[], blocked, now, AccountKey::for_slot);
        // By capability: the other member takes it, though flash is listed first.
        assert_eq!(pick(None, Some("code"), &quotas, &blocked, 0).unwrap().slot.name, "sonnet");
        assert_eq!(pick(None, Some("code"), &quotas, &[], 0).unwrap().slot.name, "flash");
        // By name: refused with the reason, not rerouted to a member with other resources.
        let refused = pick(Some("FLASH"), None, &quotas, &blocked, 0).unwrap_err();
        assert!(refused.contains("flash cannot take the task") && refused.contains("Not on this computer."), "{refused}");
        // When every fitting member is blocked the error says why, not "wait for a reset".
        let all = [blocked[0].clone(), ("sonnet".to_string(), "Not configured.".to_string())];
        let error = pick(None, Some("code"), &quotas, &all, 0).unwrap_err();
        assert!(error.starts_with("Every worker that fits cannot start") && error.contains("sonnet: cannot start (Not configured.)") && !error.contains("wait for a reset"), "{error}");
        // One held back by quota alone keeps the old advice.
        let mut spent = QuotaBook::default();
        spent.note(AccountKey::new(Provider::Claude, "default"), quota(Provider::Claude, QuotaStatus::Rejected, 100.0, 10_000));
        let mixed = pick(None, Some("code"), &spent, &blocked, 5_000_000).unwrap_err();
        assert!(mixed.contains("wait for a reset") && mixed.contains("flash: cannot start"), "{mixed}");
    }

    #[test]
    fn a_capability_with_its_own_limit_is_routed_around_until_it_lifts() {
        let mut quotas = QuotaBook::default();
        quotas.block_capability(&AccountKey::new(Provider::Codex, "default"), "Image", 10_000);
        let error = route(&team(), None, Some("image"), &quotas, &[], 5_000, AccountKey::for_slot).unwrap_err();
        assert!(error.contains("Codex's image limit is spent until"), "{error}");
        // Codex still takes code; only images are limited.
        assert_eq!(route(&team(), Some("luna"), None, &quotas, &[], 5_000, AccountKey::for_slot).unwrap().slot.name, "luna");
        assert_eq!(quotas.capability_blocked(&AccountKey::new(Provider::Codex, "default"), "image", 5_000), Some(10_000));
        assert_eq!(route(&team(), None, Some("image"), &quotas, &[], 10_001, AccountKey::for_slot).unwrap().slot.name, "luna", "lifted");
    }

    #[test]
    fn a_combo_is_tidied_before_it_is_kept() {
        let combo = Combo {
            workers: vec![
                WorkerSlot { account_id: None, model: Some("gpt-6-luna".into()), ..slot(" ", Provider::Codex, &[" Image ", ""]) },
                slot("luna", Provider::Codex, &[]),
                slot("coder", Provider::Claude, &[]),
            ],
            native_subagents: false,
            ..Default::default()
        }
        .normalized();
        let names: Vec<&str> = combo.workers.iter().map(|w| w.name.as_str()).collect();
        assert_eq!(names, ["gpt-6-luna", "luna", "coder"]);
        assert_eq!(combo.workers[0].capabilities, ["image"]);
        let doubled = Combo { workers: vec![slot("a", Provider::Codex, &[]), slot("A", Provider::Claude, &[])], native_subagents: true, ..Default::default() }.normalized();
        assert_eq!(doubled.workers[1].name, "A-2");
        assert!(!doubled.withholds_native_subagents());
        assert!(combo.withholds_native_subagents());
        assert!(!Combo::default().withholds_native_subagents(), "nobody to delegate to: native subagents stay");
        assert_eq!(format_reset(1_790_785_099), "2026-09-30 16:18 UTC");
    }

    #[test]
    fn agent_chat_leaves_local_members_out_unless_the_team_asks() {
        assert!(AgentChat::default().includes(Provider::Claude) && AgentChat::default().includes(Provider::Gemini));
        assert!(!AgentChat::default().includes(Provider::Local), "a sandboxed model gets no channel to a cloud agent by default");
        assert!(AgentChat::All.includes(Provider::Local));
        assert!(!AgentChat::Off.includes(Provider::Codex));
        // A team saved before the setting existed reads as the default, and
        // the default is not written back.
        let old: Combo = serde_json::from_str(r#"{"workers":[],"nativeSubagents":false}"#).unwrap();
        assert_eq!(old.agent_chat, AgentChat::Cloud);
        assert_eq!(serde_json::to_string(&old).unwrap(), r#"{"workers":[],"nativeSubagents":false}"#);
        let all = Combo { agent_chat: AgentChat::All, ..Combo::default() };
        assert_eq!(serde_json::to_value(&all).unwrap()["agentChat"], "all");
        assert_eq!(serde_json::from_value::<Combo>(serde_json::to_value(&all).unwrap()).unwrap(), all);
    }

    #[test]
    fn a_full_antigravity_bucket_stops_only_the_models_it_counts() {
        let account = AccountKey::new(Provider::Gemini, "default");
        let window = |kind: &str, used: f64, resets_at: u64| QuotaWindow { kind: kind.into(), used_percent: Some(used), window_minutes: Some(10080), resets_at: Some(resets_at) };
        let mut quotas = QuotaBook::default();
        quotas.note(account.clone(), QuotaSnapshot {
            provider: Provider::Gemini,
            // A full bucket is a warning to the account as a whole.
            status: QuotaStatus::Warning,
            windows: vec![window("gemini-weekly", 40.0, 9_000), window("3p-weekly", 100.0, 5_000)],
            plan: None,
            observed_at_unix_ms: 1,
        });
        let mut hosted = slot("opus-on-agy", Provider::Gemini, &["code"]);
        hosted.model = Some("claude-opus-4-6-thinking".into());
        let mut native = slot("pro", Provider::Gemini, &["code"]);
        native.model = Some("gemini-3.1-pro-high".into());
        let default_model = slot("agy", Provider::Gemini, &["code"]);

        assert_eq!(quotas.spent_for(&account, hosted.model.as_deref(), 1_000), Some(Some(5_000_000)));
        assert_eq!(quotas.spent_for(&account, native.model.as_deref(), 1_000), None);
        assert_eq!(quotas.spent_for(&account, None, 1_000), None, "agy's default is a Gemini model");
        assert_eq!(quotas.spent_for(&account, hosted.model.as_deref(), 5_000_001), None, "the bucket reset");
        assert_eq!(quotas.pressure_for(&account, native.model.as_deref()), 40.0);
        assert!(spent_reason(&quotas, &account, &hosted, 1_000).contains("out of quota for claude-opus-4-6-thinking until"));

        let team = Combo { workers: vec![hosted, native, default_model], ..Default::default() };
        let rerouted = route(&team, Some("opus-on-agy"), None, &quotas, &[], 1_000, AccountKey::for_slot).unwrap();
        assert_eq!(rerouted.slot.name, "pro");
        assert!(rerouted.rerouted_from.unwrap().contains("out of quota for claude-opus-4-6-thinking"));
        // Other providers are not split by model.
        quotas.note(AccountKey::new(Provider::Claude, "default"), quota(Provider::Claude, QuotaStatus::Allowed, 100.0, 9_000));
        assert_eq!(quotas.spent_for(&AccountKey::new(Provider::Claude, "default"), Some("sonnet"), 1_000), None);
    }
}
