//! Merge the host turn outline with loaded rail items (`chat/turn-rail-items.ts`).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::chat_nodes::TurnNavigationItem;

/// How the rail reaches one Turn.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum TurnRailAnchor {
    Loaded { key: String },
    Unloaded { seq: u64 },
}

/// One rail mark: loaded Turns scroll directly; unloaded Turns page history first.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TurnRailItem {
    pub turn: u32,
    pub prompt: String,
    pub response: String,
    pub anchor: TurnRailAnchor,
}

#[derive(Clone, Debug)]
struct OutlineEntry {
    turn: u32,
    seq: u64,
    prompt: String,
    response: String,
}

fn safe_non_negative_integer(value: &Value) -> Option<u64> {
    let number = value.as_f64()?;
    if !number.is_finite()
        || number.fract() != 0.0
        || number < 0.0
        || number > 9_007_199_254_740_991.0
    {
        return None;
    }
    // `Object.is(seq, -0)` is malformed in the source contract.
    if number == 0.0 && number.is_sign_negative() {
        return None;
    }
    Some(number as u64)
}

/// Structurally narrow one wire outline entry. Load-bearing turn/seq damage
/// drops the entry; malformed decorative previews degrade to empty strings.
fn outline_entry(value: &Value) -> Option<OutlineEntry> {
    let object = value.as_object()?;
    let turn = safe_non_negative_integer(object.get("turn")?)?;
    let seq = safe_non_negative_integer(object.get("seq")?)?;
    let turn = u32::try_from(turn).ok()?;
    Some(OutlineEntry {
        turn,
        seq,
        prompt: object
            .get("prompt")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        response: object
            .get("response")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
    })
}

fn outline_entries(outline: &Value) -> &[Value] {
    outline.as_array().map_or(&[], Vec::as_slice)
}

/// Merge the host outline with loaded rail items into the full ascending ladder.
/// A turn present on both sides keeps its loaded anchor and uses outline text
/// only where the loaded window has no preview.
pub fn merge_turn_rail_items(loaded: &[TurnNavigationItem], outline: &Value) -> Vec<TurnRailItem> {
    let mut by_turn = BTreeMap::<u32, TurnRailItem>::new();
    for raw in outline_entries(outline) {
        let Some(entry) = outline_entry(raw) else {
            continue;
        };
        by_turn.insert(
            entry.turn,
            TurnRailItem {
                turn: entry.turn,
                prompt: entry.prompt.to_owned(),
                response: entry.response.to_owned(),
                anchor: TurnRailAnchor::Unloaded { seq: entry.seq },
            },
        );
    }
    for item in loaded {
        let preview = by_turn.get(&item.turn);
        by_turn.insert(
            item.turn,
            TurnRailItem {
                turn: item.turn,
                prompt: if item.prompt.is_empty() {
                    preview.map_or_else(String::new, |item| item.prompt.clone())
                } else {
                    item.prompt.clone()
                },
                response: if item.response.is_empty() {
                    preview.map_or_else(String::new, |item| item.response.clone())
                } else {
                    item.response.clone()
                },
                anchor: TurnRailAnchor::Loaded {
                    key: item.anchor_key.clone(),
                },
            },
        );
    }
    by_turn.into_values().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn malformed_wire_entries_drop_but_previews_degrade() {
        let merged = merge_turn_rail_items(
            &[],
            &json!([
                {"turn":2,"seq":20,"prompt":"p","response":"r"},
                {"turn":1,"seq":10,"prompt":4},
                {"turn":-1,"seq":0},
                {"turn":3,"seq":-0.0}
            ]),
        );
        assert_eq!(merged.len(), 2);
        assert_eq!(merged[0].turn, 1);
        assert_eq!(merged[0].prompt, "");
        assert_eq!(merged[0].response, "");
        assert_eq!(merged[1].anchor, TurnRailAnchor::Unloaded { seq: 20 });
    }

    #[test]
    fn loaded_anchor_wins_and_outline_fills_empty_preview() {
        let merged = merge_turn_rail_items(
            &[TurnNavigationItem {
                turn: 2,
                anchor_key: "node".into(),
                prompt: String::new(),
                response: "loaded".into(),
            }],
            &json!([{"turn":2,"seq":20,"prompt":"outline","response":"outline response"}]),
        );
        assert_eq!(merged[0].prompt, "outline");
        assert_eq!(merged[0].response, "loaded");
        assert_eq!(
            merged[0].anchor,
            TurnRailAnchor::Loaded { key: "node".into() }
        );
    }
}
