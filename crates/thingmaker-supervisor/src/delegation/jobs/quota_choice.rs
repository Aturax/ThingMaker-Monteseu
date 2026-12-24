use super::*;
use crate::agents::auth::ProviderModel;
use crate::quota_fallback::Target;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QuotaChoiceScope {
    Job,
    Account,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", rename_all_fields = "camelCase")]
pub enum QuotaChoice {
    Switch {
        provider: Provider,
        account_id: String,
        model: String,
        effort: Option<String>,
        scope: QuotaChoiceScope,
    },
    WaitForReset,
    Cancel,
}

pub struct QuotaPickerAccount {
    pub account: AccountKey,
    pub label: String,
    pub models: Vec<ProviderModel>,
    pub disabled_reason: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaTargetView {
    pub provider: Provider,
    pub account_id: String,
    pub label: String,
    pub used_percent: Option<f64>,
    pub resets_at_unix_ms: Option<u64>,
    pub suggested_model: Option<String>,
    pub models: Vec<QuotaTargetModelView>,
    pub disabled_reason: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaTargetModelView {
    #[serde(flatten)]
    pub model: ProviderModel,
    pub used_percent: Option<f64>,
    pub resets_at_unix_ms: Option<u64>,
    pub disabled_reason: Option<String>,
}

#[derive(Clone)]
pub(super) struct ScopedChoice {
    until: u64,
    answer: QuotaChoice,
}

pub(super) enum ChoiceOutcome {
    Mode(QuotaFallbackMode),
    Switch(Route, JobFallback),
    Retry,
    Stop,
}

impl PendingQuotaChoice {
    pub(super) fn new(account: &AccountKey, model: Option<&str>, reset: Option<u64>, reason: String) -> Self {
        Self {
            id: uuid::Uuid::new_v4().simple().to_string(), provider: account.provider,
            account_id: account.id.clone(), pool: super::super::combo::CooldownPool::for_model(account, model),
            resets_at_unix_ms: reset, reason,
        }
    }
}

impl Delegation {
    pub(super) fn note_ask_refusal(&self, spec: &WorkerSpec, reset: Option<u64>) {
        let now = now_unix_ms();
        let mut book = self.quotas();
        let reset = reset.or_else(|| book.spent_for(&spec.account, spec.slot.model.as_deref(), now).flatten());
        if let Err(error) = book.record_refusal(&spec.account, spec.slot.model.as_deref(), "Rate limit".into(), reset, now) {
            tracing::warn!(%error, "could not record quota cooldown");
        }
    }

    pub(super) fn quota_spent(&self, account: &AccountKey, model: Option<&str>) -> Option<Option<u64>> {
        let now = now_unix_ms();
        let quotas = self.quotas();
        quotas.cooldown_for(account, model, now).map(|cooldown| Some(cooldown.until_unix_ms))
            .or_else(|| quotas.spent_for(account, model, now))
    }

    fn pending_spec(&self, session: &str, id: &str, choice_id: &str) -> Option<(PendingQuotaChoice, WorkerSlot, PathBuf)> {
        let state = self.state();
        let record = state.jobs.get(id)?;
        let pending = record.view.pending_quota_choice.as_ref()?;
        if record.view.orchestrator != session || pending.id != choice_id || record.quota_answer.is_some() {
            return None;
        }
        Some((pending.clone(), record.slot.clone(), state.orchestrators.get(session)?.root.clone()))
    }

    pub async fn quota_targets(&self, session: &str, id: &str, choice_id: &str) -> Result<Vec<QuotaTargetView>, String> {
        self.job(session, id)?;
        let Some((_, slot, root)) = self.pending_spec(session, id, choice_id) else { return Ok(Vec::new()) };
        self.refresh_target_checks(&slot).await;
        // Whether a member can start does not depend on the model, but for a
        // local one: asked once per account, not once per model listed.
        let verdicts = std::sync::Mutex::new(HashMap::<(Provider, String, Option<String>), Option<String>>::new());
        let cannot_start = |moved: &WorkerSlot| {
            let key = (moved.provider, moved.account_id.clone().unwrap_or_default(), moved.model.clone().filter(|_| moved.provider == Provider::Local));
            if let Some(known) = verdicts.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).get(&key) { return known.clone() }
            let verdict = self.target_start(session, &root, moved).err();
            verdicts.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).insert(key, verdict.clone());
            verdict
        };
        Ok(self.list_quota_targets(slot.provider, slot.model.as_deref(), |target| match self.target_slot(&slot, target) {
            Ok(moved) => cannot_start(&moved),
            Err(reason) => Some(reason),
        }).await)
    }

    pub async fn chat_quota_targets(&self, source: &AccountKey, model: Option<&str>) -> Vec<QuotaTargetView> {
        self.list_quota_targets(source.provider, model, |target| {
            let account = AccountKey::new(target.provider, &target.account_id);
            if self.quota_spent(&account, target.model.as_deref()).is_some() {
                Some("This account's model pool is out of quota.".into())
            } else if &account == source {
                Some("This is the account the session is already using.".into())
            } else {
                None
            }
        }).await
    }

    async fn list_quota_targets(
        &self, preferred_provider: Provider, preferred_model: Option<&str>, disabled: impl Fn(&Target) -> Option<String>,
    ) -> Vec<QuotaTargetView> {
        let accounts = self.inner.launcher.quota_picker_accounts().await;
        self.refresh_quotas(accounts.iter().filter(|entry| entry.disabled_reason.is_none()).map(|entry| entry.account.clone()).collect()).await;
        accounts.into_iter().map(|entry| {
            let models = entry.models.into_iter().filter(|model| !model.needs_credits).map(|model| {
                let target = Target { provider: entry.account.provider, account_id: entry.account.id.clone(), model: Some(model.id.clone()), effort: None };
                let (used_percent, reset) = self.with_quotas(|book| (
                    book.usage_for(&entry.account, Some(&model.id)),
                    book.reset_for(&entry.account, Some(&model.id)),
                ));
                let resets_at_unix_ms = self.quota_spent(&entry.account, Some(&model.id)).flatten().or(reset);
                let disabled_reason = entry.disabled_reason.clone().or_else(|| disabled(&target));
                QuotaTargetModelView { model, used_percent, resets_at_unix_ms, disabled_reason }
            }).collect::<Vec<_>>();
            let suggested = models.iter().min_by_key(|entry_model| {
                let same = entry.account.provider == preferred_provider && Some(entry_model.model.id.as_str()) == preferred_model;
                (entry_model.disabled_reason.is_some(), !same, !entry_model.model.is_default)
            });
            let disabled_reason = entry.disabled_reason.or_else(|| match suggested {
                Some(model) => model.disabled_reason.clone(),
                None => Some("No subscription models are available.".into()),
            });
            QuotaTargetView {
                provider: entry.account.provider, account_id: entry.account.id, label: entry.label,
                used_percent: suggested.and_then(|model| model.used_percent),
                resets_at_unix_ms: suggested.and_then(|model| model.resets_at_unix_ms),
                suggested_model: suggested.map(|model| model.model.id.clone()),
                models, disabled_reason,
            }
        }).collect()
    }

    /// Settles what the start check needs for `slot` on any other account.
    async fn refresh_target_checks(&self, slot: &WorkerSlot) {
        self.inner.launcher.refresh_start_checks(vec![WorkerSlot { provider: Provider::Gemini, account_id: None, model: None, ..slot.clone() }]).await;
    }

    /// `slot` moved to `target`, keeping its resources; refused when the
    /// account has no room for it.
    fn target_slot(&self, slot: &WorkerSlot, target: &Target) -> Result<WorkerSlot, String> {
        let account = AccountKey::new(target.provider, &target.account_id);
        if self.quota_spent(&account, target.model.as_deref()).is_some() {
            return Err("This account's model pool is out of quota.".into());
        }
        let mut slot = slot.clone();
        slot.provider = target.provider;
        slot.account_id = Some(target.account_id.clone());
        slot.model = target.model.clone();
        slot.effort = target.effort.clone();
        if slot.capabilities.iter().any(|capability| self.quotas().capability_blocked(&account, capability, now_unix_ms()).is_some()) {
            return Err("This account has a capability on cooldown.".into());
        }
        Ok(slot)
    }

    /// The same check that lists, routes and launches a member.
    fn target_start(&self, session: &str, root: &std::path::Path, moved: &WorkerSlot) -> Result<(), String> {
        self.inner.launcher.can_start(session, root, moved).map_err(|block| block.reason())?;
        self.inner.launcher.revision(session, root, moved).map_err(|error| error.message)?;
        Ok(())
    }

    async fn validate_switch(&self, session: &str, root: &std::path::Path, slot: &WorkerSlot, target: &Target) -> Result<Route, String> {
        let wanted = Wanted { provider: target.provider, preferred_account: target.account_id.clone(), model: target.model.clone(), effort: target.effort.clone() };
        let account = AccountKey::new(target.provider, &target.account_id);
        if !self.inner.launcher.quota_switch_candidates(&wanted).await.iter().any(|entry| entry.subscription_confirmed && entry.account == account) {
            return Err("The account must be signed in and offer the selected subscription model and effort.".into());
        }
        tokio::join!(self.refresh_quotas(vec![account.clone()]), self.refresh_target_checks(slot));
        let slot = self.target_slot(slot, target)?;
        self.target_start(session, root, &slot)?;
        Ok(Route { slot, account, rerouted_from: None })
    }

    pub async fn resolve_quota_choice(&self, session: &str, id: &str, choice_id: &str, choice: QuotaChoice) -> Result<JobView, String> {
        let view = self.job(session, id)?;
        let Some((pending, slot, root)) = self.pending_spec(session, id, choice_id) else { return Ok(view) };
        let source = AccountKey::new(pending.provider, &pending.account_id);
        let scoped = if let QuotaChoice::Switch { provider, account_id, model, effort, scope } = &choice {
            let valid_id = |id: &str| !id.trim().is_empty() && id.len() <= 256 && !id.chars().any(char::is_control);
            if !valid_id(account_id) || !valid_id(model) || effort.as_deref().is_some_and(|id| !valid_id(id)) {
                return Err("Choose a valid account, model and optional effort before switching.".into());
            }
            let target = Target { provider: *provider, account_id: account_id.clone(), model: Some(model.clone()), effort: effort.clone() };
            let validated = self.validate_switch(session, &root, &slot, &target).await;
            if self.quota_fallback_mode() != QuotaFallbackMode::Ask || self.pending_spec(session, id, choice_id).is_none() {
                return self.job(session, id);
            }
            validated?;
            if *scope == QuotaChoiceScope::Account {
                let until = pending.resets_at_unix_ms.or_else(|| self.quota_spent(&source, slot.model.as_deref()).flatten()).unwrap_or_else(now_unix_ms);
                Some(ScopedChoice { until, answer: choice.clone() })
            } else { None }
        } else { None };
        {
            let mut state = self.state();
            if self.quota_fallback_mode() != QuotaFallbackMode::Ask { return Ok(state.jobs.get(id).map_or(view, |record| record.view.clone())) }
            let Some(record) = state.jobs.get_mut(id) else { return Ok(view) };
            if record.quota_answer.is_some() || !record.view.pending_quota_choice.as_ref().is_some_and(|choice| choice.id == choice_id) {
                return Ok(record.view.clone());
            }
            record.quota_answer = Some(choice.clone());
            if let Some(scoped) = scoped {
                if scoped.until > now_unix_ms() {
                    state.quota_redirects.insert((source, pending.pool), scoped);
                }
                for record in state.jobs.values_mut() {
                    if record.quota_answer.is_none() && record.view.pending_quota_choice.as_ref().is_some_and(|other| {
                        other.provider == pending.provider && other.account_id == pending.account_id && other.pool == pending.pool
                    }) {
                        record.quota_answer = Some(choice.clone());
                    }
                }
            }
        }
        self.bump();
        self.job(session, id)
    }

    pub(super) async fn pause_for_quota(&self, spec: &WorkerSpec, reset: Option<u64>, reason: &str) -> ChoiceOutcome {
        let mut changed = self.inner.changed.subscribe();
        let pool = super::super::combo::CooldownPool::for_model(&spec.account, spec.slot.model.as_deref());
        let key = (spec.account.clone(), pool);
        let reset = reset.or_else(|| self.quota_spent(&spec.account, spec.slot.model.as_deref()).flatten());
        // Left unanswered, the job goes on with its own account once the limit
        // resets, a moment later as `plan_wait` does. `reset` is
        // the account's cooldown where the provider named none. One already
        // past says nothing about when: only an answer moves the job then, or
        // a limit that still holds would be tried over and over.
        let resumes_at = reset.filter(|reset| *reset > now_unix_ms())
            .map(|reset| reset.saturating_add(60_000.min(self.state().retry.first_delay_secs.saturating_mul(1000))));
        let mut reason = reason.to_string();
        let mut consider_scope = true;
        loop {
            self.update(&spec.job_id, |record| {
                if record.view.status.is_finished() { return }
                record.view.status = JobStatus::Waiting;
                record.view.pending_quota_choice.get_or_insert_with(|| PendingQuotaChoice::new(
                    &spec.account, spec.slot.model.as_deref(), reset, reason.clone(),
                ));
                record.view.waiting_reason = Some(reason.clone());
                record.view.retry_at_unix_ms = None;
            });
            let answer = loop {
                let mode = self.quota_fallback_mode();
                let answer = {
                    let mut state = self.state();
                    let scoped = if consider_scope && mode == QuotaFallbackMode::Ask {
                        state.quota_redirects.retain(|_, entry| entry.until > now_unix_ms());
                        state.quota_redirects.get(&key).map(|entry| entry.answer.clone())
                    } else { None };
                    let Some(record) = state.jobs.get_mut(&spec.job_id) else { return ChoiceOutcome::Stop };
                    if record.view.status.is_finished() { return ChoiceOutcome::Stop }
                    let answer = record.quota_answer.take().or(scoped)
                        .or_else(|| resumes_at.filter(|at| mode == QuotaFallbackMode::Ask && *at <= now_unix_ms()).map(|_| QuotaChoice::WaitForReset));
                    if answer.is_some() || mode != QuotaFallbackMode::Ask {
                        record.view.pending_quota_choice = None;
                    }
                    answer
                };
                if let Some(answer) = answer { break answer }
                if mode != QuotaFallbackMode::Ask {
                    self.clear_quota_choice(&spec.job_id);
                    return ChoiceOutcome::Mode(mode);
                }
                // The clock is looked at again each minute: a computer that
                // slept does not count that time in a timer.
                let nap = resumes_at.map_or(60_000, |at| at.saturating_sub(now_unix_ms()).min(60_000));
                if let Ok(Err(_)) = tokio::time::timeout(Duration::from_millis(nap), changed.changed()).await { return ChoiceOutcome::Stop }
            };
            consider_scope = false;
            self.clear_quota_choice(&spec.job_id);
            match answer {
                QuotaChoice::Cancel => {
                    let _ = self.cancel(&spec.orchestrator, &spec.job_id).await;
                    return ChoiceOutcome::Stop;
                }
                QuotaChoice::WaitForReset => {
                    let due = reset.unwrap_or_else(|| now_unix_ms() + self.state().retry.delay(1).as_millis() as u64);
                    self.update(&spec.job_id, |record| {
                        if record.view.status.is_finished() { return }
                        record.view.status = JobStatus::Waiting;
                        record.view.waiting_reason = Some(reason.clone());
                        record.view.retry_at_unix_ms = Some(due);
                    });
                    loop {
                        let Ok(view) = self.job(&spec.orchestrator, &spec.job_id) else { return ChoiceOutcome::Stop };
                        if view.status.is_finished() { return ChoiceOutcome::Stop }
                        let delay = view.retry_at_unix_ms.unwrap_or(due).saturating_sub(now_unix_ms());
                        if delay == 0 { break }
                        let _ = tokio::time::timeout(Duration::from_millis(delay), changed.changed()).await;
                    }
                    self.clear_quota_choice(&spec.job_id);
                    return ChoiceOutcome::Retry;
                }
                QuotaChoice::Switch { provider, account_id, model, effort, .. } => {
                    let target = Target { provider, account_id, model: Some(model), effort };
                    match self.validate_switch(&spec.orchestrator, &spec.root, &spec.slot, &target).await {
                        Ok(mut route) => {
                            route.rerouted_from = Some(format!("{} ({})", spec.slot.describe(), spec.account.id));
                            let fallback = JobFallback { from_account: spec.account.id.clone(), to_account: target.account_id, reason };
                            return ChoiceOutcome::Switch(route, fallback);
                        }
                        Err(error) => reason = format!("{reason} Selected target unavailable: {error}"),
                    }
                }
            }
        }
    }

    fn clear_quota_choice(&self, id: &str) {
        self.update(id, |record| {
            record.view.pending_quota_choice = None;
            record.view.waiting_reason = None;
            record.view.retry_at_unix_ms = None;
            if record.view.status == JobStatus::Waiting { record.view.status = JobStatus::Starting; }
        });
    }
}
