//! Exact ports of the ModelsSection pure helpers: row posture, destructive
//! copy, and the provider removal write sequence.

use std::sync::Arc;

use crate::units::u155c::{
    ModelsSettingsStore, NativeAuth, ProviderRow, SettingsPathOp, derive_key_ref,
};

use crate::units::u150c::ProviderEditorHost;

/// The two ways the add card gains a provider.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AddMode {
    Catalog,
    Custom,
}

/// Provider identity shared by row actions and confirmation copy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProviderIdentity {
    /// Stable provider route id.
    pub provider: String,
    /// Human-facing provider name.
    pub display_name: String,
}

/// One existing row or dormant directory entry addressed by an editor action.
#[derive(Clone, Debug)]
pub struct EditorTarget {
    pub identity: ProviderIdentity,
    pub settings_ns: String,
    pub settings_path: Vec<String>,
    /// Writable credential identified under this page's conventional reference.
    pub credential_ref: Option<String>,
    /// The adapter reports this route as one it does not ship.
    pub declared: bool,
    pub default_base_url: Option<String>,
    pub base_url_env: Option<Vec<String>>,
    pub native_auth: Option<NativeAuth>,
}

impl EditorTarget {
    pub fn provider(&self) -> &str {
        &self.identity.provider
    }
}

/// Stable visible and accessible identity for one provider target.
pub fn provider_target_label(target: &ProviderIdentity) -> String {
    if target.provider == target.display_name {
        target.provider.clone()
    } else {
        format!("{} ({})", target.display_name, target.provider)
    }
}

/// Replace the one provider placeholder in localized destructive-action copy.
pub fn provider_copy(template: &str, target: &ProviderIdentity) -> String {
    template.replacen("{provider}", &provider_target_label(target), 1)
}

/// Whether a whole-section provider still needs its first key: an unconfigured
/// credential opens the setup card instead of showing a row. This is the
/// first-run posture alone — a user who can already reach some provider gets an
/// ordinary row with the missing-key dot.
pub fn needs_setup(row: &ProviderRow, any_usable: bool) -> bool {
    if any_usable || row.entry.declaration.provider == "deepseek-account" {
        return false;
    }
    if !row.entry.declaration.settings_path.is_empty() {
        return false;
    }
    row.credential
        .as_ref()
        .is_none_or(|credential| !credential.configured)
}

/// The provider-card seat's credential fact: the reference this page would use
/// for the row — the profile's `apiKeyEnv`, or the page's derived
/// `<ROUTE>_API_KEY` while the profile names none — confirmed configured.
pub fn key_configured_of(row: &ProviderRow) -> bool {
    if row.api_key_env.is_some() {
        row.credential.as_ref().is_some_and(|c| c.configured)
    } else {
        row.derived_credential
            .as_ref()
            .is_some_and(|c| c.configured)
    }
}

/// The editor target of one directory row, exactly as the oracle composes it.
pub fn target_of(row: &ProviderRow) -> EditorTarget {
    let entry = &row.entry.declaration;
    let managed_ref = derive_key_ref(&entry.provider);
    let credential_ref = (row.api_key_env.as_deref() == Some(managed_ref.as_str())
        && row.credential.as_ref().is_some_and(|c| c.configured)
        && row.credential.as_ref().is_some_and(|c| c.writable))
    .then_some(managed_ref);
    EditorTarget {
        identity: ProviderIdentity {
            provider: entry.provider.clone(),
            display_name: entry.display_name.clone(),
        },
        settings_ns: entry.settings_ns.clone(),
        settings_path: entry.settings_path.clone(),
        credential_ref,
        // Only declared routes may expose route-owned fields.
        declared: entry.declared == Some(true),
        default_base_url: entry.default_base_url.clone(),
        base_url_env: entry.base_url_env.clone(),
        native_auth: entry.native_auth.clone(),
    }
}

