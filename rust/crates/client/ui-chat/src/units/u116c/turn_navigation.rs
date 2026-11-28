//! Loaded-turn navigation rail projection.

use crate::units::u115a::model::AssistantBlock;

use super::chat_nodes::{
    ChatLocationNodeIndex, ChatNode, ChatNodeData, ChatNodeStore, TurnNavigationItem,
};

pub const PROMPT_PREVIEW_LIMIT: usize = 50;
pub const RESPONSE_PREVIEW_LIMIT: usize = 120;

fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

fn utf16_prefix(text: &str, units: usize) -> String {
    let units: Vec<u16> = text.encode_utf16().take(units).collect();
    String::from_utf16_lossy(&units)
}

/// Join rendered text, collapse whitespace, and cap at `limit` UTF-16 code
/// units with a trailing ellipsis when clipped. Rust strings cannot contain
/// unpaired surrogates, so the two-unit halves of astral scalars remain atomic.
pub fn preview<'a>(parts: impl IntoIterator<Item = &'a str>, limit: usize) -> String {
    let mut text = String::new();
    let mut unread = false;
    for part in parts {
        if utf16_len(&text) >= limit * 2 {
            unread = true;
            break;
        }
        let clipped = utf16_len(part) > limit * 2;
        let chunk = if clipped {
            utf16_prefix(part, limit * 2)
        } else {
            part.to_owned()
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
    let normalized = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if utf16_len(&normalized) > limit - 1 {
        return format!("{}…", utf16_prefix(&normalized, limit - 1).trim_end());
    }
    if unread {
        format!("{normalized}…")
    } else {
        normalized
    }
}

pub fn prompt_text(node: &ChatNode) -> String {
    let ChatNodeData::User(data) = &node.data else {
        return String::new();
    };
    preview(
        data.content.iter().filter_map(|block| block.as_text()),
        PROMPT_PREVIEW_LIMIT,
    )
}

pub fn response_text(node: &ChatNode) -> String {
    let ChatNodeData::AssistantStep(data) = &node.data else {
        return String::new();
    };
    preview(
        data.blocks.iter().filter_map(|block| match block {
            AssistantBlock::Text { text } => Some(text.as_str()),
            _ => None,
        }),
        RESPONSE_PREVIEW_LIMIT,
    )
}

/// Whether two items carry the same rail state, so readers can retain arrays.
pub fn same_turn_navigation_item(
    left: Option<&TurnNavigationItem>,
    right: Option<&TurnNavigationItem>,
) -> bool {
    match (left, right) {
        (None, None) => true,
        (Some(left), Some(right)) => {
            left.turn == right.turn
                && left.anchor_key == right.anchor_key
                && left.prompt == right.prompt
                && left.response == right.response
        }
        _ => false,
    }
}

/// Project one loaded Turn into its rail item.
pub fn turn_navigation_item(
    turn: u32,
    locations: &ChatLocationNodeIndex,
    nodes: &ChatNodeStore,
) -> Option<TurnNavigationItem> {
    let loaded: Vec<&ChatNode> = locations
        .get_turn(turn)
        .iter()
        .filter_map(|key| nodes.get(key))
        .filter(|node| node.is_visible())
        .collect();
    let user = loaded.iter().copied().find(|node| node.kind == "user");
    let anchor = user.or_else(|| loaded.first().copied())?;
    let response = loaded
        .iter()
        .copied()
        .rev()
        .find(|node| !response_text(node).is_empty());
    Some(TurnNavigationItem {
        turn,
        anchor_key: anchor.key.clone(),
        prompt: user.map_or_else(String::new, prompt_text),
        response: response.map_or_else(String::new, response_text),
    })
}
