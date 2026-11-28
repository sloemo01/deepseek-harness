//! Host-facing account plugin configuration and durable onboarding settings.
//!
//! This unit owns the package-entry contract from `src/index.ts`,
//! `contact-config.ts`, and `onboarding-settings.ts`. The account runtime and
//! views live in sibling units; the small types they already own are reused
//! here rather than duplicated, while validation and projection behavior stays
//! in this boundary module.

use dsh_prelude::{
    serde::{Deserialize, Serialize},
    serde_json::{Value, json},
};

pub use crate::units::u152c::links::{CONTACT_CONFIG_KEY, CONTACT_FORM_URL, ContactConfig};
pub use crate::units::u152c::onboarding::{
    Completion as OnboardingCompletion, NAMESPACE as DESKTOP_ONBOARDING_NAMESPACE,
    Process as OnboardingProcess, Progress as OnboardingProgress, Purpose as OnboardingPurpose,
    Step as OnboardingStep, Usage as OnboardingUsage,
};

/// Bootstrap key containing deployment contact options and no credentials.
pub const CONTACT_CONFIG_GLOBAL: &str = CONTACT_CONFIG_KEY;

/// Reject a contact form outside the oracle's HTTPS shape.
pub fn contact_config_validated(
    contact_form_url: Option<String>,
    contact_source: Option<String>,
) -> Result<ContactConfig, String> {
    let config = ContactConfig {
        contact_form_url: contact_form_url.unwrap_or_else(|| CONTACT_FORM_URL.into()),
        contact_source: contact_source.unwrap_or_default(),
    };
    let valid = config
        .contact_form_url
        .strip_prefix("https://")
        .and_then(|rest| rest.split_once('/'))
        .is_some_and(|(authority, _)| {
            !authority.is_empty() && !authority.contains(char::is_whitespace)
        });
    if valid {
        Ok(config)
    } else {
        Err("contactFormUrl must be an HTTPS URL with a non-empty authority and path".into())
    }
}

/// Durable onboarding settings are valid only at format version 1. Enum shape
/// is enforced by serde; this predicate is the remaining schema invariant.
pub fn onboarding_progress_valid(progress: &OnboardingProgress) -> bool {
    progress.version == 1
}

/// Runtime plugin configuration projected through the account plugin's shared
/// settings form. Optional nullable choices are absent until first saved.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct AccountPluginConfig {
    #[serde(default = "default_contact_form_url")]
    pub contact_form_url: String,
    #[serde(default)]
    pub contact_source: String,
    #[serde(default = "default_version")]
    pub version: u8,
    #[serde(default)]
    pub step: OnboardingStep,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub purpose: Option<OnboardingPurpose>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub process: Option<OnboardingProcess>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completion: Option<OnboardingCompletion>,
    #[serde(default)]
    pub usage: OnboardingUsage,
    #[serde(default)]
    pub developer_tools: bool,
}

fn default_contact_form_url() -> String {
    CONTACT_FORM_URL.into()
}
fn default_version() -> u8 {
    1
}

impl Default for AccountPluginConfig {
    fn default() -> Self {
        Self {
            contact_form_url: default_contact_form_url(),
            contact_source: String::new(),
            version: 1,
            step: OnboardingStep::Welcome,
            purpose: None,
            process: None,
            completion: None,
            usage: OnboardingUsage::Compact,
            developer_tools: false,
        }
    }
}

impl AccountPluginConfig {
    /// Validate every cross-field invariant not represented in the Rust type.
    pub fn validate(&self) -> Result<(), String> {
        contact_config_validated(
            Some(self.contact_form_url.clone()),
            Some(self.contact_source.clone()),
        )?;
        if self.version != 1 {
            return Err("onboarding settings version must be 1".into());
        }
        Ok(())
    }

    /// Public questionnaire options, without onboarding state or credentials.
    pub fn contact_config(&self) -> ContactConfig {
        ContactConfig {
            contact_form_url: self.contact_form_url.clone(),
            contact_source: self.contact_source.clone(),
        }
    }

    /// Device-local resumable progress in the durable shape read by the shell.
    pub fn onboarding_progress(&self) -> OnboardingProgress {
        OnboardingProgress {
            version: self.version,
            step: self.step,
            purpose: self.purpose,
            process: self.process,
            completion: self.completion,
            usage: self.usage,
            developer_tools: self.developer_tools,
        }
    }
}

/// One `webserver/index-inject` table row. Rust applications may serialize it
/// directly into their compatibility bootstrap or project it into a native
/// startup facts table.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct IndexInjection {
    pub kind: &'static str,
    pub name: &'static str,
    pub value: Value,
}

/// Build the exact global injection published before browser plugins activate.
pub fn contact_config_injection(config: &ContactConfig) -> IndexInjection {
    IndexInjection {
        kind: "global",
        name: CONTACT_CONFIG_GLOBAL,
        value: json!({
            "contactFormUrl": config.contact_form_url,
            "contactSource": config.contact_source,
        }),
    }
}

/// Narrow native facade for the settings presentation dependency used by the
/// package entrypoint. Implementations are owned by the shell/composition lane.
pub trait SettingsPresentation {
    fn configure_auto(&self, auto: bool);
}

/// The Host entrypoint disables automatic settings presentation and returns
/// the bootstrap row that exposes public contact options to the client.
pub fn apply_account_host_entry(
    settings: &dyn SettingsPresentation,
    config: &AccountPluginConfig,
) -> Result<IndexInjection, String> {
    config.validate()?;
    settings.configure_auto(false);
    Ok(contact_config_injection(&config.contact_config()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn contact_validation_matches_the_https_authority_and_path_shape() {
        assert!(contact_config_validated(None, None).is_ok());
        assert!(contact_config_validated(Some("https://example.com".into()), None).is_err());
        assert!(contact_config_validated(Some("http://example.com/".into()), None).is_err());
        assert!(contact_config_validated(Some("https://exa mple.com/".into()), None).is_err());
    }

    #[test]
    fn defaults_round_trip_the_durable_onboarding_shape() {
        let config: AccountPluginConfig = dsh_prelude::serde_json::from_str("{}").unwrap();
        assert_eq!(config, AccountPluginConfig::default());
        let progress = config.onboarding_progress();
        assert!(onboarding_progress_valid(&progress));
        assert_eq!(progress.step, OnboardingStep::Welcome);
        assert_eq!(progress.usage, OnboardingUsage::Compact);
        assert!(!progress.developer_tools);
    }

    #[test]
    fn entry_configures_settings_and_projects_only_public_contact_values() {
        struct Probe(Cell<Option<bool>>);
        impl SettingsPresentation for Probe {
            fn configure_auto(&self, auto: bool) {
                self.0.set(Some(auto));
            }
        }
        let probe = Probe(Cell::new(None));
        let mut config = AccountPluginConfig::default();
        config.contact_source = "harness".into();
        config.purpose = Some(OnboardingPurpose::Development);
        let injection = apply_account_host_entry(&probe, &config).unwrap();
        assert_eq!(probe.0.get(), Some(false));
        assert_eq!(injection.name, "__DSH_CONTACT_CONFIG__");
        assert_eq!(injection.value["contactSource"], "harness");
        assert!(injection.value.get("purpose").is_none());
    }
}