/// Remove one user-added provider and its page-managed credential. Credential
/// removal comes first so a second-step failure leaves the provider row visible
/// and the whole operation safely retryable; both unsets are idempotent.
/// Returns the failure message, or `None` once the write and reload landed.
pub async fn remove_provider_profile(
    host: &dyn ProviderEditorHost,
    controller: &Arc<ModelsSettingsStore>,
    target: &EditorTarget,
) -> Option<String> {
    if let Some(reference) = &target.credential_ref {
        if let Some(message) = host.remove_credential(reference.clone()).await {
            return Some(message);
        }
    }
    let outcome = host
        .write_settings(
            target.settings_ns.clone(),
            vec![SettingsPathOp::Unset {
                path: target.settings_path.clone(),
            }],
            None,
        )
        .await;
    use crate::units::u155c::SettingsWriteOutcome::*;
    match outcome {
        Written(_) => {
            // Drive the reload inline and block on its completion, exactly
            // like the oracle's `await controller.load()`.
            let crate::units::u155c::ModelsLoad {
                refresh,
                completion,
            } = controller.load();
            refresh.await;
            let _ = completion.await;
            None
        }
        Conflict(message) | Refused(message) => Some(message),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u155c::{ConfigurableProvider, CredentialInfo, ProviderDirectoryEntry};

    fn row(
        provider: &str,
        settings_path: Vec<String>,
        api_key_env: Option<&str>,
        credential: Option<CredentialInfo>,
        derived: Option<CredentialInfo>,
    ) -> ProviderRow {
        ProviderRow {
            entry: ProviderDirectoryEntry {
                declaration: ConfigurableProvider {
                    provider: provider.into(),
                    display_name: format!("{provider} name"),
                    settings_ns: "llm-pi-ai".into(),
                    settings_path,
                    declared: None,
                    default_base_url: None,
                    base_url_env: None,
                    native_auth: None,
                    error: None,
                },
                active: true,
            },
            account_available: None,
            configured: true,
            removable: false,
            api_key_env: api_key_env.map(str::to_owned),
            credential,
            derived_credential: derived,
            credential_checks: None,
        }
    }

    fn info(configured: bool, writable: bool) -> CredentialInfo {
        CredentialInfo {
            configured,
            writable,
            source: Some("file".into()),
            masked: Some("sk-…".into()),
        }
    }

    #[test]
    fn needs_setup_only_in_the_first_run_posture() {
        let unconfigured = row(
            "deepseek-official",
            Vec::new(),
            Some("DEEPSEEK_API_KEY"),
            Some(info(false, true)),
            None,
        );
        assert!(needs_setup(&unconfigured, false));
        assert!(!needs_setup(&unconfigured, true));
        let configured = row(
            "deepseek-official",
            Vec::new(),
            Some("DEEPSEEK_API_KEY"),
            Some(info(true, true)),
            None,
        );
        assert!(!needs_setup(&configured, false));
        // The account row never enters the setup posture.
        let account = row(
            "deepseek-account",
            Vec::new(),
            None,
            None,
            Some(info(false, true)),
        );
        assert!(!needs_setup(&account, false));
        // A nested-route provider is never whole-section setup.
        let nested = row(
            "custom",
            vec!["providers".into(), "custom".into()],
            None,
            None,
            Some(info(false, true)),
        );
        assert!(!needs_setup(&nested, false));
    }

    #[test]
    fn key_configured_follows_the_named_then_derived_reference() {
        let named = row(
            "x",
            Vec::new(),
            Some("X_API_KEY"),
            Some(info(true, true)),
            None,
        );
        assert!(key_configured_of(&named));
        let derived = row("x", Vec::new(), None, None, Some(info(true, true)));
        assert!(key_configured_of(&derived));
        let missing = row(
            "x",
            Vec::new(),
            Some("X_API_KEY"),
            Some(info(false, true)),
            Some(info(true, true)),
        );
        assert!(!key_configured_of(&missing));
    }

    #[test]
    fn target_of_names_the_managed_reference_only_when_writable_configured() {
        let managed = row(
            "minimax",
            vec!["providers".into(), "minimax".into()],
            Some("MINIMAX_API_KEY"),
            Some(info(true, true)),
            None,
        );
        let target = target_of(&managed);
        assert_eq!(target.credential_ref.as_deref(), Some("MINIMAX_API_KEY"));
        assert_eq!(target.provider(), "minimax");
        assert_eq!(target.settings_path, vec!["providers", "minimax"]);

        let unwritable = row(
            "minimax",
            vec!["providers".into(), "minimax".into()],
            Some("MINIMAX_API_KEY"),
            Some(info(true, false)),
            None,
        );
        assert_eq!(target_of(&unwritable).credential_ref, None);
        let aliased = row(
            "minimax",
            vec!["providers".into(), "minimax".into()],
            Some("OTHER_KEY"),
            Some(info(true, true)),
            None,
        );
        assert_eq!(target_of(&aliased).credential_ref, None);
    }

    #[test]
    fn destructive_copy_inlines_the_target_label() {
        let target = ProviderIdentity {
            provider: "minimax".into(),
            display_name: "MiniMax".into(),
        };
        assert_eq!(provider_target_label(&target), "MiniMax (minimax)");
        let same = ProviderIdentity {
            provider: "deepseek".into(),
            display_name: "deepseek".into(),
        };
        assert_eq!(provider_target_label(&same), "deepseek");
        assert_eq!(
            provider_copy("Remove {provider}?", &target),
            "Remove MiniMax (minimax)?"
        );
    }
}
