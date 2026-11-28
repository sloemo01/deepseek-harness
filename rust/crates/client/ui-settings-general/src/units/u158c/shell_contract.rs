//! Settings-shell contract (`shell-contract.ts`).
//!
//! Rust does not have the web renderer's derived five-share props object. This
//! module keeps the object-layer contract explicit: ordered section projections,
//! the narrow connection/shortcut values the shell reads, and the injected face
//! assembled by the package composition adapter.

use std::rc::Rc;

use dsh_client_ui_slots::units::u143b::HostObservable;
use dsh_prelude::serde::{Deserialize, Serialize};

use crate::units::u158a::types::DesktopUpdateView;

/// One nav row projected from a `settings.section` registration's options.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SettingsSectionRow {
    pub id: String,
    pub order: i32,
    pub label: String,
}

/// One ordered onboarding step projected from a slot registration.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SettingsOnboardingStep {
    pub id: String,
    pub order: i32,
}

/// Logical Host connection state consumed by the trigger row.
///
/// This is a narrow facade for `dsh-client-connection`'s state enum. The shell
/// must not depend on transport machinery; integration maps the owning enum
/// into these three public states.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "lowercase")]
pub enum ShellConnectionState {
    Connected,
    Connecting,
    Disconnected,
}

/// JSON-compatible shortcut catalog projection actually read by the shell.
///
/// The full catalog row belongs to the shortcuts lane and carries editable
/// binding diagnostics. Settings only needs command identity, display keys and
/// the precomputed aria string, so this facade intentionally cannot mutate or
/// reinterpret bindings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SettingsShortcutCatalogEntry {
    pub id: String,
    #[serde(default)]
    pub keys: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aria: Option<String>,
}

/// Plain callback used by the injected face. Cloning the `Rc` is the same
/// operation identity; no hook or service object crosses this boundary.
pub type InjectedCallback = Rc<dyn Fn()>;

/// Registrant-private injected share of the settings shell.
pub struct SettingsRootInjected {
    /// Request the current shell-owned update action.
    pub open_desktop_update: InjectedCallback,
    /// Request a fresh logical generation and physical connection immediately.
    pub reconnect: InjectedCallback,
    /// Effective command presentation, shared with the reference implementation.
    pub shortcuts: Rc<dyn HostObservable<Vec<SettingsShortcutCatalogEntry>>>,
    /// Shared desktop update status for both sidebar locations.
    pub desktop_update: Rc<dyn HostObservable<DesktopUpdateView>>,
    /// Connection-owned state for the current Host connection.
    pub connection_state: Rc<dyn HostObservable<Option<ShellConnectionState>>>,
    /// `settings.section` ledger projected into ordered nav rows.
    pub sections: Rc<dyn HostObservable<Vec<SettingsSectionRow>>>,
    /// `settings.onboarding` ledger projected into coordinator order.
    pub onboarding_steps: Rc<dyn HostObservable<Vec<SettingsOnboardingStep>>>,
}

/// Owner props supplied to the settings-root adapter by its sidebar slot.
#[derive(Clone, Debug, PartialEq)]
pub struct SettingsRootRuntime {
    /// Whether the sidebar is in its wide rather than rail presentation.
    pub wide: bool,
}

/// Owner props for one `settings.section.view` factory render.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettingsSectionViewRequest {
    pub id: String,
}

/// Project raw ledger entries into the sorted nav-row shape. Labels have
/// already been resolved by the locale-aware composition adapter.
pub fn project_section_rows(mut entries: Vec<SettingsSectionRow>) -> Vec<SettingsSectionRow> {
    entries.sort_by_key(|row| row.order);
    entries
}

/// Project onboarding registrations by their numeric order.
pub fn project_onboarding_steps(
    mut entries: Vec<SettingsOnboardingStep>,
) -> Vec<SettingsOnboardingStep> {
    entries.sort_by_key(|step| step.order);
    entries
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projections_are_order_sorted() {
        let rows = project_section_rows(vec![
            SettingsSectionRow {
                id: "models".into(),
                order: 10,
                label: "Models".into(),
            },
            SettingsSectionRow {
                id: "general".into(),
                order: 0,
                label: "General".into(),
            },
        ]);
        assert_eq!(rows[0].id, "general");
        let steps = project_onboarding_steps(vec![
            SettingsOnboardingStep {
                id: "account".into(),
                order: 1,
            },
            SettingsOnboardingStep {
                id: "models".into(),
                order: 0,
            },
        ]);
        assert_eq!(steps[0].id, "models");
    }
}
