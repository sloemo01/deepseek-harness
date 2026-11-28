//! Two-step command-chip deletion and composer reference activation.
//!
//! The algorithms are identical to the Lexical registrations in the oracle but
//! are intentionally editor-agnostic: native hosts provide adjacency and paint
//! hooks, while this unit owns ordering and state transitions.

use crate::units::u117a::draft_editor::ReferenceAppearance;

use super::editor_model::NodeKey;

/// Keys that never clear a selected chip by themselves.
pub const PASSIVE_KEYS: [&str; 6] = ["Shift", "Control", "Alt", "Meta", "Unidentified", "Process"];

/// Deletion direction of an input event type (`true` = backward).
pub fn deletion_direction(input_type: &str) -> Option<bool> {
    match input_type {
        "deleteContentBackward" => Some(true),
        "deleteContentForward" => Some(false),
        _ => None,
    }
}

/// Whether a keydown is passive for chip-selection purposes.
pub fn is_passive_key(key: &str) -> bool {
    PASSIVE_KEYS.contains(&key)
}

/// Paint surface owned by the editor host.
pub trait ChipSelectionSurface {
    fn set_chip_selected(&mut self, key: &str);
    fn clear_chip_selected(&mut self, key: &str);
    fn set_root_chip_selected(&mut self, selected: bool);
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct SelectedChip {
    key: NodeKey,
    is_backward: bool,
}

/// State machine registered by `registerCommandChipSelection` in the oracle.
/// Calling `finish_keydown_microtask` is the host's microtask boundary.
pub struct CommandChipSelection<S: ChipSelectionSurface> {
    surface: S,
    selected: Option<SelectedChip>,
    key_without_deletion: bool,
}

impl<S: ChipSelectionSurface> CommandChipSelection<S> {
    pub fn new(surface: S) -> Self {
        Self {
            surface,
            selected: None,
            key_without_deletion: false,
        }
    }

    pub fn selected_key(&self) -> Option<&str> {
        self.selected.as_ref().map(|selected| selected.key.as_str())
    }

    fn paint(&mut self, next: Option<SelectedChip>) {
        if let Some(selected) = &self.selected
            && next.as_ref().is_none_or(|next| next.key != selected.key)
        {
            self.surface.clear_chip_selected(&selected.key);
        }
        if let Some(next_chip) = &next {
            self.surface.set_chip_selected(&next_chip.key);
        }
        self.surface.set_root_chip_selected(next.is_some());
        self.selected = next;
    }

    /// Clear selection. The return mirrors the oracle command listener (`false`).
    pub fn clear(&mut self) -> bool {
        if self.selected.is_some() {
            self.paint(None);
        }
        false
    }

    /// Decide one character deletion. `adjacent_chip` is the host's current
    /// `$commandChipBesideCaret(isBackward)` result.
    pub fn decide_deletion(
        &mut self,
        is_backward: bool,
        clear_on_pass: bool,
        adjacent_chip: Option<NodeKey>,
    ) -> bool {
        self.key_without_deletion = false;
        let Some(chip) = adjacent_chip else {
            return self.clear();
        };
        if self
            .selected
            .as_ref()
            .is_some_and(|selected| selected.key == chip && selected.is_backward == is_backward)
        {
            if clear_on_pass {
                self.clear();
            }
            return false;
        }
        self.paint(Some(SelectedChip {
            key: chip,
            is_backward,
        }));
        true
    }

    /// Handle a before-input event. Returns true when the deletion only
    /// selected the chip and the input event must be prevented.
    pub fn before_input(&mut self, input_type: &str, adjacent_chip: Option<NodeKey>) -> bool {
        let Some(is_backward) = deletion_direction(input_type) else {
            return false;
        };
        self.decide_deletion(is_backward, false, adjacent_chip)
    }

    /// Handle the character-deletion command. True consumes the deletion;
    /// false lets the host remove the chip on the second step.
    pub fn delete_character(&mut self, is_backward: bool, adjacent_chip: Option<NodeKey>) -> bool {
        self.decide_deletion(is_backward, true, adjacent_chip)
    }

    /// Start a keydown. Deletion dispatched synchronously by a key binding is
    /// observed through `decide_deletion`; otherwise the microtask clears.
    pub fn key_down(&mut self, key: &str) {
        if self.selected.is_none() || is_passive_key(key) {
            return;
        }
        self.key_without_deletion = true;
    }

    /// Complete the microtask queued by the oracle's keydown listener.
    pub fn finish_keydown_microtask(&mut self) {
        if self.key_without_deletion {
            self.key_without_deletion = false;
            self.clear();
        }
    }

    pub fn click(&mut self) -> bool {
        self.clear()
    }

    pub fn blur(&mut self) -> bool {
        self.clear()
    }

    /// Editor-update listener: clear when the caret no longer touches the
    /// selected chip; repaint otherwise because restores can remount the host.
    pub fn editor_update(&mut self, touching: bool) {
        let Some(selected) = self.selected.clone() else {
            return;
        };
        if touching {
            self.paint(Some(selected));
        } else {
            self.paint(None);
        }
    }
}

impl<S> Drop for CommandChipSelection<S>
where
    S: ChipSelectionSurface,
{
    fn drop(&mut self) {
        if self.selected.is_some() {
            self.paint(None);
        }
    }
}

/// Reference identity passed to the live owner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReferenceActivation {
    pub source: Option<String>,
    pub ref_id: String,
    pub appearance: Option<ReferenceAppearance>,
}

