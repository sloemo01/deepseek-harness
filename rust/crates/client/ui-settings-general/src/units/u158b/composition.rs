//! Composition contract of the browser plugin entrypoint (`index.ts`).
//!
//! Cordis service activation and GPUI entity wiring are integration-layer
//! concerns, but every slot identity, order, child declaration, shortcut
//! default, and conditional registration owned by this package is represented
//! here as data so the native composition adapter cannot drift silently.

use dsh_client_ui_slots::units::u143b::{FactoryOptions, RegistrationOptions, SlotKind, SlotScope};

use crate::units::u158c::NAMESPACE;

/// Settings-open command id registered with the shortcuts service.
pub const SETTINGS_OPEN_COMMAND: &str = "settings.open";
/// Modal identity used by the command resolver and panel keyboard isolation.
pub const SETTINGS_MODAL: &str = "settings";
/// Desktop preload protocol accepted by the oracle.
pub const DESKTOP_PROTOCOL_VERSION: u32 = 1;

/// One slot registration exactly as `apply` performs it when its condition is met.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SlotRegistrationSpec {
    pub name: &'static str,
    pub id: Option<&'static str>,
    pub order: Option<i32>,
    pub locale: &'static str,
    pub condition: RegistrationCondition,
}

/// Runtime availability gate for a contribution.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegistrationCondition {
    Always,
    DesktopChannelBridge,
    LoopbackSettingsDocument,
}

/// Static registrations whose component wiring is supplied by the native shell.
pub const SLOT_REGISTRATIONS: &[SlotRegistrationSpec] = &[
    SlotRegistrationSpec {
        name: "settings.general.item",
        id: Some("developer-tools"),
        order: Some(15),
        locale: NAMESPACE,
        condition: RegistrationCondition::Always,
    },
    SlotRegistrationSpec {
        name: "settings.general.item",
        id: Some("current-version"),
        order: Some(100),
        locale: NAMESPACE,
        condition: RegistrationCondition::Always,
    },
    SlotRegistrationSpec {
        name: "settings.general.item",
        id: Some("desktop-update-channel"),
        order: Some(95),
        locale: NAMESPACE,
        condition: RegistrationCondition::DesktopChannelBridge,
    },
    SlotRegistrationSpec {
        name: "shell.overlay",
        id: Some("desktop-channel-toast"),
        order: None,
        locale: NAMESPACE,
        condition: RegistrationCondition::DesktopChannelBridge,
    },
    SlotRegistrationSpec {
        name: "sidebar.toggle.badge",
        id: None,
        order: None,
        locale: NAMESPACE,
        condition: RegistrationCondition::Always,
    },
    SlotRegistrationSpec {
        name: "settings.trigger",
        id: None,
        order: None,
        locale: NAMESPACE,
        condition: RegistrationCondition::Always,
    },
    SlotRegistrationSpec {
        name: "settings.header",
        id: None,
        order: None,
        locale: NAMESPACE,
        condition: RegistrationCondition::Always,
    },
    SlotRegistrationSpec {
        name: "settings.action",
        id: Some("open-document"),
        order: Some(0),
        locale: NAMESPACE,
        condition: RegistrationCondition::LoopbackSettingsDocument,
    },
    SlotRegistrationSpec {
        name: "settings.close",
        id: None,
        order: None,
        locale: NAMESPACE,
        condition: RegistrationCondition::Always,
    },
    SlotRegistrationSpec {
        name: "settings.section",
        id: Some("general"),
        order: Some(0),
        locale: NAMESPACE,
        condition: RegistrationCondition::Always,
    },
    SlotRegistrationSpec {
        name: "shell.overlay",
        id: Some("host-release-change"),
        order: None,
        locale: NAMESPACE,
        condition: RegistrationCondition::Always,
    },
];

/// Child declarations owned by the `sidebar.settings` occupant.
pub fn sidebar_settings_registration() -> RegistrationOptions {
    RegistrationOptions::new("sidebar.settings")
        .child("settings.launcher", SlotKind::Single, SlotScope::Root)
        .child("settings.notice", SlotKind::Single, SlotScope::Root)
        .child("settings.trigger", SlotKind::Single, SlotScope::Root)
        .child("settings.header", SlotKind::Single, SlotScope::Root)
        .child("settings.action", SlotKind::List, SlotScope::Root)
        .child("settings.close", SlotKind::Single, SlotScope::Root)
        .child("settings.section.icon", SlotKind::List, SlotScope::Root)
        .child("settings.onboarding", SlotKind::List, SlotScope::Root)
}

