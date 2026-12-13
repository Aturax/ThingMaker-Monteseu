use crate::{
    agents::{Provider, accounts::Account, auth::ProviderAuthStatus},
    delegation::{AccountKey, QuotaBook},
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wanted {
    pub provider: Provider,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub preferred_account: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub account: AccountKey,
    pub subscription_confirmed: bool,
}

impl Candidate {
    /// The caller supplies the status probed from this account's CLI profile.
    pub fn from_auth(account: &Account, status: &ProviderAuthStatus) -> Self {
        Self {
            account: AccountKey::new(account.provider, &account.id),
            subscription_confirmed: status.provider == account.provider
                && status.subscription_confirmed(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub provider: Provider,
    pub account_id: String,
    pub model: Option<String>,
    pub effort: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hop {
    pub from: String,
    pub to: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resolution {
    Resolved { target: Target, hop: Option<Hop> },
    Exhausted { earliest_reset_unix_ms: Option<u64> },
}

/// Candidates are in chain order after the caller applies its launch policies.
/// Visited accounts are scoped to the current turn.
pub fn resolve(
    wanted: &Wanted,
    candidates: &[Candidate],
    book: &QuotaBook,
    now: u64,
    visited: &[AccountKey],
) -> Resolution {
    let primary = AccountKey::new(wanted.provider, &wanted.preferred_account);
    let cooldown_for =
        |account: &AccountKey| book.cooldown_for(account, wanted.model.as_deref(), now);
    let mut earliest_reset_unix_ms = None;
    let mut selected = None;
    for candidate in candidates.iter().filter(|candidate| {
        candidate.account.provider == wanted.provider && candidate.subscription_confirmed
    }) {
        if let Some(cooldown) = cooldown_for(&candidate.account) {
            earliest_reset_unix_ms = Some(
                earliest_reset_unix_ms.map_or(cooldown.until_unix_ms, |earliest: u64| {
                    earliest.min(cooldown.until_unix_ms)
                }),
            );
            continue;
        }
        if visited.contains(&candidate.account) {
            continue;
        }
        if candidate.account == primary {
            selected = Some(candidate);
            break;
        }
        selected.get_or_insert(candidate);
    }
    let Some(candidate) = selected else {
        return Resolution::Exhausted {
            earliest_reset_unix_ms,
        };
    };
    let hop = (candidate.account != primary).then(|| Hop {
        from: primary.id.clone(),
        to: candidate.account.id.clone(),
        reason: cooldown_for(&primary)
            .map(|cooldown| cooldown.reason.clone())
            .unwrap_or_else(|| {
                if visited.contains(&primary) {
                    "Preferred account already tried".into()
                } else {
                    "Preferred account unavailable".into()
                }
            }),
    });
    Resolution::Resolved {
        target: Target {
            provider: wanted.provider,
            account_id: candidate.account.id.clone(),
            model: wanted.model.clone(),
            effort: wanted.effort.clone(),
        },
        hop,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wanted(provider: Provider, model: &str) -> Wanted {
        Wanted {
            provider,
            model: Some(model.into()),
            effort: Some("high".into()),
            preferred_account: "primary".into(),
        }
    }

    fn candidate(provider: Provider, account_id: &str) -> Candidate {
        Candidate {
            account: AccountKey::new(provider, account_id),
            subscription_confirmed: true,
        }
    }

    fn cool(book: &mut QuotaBook, wanted: &Wanted, account: &str, until: u64) {
        book.record_refusal(
            &AccountKey::new(wanted.provider, account),
            wanted.model.as_deref(),
            "Rate limit".into(),
            Some(until),
            1,
        )
        .unwrap();
    }

    #[test]
    fn rotates_in_chain_order_without_changing_model_or_effort() {
        let wanted = wanted(Provider::Codex, "gpt");
        let candidates = [
            candidate(Provider::Codex, "first"),
            candidate(Provider::Claude, "other-provider"),
            candidate(Provider::Codex, "second"),
            candidate(Provider::Codex, "third"),
            candidate(Provider::Codex, "primary"),
        ];
        let mut book = QuotaBook::default();
        cool(&mut book, &wanted, "primary", 15);
        cool(&mut book, &wanted, "first", 20);
        assert_eq!(
            resolve(&wanted, &candidates, &book, 10, &[]),
            Resolution::Resolved {
                target: Target {
                    provider: wanted.provider,
                    account_id: "second".into(),
                    model: wanted.model.clone(),
                    effort: wanted.effort.clone()
                },
                hop: Some(Hop {
                    from: "primary".into(),
                    to: "second".into(),
                    reason: "Rate limit".into()
                }),
            }
        );
        assert!(
            matches!(resolve(&wanted, &candidates, &book, 10, &[candidates[2].account.clone()]),
            Resolution::Resolved { target, .. } if target.account_id == "third")
        );
        assert_eq!(
            resolve(
                &wanted,
                &candidates,
                &book,
                10,
                &[candidates[2].account.clone(), candidates[3].account.clone()]
            ),
            Resolution::Exhausted {
                earliest_reset_unix_ms: Some(15)
            }
        );
        assert!(matches!(resolve(&wanted, &candidates, &book, 15, &[]),
            Resolution::Resolved { target, hop: None } if target.account_id == "primary"));
        assert!(
            matches!(resolve(&wanted, &candidates, &book, 15, &[candidates[4].account.clone()]),
            Resolution::Resolved { target, .. } if target.account_id == "second")
        );
    }

    #[test]
    fn api_key_and_unconfirmed_accounts_cannot_be_targets() {
        let wanted = wanted(Provider::Codex, "gpt");
        let candidates: Vec<_> = [
            (
                "primary",
                serde_json::json!({"type": "apiKey", "planType": "plus"}),
            ),
            ("unknown", serde_json::json!({"type": "chatgpt"})),
            (
                "subscription",
                serde_json::json!({"type": "chatgpt", "planType": "plus"}),
            ),
        ]
        .into_iter()
        .map(|(id, account)| {
            Candidate::from_auth(
                &Account {
                    provider: wanted.provider,
                    id: id.into(),
                    label: id.into(),
                },
                &crate::agents::codex::probe::status_from_account(
                    &serde_json::json!({"account": account}),
                ),
            )
        })
        .collect();
        let book = QuotaBook::default();
        assert!(matches!(resolve(&wanted, &candidates, &book, 10, &[]),
            Resolution::Resolved { target, .. } if target.account_id == "subscription"));
        assert_eq!(
            resolve(
                &wanted,
                &candidates,
                &book,
                10,
                &[candidates[2].account.clone()]
            ),
            Resolution::Exhausted {
                earliest_reset_unix_ms: None
            }
        );
    }

    #[test]
    fn gemini_models_ignore_the_other_pool() {
        let provider = Provider::Gemini;
        let candidates = [
            candidate(provider, "primary"),
            candidate(provider, "backup"),
        ];
        for (blocked, available) in [("claude-opus", "gemini-pro"), ("gemini-pro", "gpt-model")] {
            let mut book = QuotaBook::default();
            let blocked = wanted(provider, blocked);
            cool(&mut book, &blocked, "primary", 100);
            assert!(matches!(resolve(&blocked, &candidates, &book, 10, &[]),
                Resolution::Resolved { target, .. } if target.account_id == "backup"));
            assert!(
                matches!(resolve(&wanted(provider, available), &candidates, &book, 10, &[]),
                Resolution::Resolved { target, hop: None } if target.account_id == "primary")
            );
        }
    }
}
