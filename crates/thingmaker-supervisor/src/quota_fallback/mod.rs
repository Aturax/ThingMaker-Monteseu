//! Same-provider account selection for an opted-in flow.

mod resolve;

pub use resolve::{Candidate, Hop, Resolution, Target, Wanted, resolve};

use serde::Deserialize;

use crate::storage::{Storage, StorageError, settings::GLOBAL_SCOPE};

pub const NOTIFICATION_SETTINGS_KEY: &str = "notifications";

/// Reads the persisted opt-in from the shared desktop settings.
pub fn quota_fallback_enabled(storage: &Storage) -> Result<bool, StorageError> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Settings {
        quota_fallback_enabled: Option<bool>,
    }

    Ok(storage
        .setting_get::<Settings>(NOTIFICATION_SETTINGS_KEY, GLOBAL_SCOPE)?
        .and_then(|settings| settings.quota_fallback_enabled)
        .unwrap_or(false))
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
        ] {
            storage
                .setting_set(NOTIFICATION_SETTINGS_KEY, GLOBAL_SCOPE, &settings)
                .unwrap();
            assert_eq!(quota_fallback_enabled(&storage).unwrap(), enabled);
        }
    }
}
