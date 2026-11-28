//! Exact port of `conversation-nodes/turn-navigation.ts`.
//!
//! Loaded-Turn rail projection: bounded prompt/response previews with
//! whitespace collapsing and trailing ellipses.

use std::collections::BTreeMap;

use super::store::{MutableChatLocationIndex, NodeLookup};

/// Sized to the rail card's clamps (one prompt line, up to three response
/// lines) and mirrored by the turnOutline projection.
const PROMPT_PREVIEW_LIMIT: usize = 50;
const RESPONSE_PREVIEW_LIMIT: usize = 120;

/// Join rendered text, collapse whitespace, and cap at `limit` with a trailing
/// ellipsis when clipped.
/// Length in UTF-16 code units, matching JavaScript string semantics.
fn utf16_len(text: &str) -> usize {
    text.chars().map(char::len_utf16).sum()
}

/// Truncate to at most `units` UTF-16 code units, rounding down to a char
/// boundary (JavaScript `slice` could split a surrogate pair; native strings
/// cannot represent lone surrogates, so astral characters are kept whole).
fn utf16_take(text: &str, units: usize) -> String {
    let mut used = 0;
    let mut end = text.len();
    for (index, ch) in text.char_indices() {
        if used + ch.len_utf16() > units {
            end = index;
            break;
        }
        used += ch.len_utf16();
    }
    text[..end].to_string()
}

fn preview<'a>(parts: impl Iterator<Item = &'a str>, limit: usize) -> String {
    let mut text = String::new();
    let mut unread = false;
    for part in parts {
        if utf16_len(&text) >= limit * 2 {
            unread = true;
            break;
        }
        // Per-part bound: one huge text block must not be concatenated whole
        // for a preview this short.
        let clipped = utf16_len(part) > limit * 2;
        let chunk: String = if clipped {
            utf16_take(part, limit * 2)
        } else {
            part.to_string()
        };
        if text.is_empty() {
            text.push_str(&chunk);
        } else {
            text.push(' ');
            text.push_str(&chunk);
        }
        if clipped {
            unread = true;
            break;
        }
    }
    let normalized = normalize_whitespace(&text);
    if utf16_len(&normalized) > limit - 1 {
        let truncated = utf16_take(&normalized, limit - 1);
        return format!("{}…", truncated.trim_end());
    }
    if unread {
        format!("{normalized}…")
    } else {
        normalized
    }
}

/// `\s+/g` collapse with trim; `\s` in JS is Unicode whitespace plus a few
/// control characters — approximate with `char::is_whitespace` (documented in
/// the module README as the native equivalent).
fn normalize_whitespace(text: &str) -> String {
    let mut out = String::new();
    let mut pending_space = false;
    let mut started = false;
    for ch in text.chars() {
        if ch.is_whitespace() {
            if started {
                pending_space = true;
            }
            continue;
        }
        if pending_space {
            out.push(' ');
            pending_space = false;
        }
        out.push(ch);
        started = true;
    }
    out
}

fn prompt_text(data: &dsh_prelude::serde_json::Value) -> String {
    let empty = Vec::new();
    let content = data
        .get("content")
        .and_then(dsh_prelude::serde_json::Value::as_array)
        .unwrap_or(&empty);
    preview(
        content.iter().filter_map(|block| {
            (block
                .get("type")
                .and_then(dsh_prelude::serde_json::Value::as_str)
                == Some("text"))
            .then(|| block.get("text")?.as_str())
            .flatten()
        }),
        PROMPT_PREVIEW_LIMIT,
    )
}

fn response_text(data: &dsh_prelude::serde_json::Value) -> String {
    let empty = Vec::new();
    let blocks = data
        .get("blocks")
        .and_then(dsh_prelude::serde_json::Value::as_array)
        .unwrap_or(&empty);
    preview(
        blocks.iter().filter_map(|block| {
            (block
                .get("kind")
                .and_then(dsh_prelude::serde_json::Value::as_str)
                == Some("text"))
            .then(|| block.get("text")?.as_str())
            .flatten()
        }),
        RESPONSE_PREVIEW_LIMIT,
    )
}

/// One loaded Turn projected into the compact Chat navigation rail.
#[derive(Clone, Debug, PartialEq)]
pub struct TurnNavigationItem {
    pub turn: u32,
    /// Stable Conversation Context key the rail scrolls to.
    pub anchor_key: String,
    /// Bounded prompt preview; empty when the loaded window starts mid-Turn.
    pub prompt: String,
    /// Bounded assistant-response preview; empty until the Turn answers.
    pub response: String,
}