/// The General section declares its feature-owned item list.
pub fn general_section_registration() -> RegistrationOptions {
    RegistrationOptions::new("settings.section").child(
        "settings.general.item",
        SlotKind::List,
        SlotScope::Root,
    )
}

/// Every surface that shows a settings page renders it through this factory.
pub fn settings_section_view_factory() -> FactoryOptions {
    let mut options = FactoryOptions::new("settings.section.view");
    options.children.insert(
        "settings.section".into(),
        dsh_client_ui_slots::units::u143b::SlotSpec::new(SlotKind::List, SlotScope::Root),
    );
    options
}

/// Physical-key default for one shortcut profile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShortcutDefault {
    pub profile: &'static str,
    pub code: &'static str,
    pub modifiers: &'static [&'static str],
}

/// Exact shortcut defaults from `apply`. `primary` is the platform-normalized
/// Command/Ctrl modifier owned by the shortcuts service.
pub const SETTINGS_OPEN_DEFAULTS: &[ShortcutDefault] = &[
    ShortcutDefault {
        profile: "desktop:macos",
        code: "Comma",
        modifiers: &["primary"],
    },
    ShortcutDefault {
        profile: "desktop:windows",
        code: "Comma",
        modifiers: &["primary"],
    },
    ShortcutDefault {
        profile: "desktop:linux",
        code: "Comma",
        modifiers: &["primary"],
    },
    ShortcutDefault {
        profile: "web:macos",
        code: "Comma",
        modifiers: &["primary", "alt"],
    },
    ShortcutDefault {
        profile: "web:windows",
        code: "Comma",
        modifiers: &["primary", "alt"],
    },
];

/// Input regions where the application command participates.
pub const SETTINGS_OPEN_REGIONS: &[&str] = &["page", "editable", "terminal"];
/// The command is allowed inside its own modal so pressing it again closes the panel.
pub const SETTINGS_OPEN_MODALS: &[&str] = &[SETTINGS_MODAL];
/// Search aliases contributed with the command.
pub const SETTINGS_OPEN_ALIASES: &[&str] = &["settings", "preferences"];

/// Resolve the command's modal behavior. `None` means no modal is open.
pub fn settings_open_resolution(modal: Option<&str>) -> ShortcutResolution {
    match modal {
        Some(current) if current != SETTINGS_MODAL => ShortcutResolution::BlockedModal,
        Some(_) => ShortcutResolution::CloseSettings,
        None => ShortcutResolution::OpenSettings,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShortcutResolution {
    OpenSettings,
    CloseSettings,
    BlockedModal,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn composition_ids_orders_and_children_match_the_oracle() {
        assert_eq!(SLOT_REGISTRATIONS.len(), 11);
        assert!(
            SLOT_REGISTRATIONS
                .iter()
                .any(|spec| spec.name == "settings.general.item"
                    && spec.id == Some("developer-tools")
                    && spec.order == Some(15))
        );
        assert!(
            SLOT_REGISTRATIONS
                .iter()
                .any(|spec| spec.name == "settings.general.item"
                    && spec.id == Some("desktop-update-channel")
                    && spec.order == Some(95)
                    && spec.condition == RegistrationCondition::DesktopChannelBridge)
        );
        let sidebar = sidebar_settings_registration();
        assert_eq!(sidebar.children.len(), 8);
        assert_eq!(sidebar.children["settings.action"].kind, SlotKind::List);
        let factory = settings_section_view_factory();
        assert_eq!(factory.children["settings.section"].kind, SlotKind::List);
    }

    #[test]
    fn shortcut_metadata_and_modal_resolution_are_exact() {
        assert_eq!(SETTINGS_OPEN_DEFAULTS.len(), 5);
        assert_eq!(SETTINGS_OPEN_DEFAULTS[0].code, "Comma");
        assert_eq!(
            settings_open_resolution(None),
            ShortcutResolution::OpenSettings
        );
        assert_eq!(
            settings_open_resolution(Some("settings")),
            ShortcutResolution::CloseSettings
        );
        assert_eq!(
            settings_open_resolution(Some("other")),
            ShortcutResolution::BlockedModal
        );
    }
}
