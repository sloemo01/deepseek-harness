//! Welcome and credential-onboarding configuration shared with the Models views.

mod onboarding_copy;
pub use onboarding_copy::{OnboardingCopy, onboarding_copy};

use dsh_prelude::{
    serde::{Deserialize, Serialize},
    serde_json::{Value, json},
};

/// Namespace that persists the welcome acknowledgement.
pub const WELCOME_NOTICE_SETTINGS_NAMESPACE: &str = "ui-settings-general";
/// Field set only when the welcome notice is acknowledged.
pub const WELCOME_NOTICE_ACK_FIELD: &str = "welcomeNoticeVersion";
/// Changing this version asks previously acknowledged users to confirm again.
pub const WELCOME_NOTICE_VERSION: &str = "2026-09-28.1";

/// Initial composition values for the Models plugin. The owner must bind
/// credential onboarding as a volatile setting, not a session event.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde", default, rename_all = "camelCase")]
pub struct ModelsConfig {
    /// Whether to show the first-run credential onboarding flow.
    pub credential_onboarding: bool,
}

impl Default for ModelsConfig {
    fn default() -> Self {
        Self {
            credential_onboarding: true,
        }
    }
}

/// Plugin configuration name used by the Host composition.
pub type Config = ModelsConfig;

/// Portable composition schema for the Host's volatile settings discovery.
pub fn models_config_schema() -> Value {
    json!({
        "uid": 0,
        "refs": {
            "0": {"type": "object", "meta": {"default": {}}, "dict": {"credentialOnboarding": 1}},
            "1": {"type": "boolean", "meta": {"default": ModelsConfig::default().credential_onboarding, "volatile": true}}
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_ui_prelude::Locale;

    #[test]
    fn defaults_to_onboarding_without_overriding_explicit_false() {
        let missing: ModelsConfig = dsh_prelude::serde_json::from_value(json!({})).unwrap();
        let disabled: ModelsConfig =
            dsh_prelude::serde_json::from_value(json!({"credentialOnboarding": false})).unwrap();
        assert!(missing.credential_onboarding);
        assert!(!disabled.credential_onboarding);
        assert_eq!(
            models_config_schema()["refs"]["1"]["meta"]["volatile"],
            true
        );
    }

    #[test]
    fn every_supported_locale_has_its_own_welcome_copy() {
        let titles: std::collections::HashSet<_> = Locale::ALL
            .iter()
            .map(|locale| onboarding_copy(*locale).welcome_title)
            .collect();
        assert_eq!(titles.len(), 8);
        assert_eq!(onboarding_copy(Locale::Zh).onboarding_save, "保存并继续");
    }
}
