use std::collections::{HashMap, HashSet};

use dsh_ui_prelude::Locale;

use super::models_copy;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApiKeyFailure {
    Blank,
    IllegalCharacters,
}

impl ApiKeyFailure {
    pub fn copy_key(self) -> &'static str {
        match self {
            Self::Blank => "keyBlank",
            Self::IllegalCharacters => "keyIllegalCharacters",
        }
    }
}

/// Empty means retain the stored key; nonempty whitespace and wrapped pastes are errors.
pub fn api_key_failure(draft: &str) -> Option<ApiKeyFailure> {
    if draft.is_empty() {
        return None;
    }
    let value = draft.trim_matches(|ch: char| {
        matches!(ch, '\u{0009}'..='\u{000d}' | ' ' | '\u{00a0}' | '\u{1680}'
            | '\u{2000}'..='\u{200a}' | '\u{2028}' | '\u{2029}' | '\u{202f}'
            | '\u{205f}' | '\u{3000}' | '\u{feff}')
    });
    if value.is_empty() {
        return Some(ApiKeyFailure::Blank);
    }
    let bytes = value.as_bytes();
    let quoted =
        bytes.len() > 1 && matches!(bytes[0], b'\'' | b'"' | b'`') && bytes.first() == bytes.last();
    let assignment = value.split_once('=').is_some_and(|(name, rest)| {
        name.as_bytes().first().is_some_and(u8::is_ascii_uppercase)
            && name
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
            && !rest.is_empty()
            && !rest.starts_with('=')
    });
    (quoted || assignment || !bytes.iter().all(|b| (0x21..=0x7e).contains(b)))
        .then_some(ApiKeyFailure::IllegalCharacters)
}

/// Display product copy without changing the identifier submitted to settings.
pub fn protocol_label<'a>(locale: Locale, protocol: &'a str) -> &'a str {
    let key = match protocol {
        "openai-completions" => "protocolOpenAiCompletions",
        "openai-responses" => "protocolOpenAiResponses",
        "anthropic-messages" => "protocolAnthropicMessages",
        "google-generative-ai" => "protocolGemini",
        _ => return protocol,
    };
    models_copy(locale, key).unwrap_or(protocol)
}

pub fn protocol_needs_key(protocol: Option<&str>) -> bool {
    protocol == Some("google-generative-ai")
}

/// Preserve schema ordering; Gemini only sends these four fixed effort names.
pub fn protocol_reasoning_levels<'a>(
    protocol: Option<&str>,
    levels: &'a [String],
) -> (Vec<&'a str>, bool) {
    let fixed = protocol_needs_key(protocol);
    let levels = levels
        .iter()
        .map(String::as_str)
        .filter(|level| !fixed || matches!(*level, "minimal" | "low" | "medium" | "high"))
        .collect();
    (levels, fixed)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CapacityField {
    ContextWindow,
    MaxTokens,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DropHalf {
    Before,
    After,
}

/// Identity and unfinished presentation fields for one editor row.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ModelRowState {
    pub key: u64,
    pub expanded: bool,
    pub editing: HashMap<CapacityField, String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModelRowOrder {
    pub dragging: bool,
    pub target: Option<DropHalf>,
    pub can_drop: bool,
}

/// One controller per editor. The card owns the drafts and moves them in the same action.
#[derive(Default)]
pub struct ModelRows {
    rows: Vec<ModelRowState>,
    next_key: u64,
    dragged: Option<u64>,
    target: Option<(u64, DropHalf)>,
}

impl ModelRows {
    /// Reconcile length before rendering after add, delete, or reset.
    pub fn sync(&mut self, len: usize) -> &[ModelRowState] {
        self.rows.truncate(len);
        while self.rows.len() < len {
            self.rows.push(ModelRowState {
                key: self.next_key,
                ..Default::default()
            });
            self.next_key += 1;
        }
        &self.rows
    }

    pub fn order(&self, index: usize, disabled: bool) -> Option<ModelRowOrder> {
        let key = self.rows.get(index)?.key;
        Some(ModelRowOrder {
            dragging: self.dragged == Some(key),
            target: self
                .target
                .filter(|(target, _)| *target == key)
                .map(|(_, half)| half),
            can_drop: !disabled && self.dragged.is_some(),
        })
    }

    pub fn toggle(&mut self, index: usize) {
        if let Some(row) = self.rows.get_mut(index) {
            row.expanded = !row.expanded;
        }
    }

    pub fn edit(&mut self, index: usize, field: CapacityField, text: Option<String>) {
        if let Some(row) = self.rows.get_mut(index) {
            if let Some(text) = text {
                row.editing.insert(field, text);
            } else {
                row.editing.remove(&field);
            }
        }
    }

    pub fn forget(&mut self, removed: &HashSet<usize>) {
        let mut index = 0;
        self.rows.retain(|_| {
            let keep = !removed.contains(&index);
            index += 1;
            keep
        });
        self.end_drag();
    }

    pub fn reset(&mut self, len: usize) {
        self.rows.clear();
        self.sync(len);
        self.end_drag();
    }

    pub fn start_drag(&mut self, index: usize) {
        if let Some(row) = self.rows.get(index) {
            self.dragged = Some(row.key);
        }
    }

    pub fn end_drag(&mut self) {
        self.dragged = None;
        self.target = None;
    }

    pub fn drag_over(&mut self, index: usize, half: DropHalf) {
        if let Some(row) = self.rows.get(index) {
            self.target = Some((row.key, half));
        }
    }

    pub fn drag_leave(&mut self, index: usize) {
        if let Some(row) = self.rows.get(index)
            && self.target.is_some_and(|(key, _)| key == row.key)
        {
            self.target = None;
        }
    }

    pub fn drop_at<T>(
        &mut self,
        models: &mut [T],
        index: usize,
        half: DropHalf,
        disabled: bool,
    ) -> bool {
        self.sync(models.len());
        let from = self
            .rows
            .iter()
            .position(|row| Some(row.key) == self.dragged);
        let moved = index < models.len()
            && from.is_some_and(|from| {
                let insertion = index + usize::from(half == DropHalf::After);
                let to = insertion - usize::from(insertion > from);
                self.move_to(models, from, to, disabled)
            });
        self.end_drag();
        moved
    }

    /// Move by one position for a keyboard reorder; returns whether the draft changed.
    pub fn move_adjacent<T>(
        &mut self,
        models: &mut [T],
        index: usize,
        down: bool,
        disabled: bool,
    ) -> bool {
        self.sync(models.len());
        let to = if down {
            index.checked_add(1)
        } else {
            index.checked_sub(1)
        };
        to.is_some_and(|to| self.move_to(models, index, to, disabled))
    }

    fn move_to<T>(&mut self, models: &mut [T], from: usize, to: usize, disabled: bool) -> bool {
        if disabled || from == to || from >= models.len() || to >= models.len() {
            return false;
        }
        if from < to {
            models[from..=to].rotate_left(1);
            self.rows[from..=to].rotate_left(1);
        } else {
            models[to..=from].rotate_right(1);
            self.rows[to..=from].rotate_right(1);
        }
        true
    }
}
