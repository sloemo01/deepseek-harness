//! Plain-text draft state and native GPUI composer input.

#[path = "composer_view.rs"]
mod view;

use std::{collections::VecDeque, ops::Range};

use unicode_segmentation::UnicodeSegmentation;
pub use view::{ComposerInput, ComposerInputEvent};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Motion {
    Left,
    Right,
    WordLeft,
    WordRight,
    LineStart,
    LineEnd,
    DocumentStart,
    DocumentEnd,
}

#[derive(Clone, Debug, Default)]
struct Snapshot {
    text: String,
    anchor: usize,
    head: usize,
}

/// Selection and caret offsets are UTF-8 bytes; IME methods accept UTF-16 units.
#[derive(Default)]
pub struct Draft {
    current: Snapshot,
    marked: Option<Range<usize>>,
    composition_start: Option<Snapshot>,
    undo: VecDeque<Snapshot>,
    redo: Vec<Snapshot>,
}

impl Draft {
    pub fn new(text: &str) -> Self {
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        let head = text.len();
        Self {
            current: Snapshot {
                text,
                anchor: head,
                head,
            },
            ..Self::default()
        }
    }

    pub fn text(&self) -> &str {
        &self.current.text
    }

    pub fn caret(&self) -> usize {
        self.current.head
    }

    pub fn selection(&self) -> Range<usize> {
        self.current.anchor.min(self.caret())..self.current.anchor.max(self.caret())
    }

    pub fn selection_reversed(&self) -> bool {
        self.caret() < self.current.anchor
    }

    pub fn marked(&self) -> Option<Range<usize>> {
        self.marked.clone()
    }

    pub fn is_composing(&self) -> bool {
        self.composition_start.is_some()
    }

    /// Move to a shaped byte offset (rounded down to the nearest grapheme boundary).
    pub fn select_to(&mut self, offset: usize, extend: bool) {
        self.finish_composition();
        let offset = if offset >= self.text().len() {
            self.text().len()
        } else {
            self.text()
                .grapheme_indices(true)
                .map(|(i, _)| i)
                .take_while(|i| *i <= offset)
                .last()
                .unwrap_or(0)
        };
        self.current.head = offset;
        if !extend {
            self.current.anchor = offset;
        }
    }

    pub fn select_all(&mut self) {
        self.finish_composition();
        self.current.anchor = 0;
        self.current.head = self.text().len();
    }

    fn destination(&self, motion: Motion) -> usize {
        let head = self.caret();
        let text = self.text();
        match motion {
            Motion::Left => text
                .grapheme_indices(true)
                .map(|(i, _)| i)
                .take_while(|i| *i < head)
                .last()
                .unwrap_or(0),
            Motion::Right => text
                .grapheme_indices(true)
                .map(|(i, _)| i)
                .find(|i| *i > head)
                .unwrap_or(text.len()),
            Motion::WordLeft => text
                .unicode_word_indices()
                .map(|(i, _)| i)
                .take_while(|i| *i < head)
                .last()
                .unwrap_or(0),
            Motion::WordRight => text
                .unicode_word_indices()
                .map(|(i, word)| i + word.len())
                .find(|i| *i > head)
                .unwrap_or(text.len()),
            Motion::LineStart => text[..head].rfind('\n').map_or(0, |i| i + 1),
            Motion::LineEnd => text[head..].find('\n').map_or(text.len(), |i| head + i),
            Motion::DocumentStart => 0,
            Motion::DocumentEnd => text.len(),
        }
    }

    pub fn move_caret(&mut self, motion: Motion, extend: bool) {
        let selection = self.selection();
        let offset = match (motion, extend || selection.is_empty()) {
            (Motion::Left, false) => selection.start,
            (Motion::Right, false) => selection.end,
            _ => self.destination(motion),
        };
        self.select_to(offset, extend);
    }

    pub fn delete(&mut self, motion: Motion) -> bool {
        self.finish_composition();
        let range = self.selection();
        let range = if range.is_empty() {
            let other = self.destination(motion);
            range.start.min(other)..range.end.max(other)
        } else {
            range
        };
        self.replace(range, "")
    }

    /// Insert typed or pasted text; normalize clipboard line endings.
    pub fn insert(&mut self, text: &str) -> bool {
        self.finish_composition();
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        self.replace(self.selection(), &text)
    }

    pub fn range_from_utf16(&self, range: Range<usize>) -> Range<usize> {
        byte_range(self.text(), range)
    }

    pub fn range_to_utf16(&self, range: Range<usize>) -> Range<usize> {
        self.utf16_offset(range.start)..self.utf16_offset(range.end)
    }

    pub fn utf16_offset(&self, offset: usize) -> usize {
        let mut end = offset.min(self.text().len());
        while !self.text().is_char_boundary(end) {
            end -= 1;
        }
        self.text()[..end].encode_utf16().count()
    }

    /// Replace an explicit platform range, the marked text, or the selection, in that order.
    pub fn commit_text(&mut self, range: Option<Range<usize>>, text: &str) -> bool {
        let range = self.replacement_range(range);
        if self.is_composing() {
            let changed = self.replace_without_history(range, text);
            self.finish_composition();
            changed
        } else {
            self.replace(range, text)
        }
    }

    /// The selection supplied by the platform is relative to the newly marked text.
    pub fn mark_text(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
    ) -> bool {
        let range = self.replacement_range(range);
        if self.composition_start.is_none() {
            self.composition_start = Some(self.current.clone());
        }
        let start = range.start;
        let changed = self.replace_without_history(range, text);
        self.marked = (!text.is_empty()).then_some(start..start + text.len());
        if let Some(selected) = selected {
            let selected = byte_range(text, selected);
            self.current.anchor = start + selected.start;
            self.current.head = start + selected.end;
        }
        changed
    }

