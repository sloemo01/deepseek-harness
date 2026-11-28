use std::rc::Rc;

/// Root slot cardinality; only section icons render inline.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SlotKind {
    Single,
    List,
}

/// A root settings outlet with its owner data specified by `P`.
pub struct Slot<P> {
    pub name: &'static str,
    pub kind: SlotKind,
    pub inline: bool,
    owner: std::marker::PhantomData<fn(P)>,
}

impl<P> Slot<P> {
    const fn new(name: &'static str, kind: SlotKind, inline: bool) -> Self {
        Self {
            name,
            kind,
            inline,
            owner: std::marker::PhantomData,
        }
    }
}

/// Registered at the shell entry.
pub const SETTINGS_LAUNCHER: Slot<SettingsLauncherOwnerProps> =
    Slot::new("settings.launcher", SlotKind::Single, false);
/// Rendered by the shell for settings-related notices.
pub const SETTINGS_NOTICE: Slot<SettingsNoticeOwnerProps> =
    Slot::new("settings.notice", SlotKind::Single, false);
pub const SETTINGS_TRIGGER: Slot<SettingsTriggerOwnerProps> =
    Slot::new("settings.trigger", SlotKind::Single, false);
pub const SETTINGS_HEADER: Slot<SettingsHeaderOwnerProps> =
    Slot::new("settings.header", SlotKind::Single, false);
pub const SETTINGS_ACTION: Slot<SettingsHeaderOwnerProps> =
    Slot::new("settings.action", SlotKind::List, false);
pub const SETTINGS_CLOSE: Slot<SettingsHeaderOwnerProps> =
    Slot::new("settings.close", SlotKind::Single, false);
pub const SETTINGS_SECTION: Slot<SettingsSectionOwnerProps> =
    Slot::new("settings.section", SlotKind::List, false);
pub const SETTINGS_SECTION_ICON: Slot<SettingsSectionIconOwnerProps> =
    Slot::new("settings.section.icon", SlotKind::List, true);
pub const SETTINGS_ONBOARDING: Slot<SettingsOnboardingOwnerProps> =
    Slot::new("settings.onboarding", SlotKind::List, false);
pub const SETTINGS_GENERAL_ITEM: Slot<SettingsGeneralItemOwnerProps> =
    Slot::new("settings.general.item", SlotKind::List, false);

/// Root factory whose only child outlet is `SETTINGS_SECTION`.
pub const SETTINGS_SECTION_VIEW: &str = "settings.section.view";

pub type Action = Rc<dyn Fn()>;
pub type OpenSection = Rc<dyn Fn(String)>;
pub type OpenSettings = Rc<dyn Fn(Option<String>)>;

/// Owner data for a section factory invocation.
#[derive(Clone)]
pub struct SettingsSectionViewProps {
    pub id: String,
    pub close: Action,
}

#[derive(Clone, Copy)]
pub struct SettingsTriggerOwnerProps {
    pub wide: bool,
}

#[derive(Clone, Copy)]
pub struct SettingsHeaderOwnerProps;

#[derive(Clone, Copy)]
pub struct SettingsGeneralItemOwnerProps;

#[derive(Clone)]
pub struct SettingsSectionOwnerProps {
    pub close: Action,
}

/// Use the requested icon size and the active navigation treatment.
#[derive(Clone, Copy)]
pub struct SettingsSectionIconOwnerProps {
    pub size: f32,
    pub active: bool,
}

#[derive(Clone)]
pub struct SettingsOnboardingOwnerProps {
    pub step_id: String,
    pub explicit: Option<bool>,
    pub complete: Action,
    pub open_section: OpenSection,
}

#[derive(Clone)]
pub struct SettingsNoticeOwnerProps {
    pub open_settings: OpenSettings,
}

#[derive(Clone)]
pub struct SettingsShortcut {
    pub keys: Vec<String>,
    pub aria: Option<String>,
}

#[derive(Clone)]
pub struct SettingsLauncherOwnerProps {
    pub wide: bool,
    pub settings_open: bool,
    pub settings_shortcut: Option<SettingsShortcut>,
    pub open_settings: OpenSettings,
    pub open_onboarding: OpenSection,
}
