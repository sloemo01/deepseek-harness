//! Shared settings viewing state (`shell-store.ts`).

use std::{collections::HashMap, sync::Arc};

use dsh_client_store::units::u139b::{StoreHandle, StoreSpec, define_store};
use dsh_prelude::{
    serde::{Deserialize, Serialize},
    serde_json::Value,
};

/// Modal visibility and requested section selection.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SettingsShellState {
    pub open: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_id: Option<String>,
}

impl SettingsShellState {
    /// Mouse/command entry: show the shell without changing a previously
    /// requested section.
    pub fn open(&mut self) {
        self.open = true;
    }

    /// Closing also clears the requested section; the next open starts at the
    /// render-time fallback rather than resurrecting stale navigation state.
    pub fn close(&mut self) {
        self.open = false;
        self.active_id = None;
    }

    /// Select a section inside the already open panel.
    pub fn select(&mut self, id: impl Into<String>) {
        self.active_id = Some(id.into());
    }

    /// Open the panel directly at one section.
    pub fn open_section(&mut self, id: impl Into<String>) {
        self.active_id = Some(id.into());
        self.open = true;
    }
}

fn string_param(params: &[Value]) -> Option<String> {
    params.first()?.as_str().map(str::to_owned)
}

/// Declare the settings dialog state and its complete mutation API.
///
/// The returned handle is a factory, mirroring `createSettingsShellStore()`;
/// callers must create one live instance per root composition and share that
/// instance through the `sidebar.settings` registration.
pub fn create_settings_shell_store() -> StoreHandle<SettingsShellState> {
    let mut actions: HashMap<
        String,
        dsh_client_store::units::u139b::StoreAction<SettingsShellState>,
    > = HashMap::new();
    actions.insert(
        "open".into(),
        Arc::new(|draft: &mut SettingsShellState, _| {
            draft.open();
        }),
    );
    actions.insert(
        "close".into(),
        Arc::new(|draft: &mut SettingsShellState, _| {
            draft.close();
        }),
    );
    actions.insert(
        "select".into(),
        Arc::new(|draft: &mut SettingsShellState, params| {
            if let Some(id) = string_param(&params) {
                draft.select(id);
            }
        }),
    );
    actions.insert(
        "openSection".into(),
        Arc::new(|draft: &mut SettingsShellState, params| {
            if let Some(id) = string_param(&params) {
                draft.open_section(id);
            }
        }),
    );
    define_store(
        StoreSpec {
            init: Arc::new(SettingsShellState::default),
            persist: None,
            actions,
        },
        None,
    )
}

/// Resolve a requested active id against currently registered rows, falling
/// back to the first row exactly as the panel's render-time projection does.
pub fn resolved_active_id<'a>(
    active_id: Option<&'a str>,
    rows: &'a [crate::units::u158c::shell_contract::SettingsSectionRow],
) -> Option<&'a str> {
    if let Some(id) = active_id {
        if rows.iter().any(|row| row.id == id) {
            return Some(id);
        }
    }
    rows.first().map(|row| row.id.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u158c::shell_contract::SettingsSectionRow;
    use dsh_client_store::units::u139b::ObservableSnapshot;

    #[test]
    fn actions_match_the_declared_store_contract() {
        let handle = create_settings_shell_store();
        let instance = handle.create(None);
        instance.invoke("open", vec![]).unwrap();
        assert!(instance.store.get_snapshot().open);
        instance
            .invoke("select", vec![Value::String("models".into())])
            .unwrap();
        assert_eq!(
            instance.store.get_snapshot().active_id.as_deref(),
            Some("models")
        );
        instance.invoke("close", vec![]).unwrap();
        let state = instance.store.get_snapshot();
        assert!(!state.open);
        assert_eq!(state.active_id, None);
        instance
            .invoke("openSection", vec![Value::String("general".into())])
            .unwrap();
        let state = instance.store.get_snapshot();
        assert!(state.open);
        assert_eq!(state.active_id.as_deref(), Some("general"));
    }

    #[test]
    fn missing_active_entry_falls_back_to_first_row() {
        let rows = vec![
            SettingsSectionRow {
                id: "general".into(),
                order: 0,
                label: "General".into(),
            },
            SettingsSectionRow {
                id: "models".into(),
                order: 1,
                label: "Models".into(),
            },
        ];
        assert_eq!(resolved_active_id(Some("models"), &rows), Some("models"));
        assert_eq!(resolved_active_id(Some("removed"), &rows), Some("general"));
        assert_eq!(resolved_active_id(None, &rows), Some("general"));
        assert_eq!(resolved_active_id(None, &[]), None);
    }
}