    pub fn finish_composition(&mut self) {
        self.marked = None;
        if let Some(before) = self.composition_start.take()
            && before.text != self.current.text
        {
            self.record(before);
        }
    }

    pub fn undo(&mut self) -> bool {
        self.finish_composition();
        let Some(previous) = self.undo.pop_back() else {
            return false;
        };
        self.redo
            .push(std::mem::replace(&mut self.current, previous));
        true
    }

    pub fn redo(&mut self) -> bool {
        self.finish_composition();
        let Some(next) = self.redo.pop() else {
            return false;
        };
        self.undo
            .push_back(std::mem::replace(&mut self.current, next));
        true
    }

    fn replacement_range(&self, explicit: Option<Range<usize>>) -> Range<usize> {
        explicit
            .map(|range| self.range_from_utf16(range))
            .or_else(|| self.marked.clone())
            .unwrap_or_else(|| self.selection())
    }

    fn replace(&mut self, range: Range<usize>, text: &str) -> bool {
        let before = self.current.clone();
        let changed = self.replace_without_history(range, text);
        if changed {
            self.record(before);
        }
        changed
    }

    fn replace_without_history(&mut self, range: Range<usize>, text: &str) -> bool {
        let head = range.start + text.len();
        let changed = self.text()[range.clone()] != *text;
        if changed {
            self.current.text.replace_range(range, text);
        }
        self.current.anchor = head;
        self.current.head = head;
        changed
    }

    fn record(&mut self, snapshot: Snapshot) {
        const HISTORY_LIMIT: usize = 100;
        if self.undo.len() == HISTORY_LIMIT {
            self.undo.pop_front();
        }
        self.undo.push_back(snapshot);
        self.redo.clear();
    }
}

fn byte_range(text: &str, range: Range<usize>) -> Range<usize> {
    fn byte_offset(text: &str, offset: usize) -> usize {
        let mut units = 0;
        for (index, ch) in text.char_indices() {
            if units >= offset {
                return index;
            }
            units += ch.len_utf16();
        }
        text.len()
    }
    let start = byte_offset(text, range.start);
    start..byte_offset(text, range.end.max(range.start))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EnterGesture {
    pub shift: bool,
    pub control: bool,
    pub command: bool,
    pub alt: bool,
    pub composing: bool,
    pub repeat: bool,
    pub claimed_by_overlay: bool,
    pub can_submit: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EnterAction {
    Pass,
    Newline,
    Consume,
    Submit { modified: bool },
}

impl EnterGesture {
    pub fn resolve(self) -> EnterAction {
        if self.alt
            || (self.control && self.command)
            || (self.shift && (self.control || self.command))
        {
            EnterAction::Pass
        } else if self.shift {
            EnterAction::Newline
        } else if self.composing {
            EnterAction::Pass
        } else if self.claimed_by_overlay || self.repeat || !self.can_submit {
            EnterAction::Consume
        } else {
            EnterAction::Submit {
                modified: self.control || self.command,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_and_undo_preserve_graphemes_and_direction() {
        let mut draft = Draft::new("one 👩‍💻\n好");
        draft.move_caret(Motion::LineStart, false);
        draft.move_caret(Motion::Left, false);
        draft.move_caret(Motion::Left, true);
        assert_eq!(&draft.text()[draft.selection()], "👩‍💻");
        assert!(draft.selection_reversed());
        assert!(draft.insert("a\r\nb"));
        assert_eq!(draft.text(), "one a\nb\n好");
        assert!(draft.undo());
        assert!(draft.selection_reversed());
        assert!(draft.redo());
        draft.move_caret(Motion::WordLeft, false);
        assert_eq!(draft.caret(), "one a\n".len());
    }

    #[test]
    fn composition_uses_relative_utf16_selection_and_one_undo_step() {
        let mut draft = Draft::new("a😀z");
        draft.select_to("a😀".len(), false);
        draft.mark_text(None, "😀好", Some(2..3));
        assert_eq!(draft.range_to_utf16(draft.selection()), 5..6);
        assert_eq!(draft.range_to_utf16(draft.marked().unwrap()), 3..6);
        draft.mark_text(None, "你", None);
        draft.commit_text(None, "你好");
        assert_eq!(draft.text(), "a😀你好z");
        assert!(!draft.is_composing());
        assert!(draft.undo());
        assert_eq!(draft.text(), "a😀z");
        assert!(!draft.undo());
    }

    #[test]
    fn enter_orders_modifiers_ime_overlay_and_repeat() {
        let enabled = EnterGesture {
            can_submit: true,
            ..EnterGesture::default()
        };
        assert_eq!(enabled.resolve(), EnterAction::Submit { modified: false });
        assert_eq!(
            EnterGesture {
                command: true,
                ..enabled
            }
            .resolve(),
            EnterAction::Submit { modified: true }
        );
        assert_eq!(
            EnterGesture {
                shift: true,
                composing: true,
                ..enabled
            }
            .resolve(),
            EnterAction::Newline
        );
        assert_eq!(
            EnterGesture {
                composing: true,
                ..enabled
            }
            .resolve(),
            EnterAction::Pass
        );
        assert_eq!(
            EnterGesture {
                alt: true,
                ..enabled
            }
            .resolve(),
            EnterAction::Pass
        );
        assert_eq!(
            EnterGesture {
                repeat: true,
                ..enabled
            }
            .resolve(),
            EnterAction::Consume
        );
        assert_eq!(
            EnterGesture {
                claimed_by_overlay: true,
                ..enabled
            }
            .resolve(),
            EnterAction::Consume
        );
        assert_eq!(EnterGesture::default().resolve(), EnterAction::Consume);
    }
}