/// Whether two items carry the same rail state (`sameTurnNavigationItem`).
pub fn same_turn_navigation_item(
    left: Option<&TurnNavigationItem>,
    right: Option<&TurnNavigationItem>,
) -> bool {
    left == right
}

/// Project one loaded Turn into its rail item.
///
/// @returns the item, or None when the Turn has no visible loaded node.
pub fn turn_navigation_item(
    turn: u32,
    locations: &MutableChatLocationIndex,
    nodes: &impl NodeLookup,
) -> Option<TurnNavigationItem> {
    let loaded: Vec<&super::model::ChatConversationViewNode> = locations
        .get_turn(turn)
        .iter()
        .filter_map(|key| nodes.get(key))
        .filter(|node| node.is_visible_chat_node())
        .collect();
    let user = loaded.iter().copied().find(|node| node.kind == "user");
    let anchor = user.or_else(|| loaded.first().copied())?;
    let response = loaded
        .iter()
        .rev()
        .find(|node| !response_text(&node.data).is_empty());
    Some(TurnNavigationItem {
        turn,
        anchor_key: anchor.key.clone(),
        prompt: user.map(|node| prompt_text(&node.data)).unwrap_or_default(),
        response: response
            .map(|node| response_text(&node.data))
            .unwrap_or_default(),
    })
}

/// Loaded-Turn rail projection accumulated alongside the node store
/// (`MutableTurnNavigationIndex`).
///
/// A structural change re-derives the Turn set; a content-only upsert
/// re-derives only the Turns whose nodes moved. The published vector changes
/// exactly when an item changes.
#[derive(Debug, Default)]
pub struct MutableTurnNavigationIndex {
    current: Vec<TurnNavigationItem>,
    by_turn: BTreeMap<u32, TurnNavigationItem>,
}

impl MutableTurnNavigationIndex {
    pub fn new() -> Self {
        Self::default()
    }

    /// Loaded Turns that have a visible anchor, in timeline order.
    pub fn items(&self) -> &[TurnNavigationItem] {
        &self.current
    }

    /// Re-derive the whole Turn set; runs only when the loaded structure moves.
    pub fn rebuild(
        &mut self,
        timeline: &super::model::ChatTimelineSnapshot,
        locations: &MutableChatLocationIndex,
        nodes: &impl NodeLookup,
    ) {
        let mut next = Vec::new();
        let mut by_turn = BTreeMap::new();
        for turn in &timeline.turn_order {
            let Some(derived) = turn_navigation_item(*turn, locations, nodes) else {
                continue;
            };
            // Keep the previous allocation when nothing observable changed.
            let item = match self.by_turn.get(turn) {
                Some(previous) if same_turn_navigation_item(Some(previous), Some(&derived)) => {
                    previous.clone()
                }
                _ => derived,
            };
            by_turn.insert(*turn, item.clone());
            next.push(item);
        }
        self.by_turn = by_turn;
        if next != self.current {
            self.current = next;
        }
    }

    /// Re-derive only the Turns a content-only upsert touched.
    pub fn touch(
        &mut self,
        turns: &std::collections::BTreeSet<u32>,
        locations: &MutableChatLocationIndex,
        nodes: &impl NodeLookup,
    ) {
        if turns.is_empty() {
            return;
        }
        let mut changed = false;
        let mut next = self.current.clone();
        for (index, item) in next.iter_mut().enumerate() {
            if !turns.contains(&item.turn) {
                continue;
            }
            let derived = turn_navigation_item(item.turn, locations, nodes);
            let keep = match (&derived, &*item) {
                (Some(derived), current)
                    if same_turn_navigation_item(Some(current), Some(derived)) =>
                {
                    true
                }
                _ => false,
            };
            if keep {
                continue;
            }
            if let Some(derived) = derived {
                self.by_turn.insert(item.turn, derived.clone());
                *item = derived;
                changed = true;
            } else {
                // A Turn whose anchor disappeared keeps its rail item in the
                // oracle (`derived === undefined` returns the old item).
                let _ = index;
            }
        }
        if changed {
            self.current = next;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_collapses_and_ellipsizes() {
        let text = preview(["hello   world\nagain"].into_iter(), 50);
        assert_eq!(text, "hello world again");
        let long = "x".repeat(200);
        let text = preview([long.as_str()].into_iter(), 50);
        assert!(text.ends_with('…'));
        assert!(text.chars().count() <= 50);
    }
}
