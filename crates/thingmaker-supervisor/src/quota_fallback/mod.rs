//! Same-provider account selection for an opted-in flow.

mod resolve;

pub use resolve::{Candidate, Hop, Resolution, Target, Wanted, resolve};

use serde::{Deserialize, Serialize};

use crate::storage::{Storage, StorageError, settings::GLOBAL_SCOPE};

pub const NOTIFICATION_SETTINGS_KEY: &str = "notifications";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum QuotaFallbackMode {
    #[default]
    Off,
    Ask,
    Auto,
}

impl QuotaFallbackMode {
    pub fn from_legacy(enabled: Option<bool>) -> Self {
        if enabled == Some(true) { Self::Auto } else { Self::Off }
    }
}

pub fn quota_fallback_enabled(storage: &Storage) -> Result<bool, StorageError> {
    Ok(quota_fallback_mode(storage)? == QuotaFallbackMode::Auto)
}

pub fn quota_fallback_mode(storage: &Storage) -> Result<QuotaFallbackMode, StorageError> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Settings {
        quota_fallback_enabled: Option<bool>,
        quota_fallback_mode: Option<QuotaFallbackMode>,
    }

    Ok(storage
        .setting_get::<Settings>(NOTIFICATION_SETTINGS_KEY, GLOBAL_SCOPE)?
        .map(|settings| settings.quota_fallback_mode.unwrap_or_else(|| QuotaFallbackMode::from_legacy(settings.quota_fallback_enabled)))
        .unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn quota_fallback_requires_the_persisted_opt_in() {
        let storage = Storage::open_in_memory().unwrap();
        assert!(!quota_fallback_enabled(&storage).unwrap());
        for (settings, enabled) in [
            (json!({"enabled": true}), false),
            (json!({"quotaFallbackEnabled": false}), false),
            (json!({"quotaFallbackEnabled": true}), true),
            (json!({"quotaFallbackEnabled": false, "quotaFallbackMode": "auto"}), true),
            (json!({"quotaFallbackEnabled": true, "quotaFallbackMode": "off"}), false),
            (json!({"quotaFallbackEnabled": true, "quotaFallbackMode": "ask"}), false),
        ] {
            storage
                .setting_set(NOTIFICATION_SETTINGS_KEY, GLOBAL_SCOPE, &settings)
                .unwrap();
            assert_eq!(quota_fallback_enabled(&storage).unwrap(), enabled);
            if settings["quotaFallbackMode"] == "ask" {
                assert_eq!(quota_fallback_mode(&storage).unwrap(), QuotaFallbackMode::Ask);
            }
        }
    }
}
