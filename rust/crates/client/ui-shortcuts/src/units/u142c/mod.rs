//! Shortcut reference state, physical-key recording, and native presentation.

use std::collections::BTreeSet;

mod capture;
mod copy;
mod feedback;
mod fixed;
mod icons;
mod search;
mod view;

pub use capture::{Capture, KeyIdentity, KeyResolver, gpui_key_identity};
pub use feedback::{
    ConfigState, ConfigStatus, ReadError, Runtime, SaveResult, shortcut_failure,
    shortcut_read_failure,
};
pub use fixed::{FixedCommand, fixed_commands};
pub use icons::{EDIT_PATH, ShortcutIconKind};
pub use view::{ReferenceView, Write, WriteEvent, settings_row};

pub const MENU_RESERVATIONS: [(&str, &[&str]); 3] = [
    ("fixed.move", &["ArrowUp", "ArrowDown"]),
    ("fixed.select", &["Enter"]),
    ("fixed.dismiss", &["Escape"]),
];

const CORE_ACTIONS: &[&str] = &[
    "shortcuts.open",
    "session.new",
    "sidebar.left.toggle",
    "session.search",
    "workspace.add",
    "session.rename",
    "session.fork",
    "session.archive",
    "settings.open",
    "fontSize.increase",
    "fontSize.decrease",
    "workspace.openLocal",
    "sidebar.right.toggle",
    "workspace.files",
    "browser.new",
    "terminal.new",
    "pane.split",
    "pane.fullscreen.toggle",
    "page.refresh",
    "page.close",
];

/// Core reference positions are independent of labels and registration order.
/// `response.stop` stays after the other fixed input actions.
pub fn row_sort_key(id: &str) -> (bool, usize, &str) {
    (
        id == "response.stop",
        CORE_ACTIONS
            .iter()
            .position(|&core| core == id)
            .unwrap_or(CORE_ACTIONS.len()),
        id,
    )
}

/// Shortcut reference visibility and search state shared by its entry points.
#[derive(Default)]
pub struct Reference {
    pub open: bool,
    pub query: String,
    pub focus_request: u64,
}

impl Reference {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn opened(&self) -> bool {
        self.open
    }

    pub fn query(&self) -> &str {
        &self.query
    }

    pub fn open(&mut self) {
        self.open = true;
        self.focus_request += 1;
    }

    pub fn close(&mut self) {
        self.open = false;
        self.query.clear();
    }

    pub fn search(&mut self, query: impl Into<String>) {
        self.query = query.into();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Platform {
    Mac,
    Windows,
    Linux,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Application,
    Input,
    Menus,
    Approval,
}

impl Group {
    pub fn key(self) -> &'static str {
        match self {
            Self::Application => "application",
            Self::Input => "input",
            Self::Menus => "menus",
            Self::Approval => "approval",
        }
    }
}

/// One catalog or fixed-action row projected for the reference dialog.
#[derive(Clone)]
pub struct Row {
    pub id: String,
    pub label: String,
    pub group: Group,
    pub keys: Vec<String>,
    pub aliases: Vec<String>,
    pub aria: Option<String>,
    /// Catalog rows are editable; fixed rows are read-only regardless of group.
    pub editable: bool,
    pub modified: bool,
    /// Whether the catalog command currently has a binding. This is distinct
    /// from `keys.is_empty()` because an invalid stored binding can have no
    /// presentable keys while still being clearable.
    pub has_binding: bool,
}

impl Row {
    pub fn catalog(
        id: impl Into<String>,
        label: impl Into<String>,
        keys: Vec<String>,
        aliases: Vec<String>,
        aria: Option<String>,
        modified: bool,
        has_binding: bool,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            group: Group::Application,
            keys,
            aliases,
            aria,
            editable: true,
            modified,
            has_binding,
        }
    }

    pub fn fixed(
        id: impl Into<String>,
        label: impl Into<String>,
        group: Group,
        keys: Vec<String>,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            group,
            keys,
            aliases: Vec::new(),
            aria: None,
            editable: false,
            modified: false,
            has_binding: true,
        }
    }
}

/// Configuration and catalog projection consumed by the reference view.
pub struct Snapshot {
    pub rows: Vec<Row>,
    pub revision: u64,
    pub status: ConfigStatus,
    pub error: Option<ReadError>,
    pub using_defaults: bool,
    /// Count of overrides in the active `runtime:platform` profile, including
    /// overrides hidden by search or belonging to currently unloaded commands.
    pub modified_count: usize,
}

