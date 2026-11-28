//! Shortcut reference and physical-key recording state.

use std::collections::BTreeSet;

mod capture;
mod copy;
mod view;
pub use capture::{Capture, KeyIdentity, KeyResolver, gpui_key_identity};
pub use view::{Group, ReferenceView, Row, Snapshot, Write, settings_row};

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

#[derive(Default)]
pub struct Reference {
    pub open: bool,
    pub query: String,
    pub focus_request: u64,
}

impl Reference {
    pub fn open(&mut self) {
        self.open = true;
        self.focus_request += 1;
    }

    pub fn close(&mut self) {
        self.open = false;
        self.query.clear();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Platform {
    Mac,
    Windows,
    Linux,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Modifier {
    Control,
    Alt,
    Shift,
    Meta,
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

pub struct Recorder {
    desktop: bool,
    platform: Platform,
    pending: Option<Chord>,
    held: BTreeSet<String>,
    dead: bool,
    blocked: bool,
}

impl Recorder {
    pub fn new(desktop: bool, platform: Platform) -> Self {
        Self {
            desktop,
            platform,
            pending: None,
            held: BTreeSet::new(),
            dead: false,
            blocked: false,
        }
    }

    fn desktop_chords(&self) -> bool {
        self.desktop && self.platform != Platform::Linux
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
        let command_dead_key = !self.desktop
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