/// Node facts under a composer click.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReferenceActivationNode {
    Chip {
        source: String,
        ref_id: String,
        appearance: Option<ReferenceAppearance>,
        invalid: bool,
    },
    EditableTextReference {
        text: String,
    },
    Ordinary,
}

/// Mouse-click facts needed by activation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReferenceClick {
    pub button: u16,
    pub detail: u32,
    pub selection_is_ranged: bool,
}

impl Default for ReferenceClick {
    fn default() -> Self {
        Self {
            button: 0,
            detail: 1,
            selection_is_ranged: false,
        }
    }
}

/// Resolve one low-priority composer click exactly as
/// `registerReferenceActivation`: left single clicks only, ranged selections
/// and invalid chips keep ordinary editor handling, atomic chips route through
/// their owner, editable reference tokens route source-less.
pub fn reference_activation(
    click: ReferenceClick,
    node: &ReferenceActivationNode,
) -> Option<ReferenceActivation> {
    if click.button != 0 || click.detail > 1 || click.selection_is_ranged {
        return None;
    }
    match node {
        ReferenceActivationNode::Chip {
            source,
            ref_id,
            appearance,
            invalid,
        } => {
            if *invalid {
                None
            } else {
                Some(ReferenceActivation {
                    source: Some(source.clone()),
                    ref_id: ref_id.clone(),
                    appearance: *appearance,
                })
            }
        }
        ReferenceActivationNode::EditableTextReference { text } => Some(ReferenceActivation {
            source: None,
            ref_id: text.clone(),
            appearance: None,
        }),
        ReferenceActivationNode::Ordinary => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct PaintLog {
        log: Vec<String>,
    }

    impl ChipSelectionSurface for PaintLog {
        fn set_chip_selected(&mut self, key: &str) {
            self.log.push(format!("chip+{key}"));
        }
        fn clear_chip_selected(&mut self, key: &str) {
            self.log.push(format!("chip-{key}"));
        }
        fn set_root_chip_selected(&mut self, selected: bool) {
            self.log.push(format!("root{selected}"));
        }
    }

    #[test]
    fn deletion_direction_matches_input_types() {
        assert_eq!(deletion_direction("deleteContentBackward"), Some(true));
        assert_eq!(deletion_direction("deleteContentForward"), Some(false));
        assert_eq!(deletion_direction("insertText"), None);
    }

    #[test]
    fn first_deletion_selects_and_second_passes() {
        let surface = PaintLog::default();
        let mut selection = CommandChipSelection::new(surface);
        assert!(selection.before_input("deleteContentBackward", Some("cmd".into())));
        assert_eq!(selection.selected_key(), Some("cmd"));
        assert!(!selection.delete_character(true, Some("cmd".into())));
        assert_eq!(selection.selected_key(), None);
    }

    #[test]
    fn changed_direction_selects_again_and_consumes() {
        let surface = PaintLog::default();
        let mut selection = CommandChipSelection::new(surface);
        assert!(selection.delete_character(true, Some("cmd".into())));
        assert!(selection.delete_character(false, Some("cmd".into())));
        assert_eq!(selection.selected_key(), Some("cmd"));
    }

    #[test]
    fn non_passive_key_without_deletion_clears_in_microtask() {
        let surface = PaintLog::default();
        let mut selection = CommandChipSelection::new(surface);
        assert!(selection.delete_character(true, Some("cmd".into())));
        selection.key_down("x");
        selection.finish_keydown_microtask();
        assert_eq!(selection.selected_key(), None);

        assert!(selection.delete_character(true, Some("cmd".into())));
        selection.key_down("Shift");
        selection.finish_keydown_microtask();
        assert_eq!(selection.selected_key(), Some("cmd"));
    }

    #[test]
    fn update_repaints_touching_chip_and_clears_moved_caret() {
        let surface = PaintLog::default();
        let mut selection = CommandChipSelection::new(surface);
        assert!(selection.delete_character(true, Some("cmd".into())));
        selection.editor_update(true);
        assert_eq!(selection.selected_key(), Some("cmd"));
        selection.editor_update(false);
        assert_eq!(selection.selected_key(), None);
    }

    #[test]
    fn activation_routes_valid_single_clicks_only() {
        let file = ReferenceActivationNode::Chip {
            source: "reference".into(),
            ref_id: "@a.md".into(),
            appearance: Some(ReferenceAppearance::File),
            invalid: false,
        };
        assert_eq!(
            reference_activation(ReferenceClick::default(), &file),
            Some(ReferenceActivation {
                source: Some("reference".into()),
                ref_id: "@a.md".into(),
                appearance: Some(ReferenceAppearance::File),
            })
        );
        assert_eq!(
            reference_activation(
                ReferenceClick {
                    detail: 2,
                    ..ReferenceClick::default()
                },
                &file,
            ),
            None
        );
        let invalid = ReferenceActivationNode::Chip {
            source: "reference".into(),
            ref_id: "@a.md".into(),
            appearance: None,
            invalid: true,
        };
        assert_eq!(
            reference_activation(ReferenceClick::default(), &invalid),
            None
        );
        let editable = ReferenceActivationNode::EditableTextReference {
            text: "/review".into(),
        };
        assert_eq!(
            reference_activation(ReferenceClick::default(), &editable),
            Some(ReferenceActivation {
                source: None,
                ref_id: "/review".into(),
                appearance: None,
            })
        );
    }
}