impl Default for Snapshot {
    fn default() -> Self {
        Self {
            rows: Vec::new(),
            revision: 0,
            status: ConfigStatus::Loading,
            error: None,
            using_defaults: true,
            modified_count: 0,
        }
    }
}

impl Snapshot {
    pub fn ready(&self) -> bool {
        self.status.ready()
    }

    pub fn config_state(&self) -> ConfigState {
        ConfigState {
            status: self.status,
            error: self.error,
            using_defaults: self.using_defaults,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Modifier {
    Control,
    Alt,
    Shift,
    Meta,
}

impl Modifier {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Control => "control",
            Self::Alt => "alt",
            Self::Shift => "shift",
            Self::Meta => "meta",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chord {
    pub code: String,
    pub second_code: Option<String>,
    pub modifiers: BTreeSet<Modifier>,
}

pub struct Key<'a> {
    pub code: &'a str,
    pub logical: &'a str,
    pub modifiers: BTreeSet<Modifier>,
    pub composition: bool,
    pub alt_graph: bool,
    pub repeat: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Down {
    Pass,
    Consume,
    Close,
    Clear,
    TooManyKeys,
    Unsupported,
    Preview(Chord),
}

/// Physical-key recording state machine ported from `Editor.tsx`.
pub struct Recorder {
    runtime: Runtime,
    platform: Platform,
    pending: Option<Chord>,
    held: BTreeSet<String>,
    dead: bool,
    blocked: bool,
}

impl Recorder {
    pub fn new(desktop: bool, platform: Platform) -> Self {
        Self::for_runtime(
            if desktop {
                Runtime::Desktop
            } else {
                Runtime::Web
            },
            platform,
        )
    }

    pub fn for_runtime(runtime: Runtime, platform: Platform) -> Self {
        Self {
            runtime,
            platform,
            pending: None,
            held: BTreeSet::new(),
            dead: false,
            blocked: false,
        }
    }

    pub(crate) fn desktop_chords(&self) -> bool {
        self.runtime == Runtime::Desktop && self.platform != Platform::Linux
    }

    pub fn reset(&mut self) {
        self.pending = None;
        self.held.clear();
        self.dead = false;
        self.blocked = false;
    }

    pub fn down(
        &mut self,
        key: Key<'_>,
        focused: bool,
        writing: bool,
        normalize: impl FnOnce(Chord) -> Option<Chord>,
    ) -> Down {
        let chords = self.desktop_chords();
        if key.composition || key.alt_graph {
            if chords {
                self.reset();
            }
            return Down::Pass;
        }
        if (!chords || !focused) && key.logical == "Escape" && key.modifiers.is_empty() {
            return if key.repeat || writing {
                Down::Consume
            } else {
                Down::Close
            };
        }
        let command_dead_key = self.runtime == Runtime::Web
            && self.platform == Platform::Mac
            && focused
            && key.code == "KeyN"
            && key.modifiers == BTreeSet::from([Modifier::Alt, Modifier::Meta]);
        if key.logical == "Dead" && !command_dead_key {
            if chords {
                self.reset();
            }
            self.dead = true;
            return Down::Pass;
        }
        if std::mem::take(&mut self.dead) {
            return Down::Pass;
        }
        let record_tab = chords || self.platform != Platform::Linux && key.modifiers.len() >= 3;
        if !focused || key.logical == "Tab" && !record_tab {
            return Down::Pass;
        }
        if writing || key.repeat {
            return Down::Consume;
        }
        if modifier(key.code).is_some() {
            if chords && self.pending.is_some() {
                self.reset();
                return Down::Clear;
            }
            return Down::Consume;
        }
        if chords {
            self.held.insert(key.code.into());
            if self.blocked {
                return Down::Consume;
            }
            if self.held.len() > 2 {
                self.blocked = true;
                self.pending = None;
                return Down::TooManyKeys;
            }
        }
        let second_code = self
            .held
            .iter()
            .find(|code| code.as_str() != key.code)
            .cloned();
        self.pending = normalize(Chord {
            code: key.code.into(),
            second_code,
            modifiers: key.modifiers,
        });
        if let Some(chord) = self.pending.clone() {
            return Down::Preview(chord);
        }
        self.blocked = chords;
        Down::Unsupported
    }

    pub fn up(&mut self, code: &str) -> Option<Chord> {
        self.held.remove(code);
        let binding = if self.pending.as_ref().is_some_and(|binding| {
            binding.code == code
                || binding.second_code.as_deref() == Some(code)
                || modifier(code).is_some_and(|key| binding.modifiers.contains(&key))
        }) {
            self.blocked = self.desktop_chords();
            self.pending.take()
        } else {
            None
        };
        if self.desktop_chords()
            && (self.held.is_empty()
                || self.platform == Platform::Mac && modifier(code) == Some(Modifier::Meta))
        {
            self.held.clear();
            self.blocked = false;
        }
        binding
    }
}

fn modifier(code: &str) -> Option<Modifier> {
    Some(
        match code
            .strip_suffix("Left")
            .or_else(|| code.strip_suffix("Right"))?
        {
            "Control" => Modifier::Control,
            "Alt" => Modifier::Alt,
            "Shift" => Modifier::Shift,
            "Meta" => Modifier::Meta,
            _ => return None,
        },
    )
}

#[derive(Debug, PartialEq, Eq)]
pub enum Review<Issue> {
    Issue(Issue),
    Conflict(Vec<String>),
    Stale,
    NotReady,
    Save { revision: u64 },
}

/// Validate a candidate in the same order as the TypeScript editor: binding
/// issues, command conflicts, stale reviewed state, then readiness.
pub fn review<Issue>(
    id: &str,
    revision: u64,
    current_revision: u64,
    ready: bool,
    issue: Option<Issue>,
    conflicts: impl IntoIterator<Item = String>,
) -> Review<Issue> {
    if let Some(issue) = issue {
        return Review::Issue(issue);
    }
    let conflicts: Vec<_> = conflicts.into_iter().filter(|other| other != id).collect();
    if !conflicts.is_empty() {
        return Review::Conflict(conflicts);
    }
    if revision != current_revision {
        return Review::Stale;
    }
    if !ready {
        return Review::NotReady;
    }
    Review::Save { revision }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key<'a>(code: &'a str, logical: &'a str) -> Key<'a> {
        Key {
            code,
            logical,
            modifiers: BTreeSet::new(),
            composition: false,
            alt_graph: false,
            repeat: false,
        }
    }

    #[test]
    fn mac_shortcut_commits_on_command_up_even_without_character_keyups() {
        let mut recorder = Recorder::new(true, Platform::Mac);
        let mut first = key("KeyK", "k");
        first.modifiers.insert(Modifier::Meta);
        assert!(matches!(
            recorder.down(first, true, false, Some),
            Down::Preview(_)
        ));
        let mut second = key("KeyP", "p");
        second.modifiers.insert(Modifier::Meta);
        assert!(matches!(
            recorder.down(second, true, false, Some),
            Down::Preview(_)
        ));
        let captured = recorder.up("MetaLeft").unwrap();
        assert_eq!(captured.second_code.as_deref(), Some("KeyK"));
        assert_eq!(recorder.up("KeyP"), None);
        assert_eq!(
            recorder.down(key("Escape", "Escape"), false, false, Some),
            Down::Close
        );
    }

    #[test]
    fn web_escape_cancels_even_outside_the_recorder_and_tab_can_navigate() {
        let mut recorder = Recorder::new(false, Platform::Mac);
        assert_eq!(
            recorder.down(key("Escape", "Escape"), true, false, Some),
            Down::Close
        );
        assert_eq!(
            recorder.down(key("Tab", "Tab"), true, false, Some),
            Down::Pass
        );
    }

    #[test]
    fn desktop_rejects_a_third_non_modifier_until_all_rejected_keys_release() {
        let mut recorder = Recorder::new(true, Platform::Windows);
        for code in ["KeyA", "KeyB"] {
            assert!(matches!(
                recorder.down(key(code, "x"), true, false, Some),
                Down::Preview(_)
            ));
        }
        assert_eq!(
            recorder.down(key("KeyC", "c"), true, false, Some),
            Down::TooManyKeys
        );
        assert_eq!(
            recorder.down(key("KeyJ", "j"), true, false, Some),
            Down::Consume
        );
        for code in ["KeyA", "KeyB", "KeyC", "KeyJ"] {
            assert_eq!(recorder.up(code), None);
        }
        assert!(matches!(
            recorder.down(key("KeyJ", "j"), true, false, Some),
            Down::Preview(_)
        ));
    }

    #[test]
    fn conflicts_win_over_stale_revisions_and_own_binding_is_not_a_conflict() {
        assert_eq!(
            review::<()>(
                "open",
                1,
                2,
                true,
                None,
                ["open".into(), "fixed.select".into()]
            ),
            Review::Conflict(vec!["fixed.select".into()])
        );
        assert_eq!(
            review::<()>("open", 1, 2, true, None, ["open".into()]),
            Review::Stale
        );
        assert_eq!(
            review::<()>("open", 2, 2, true, None, ["open".into()]),
            Review::Save { revision: 2 }
        );
    }
}
