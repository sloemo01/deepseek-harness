//! Fixed-pitch virtualized turn-navigation rail.
//!
//! The interaction geometry is toolkit-neutral and mirrors the web rail:
//! 10px mark pitch, 6px rail insets, 24px fade exclusion, three marks of
//! overscan, imperative activation/centering, unloaded-anchor identity, and
//! reduced-motion-sensitive scroll behavior.

use std::collections::BTreeMap;

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;

use crate::units::u115a::projection::TurnNavigationItem;

pub const TURN_SPACING_PX: f32 = 10.0;
pub const RAIL_INSET_PX: f32 = 6.0;
pub const FADE_PX: f32 = 24.0;
pub const OVERSCAN_MARKS: usize = 3;
pub const MAX_RAIL_VIEWPORT_PX: f32 = 420.0;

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
    if number == 0.0 && number.is_sign_negative() {
        return None;
    }
    Some(number as u64)
}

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

/// Merge the host outline with loaded rail items into the full ascending ladder.
/// Loaded anchors win; outline text fills only empty loaded previews.
pub fn merge_turn_rail_items(loaded: &[TurnNavigationItem], outline: &Value) -> Vec<TurnRailItem> {
    let mut by_turn = BTreeMap::<u32, TurnRailItem>::new();
    let outline_entries: &[Value] = outline.as_array().map_or(&[], Vec::as_slice);
    for raw in outline_entries {
        let Some(entry) = outline_entry(raw) else {
            continue;
        };
        by_turn.insert(
            entry.turn,
            TurnRailItem {
                turn: entry.turn,
                prompt: entry.prompt,
                response: entry.response,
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

/// One materialized fixed-pitch mark in rail coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VirtualTurnMark {
    pub index: usize,
    pub start: f32,
    pub size: f32,
}

pub fn turn_mark_start(index: usize) -> f32 {
    RAIL_INSET_PX - TURN_SPACING_PX / 2.0 + index as f32 * TURN_SPACING_PX
}

pub fn turn_rail_total_size(count: usize) -> f32 {
    if count == 0 {
        return 0.0;
    }
    turn_mark_start(count - 1) + TURN_SPACING_PX + RAIL_INSET_PX - TURN_SPACING_PX / 2.0
}

/// Compute the bounded materialization window. Focus retains its neighboring
/// keyboard target even when the reader scrolls away, matching the oracle's
/// range extractor exactly.
pub fn virtual_turn_marks(
    count: usize,
    scroll_top: f32,
    viewport_height: f32,
    focused_index: Option<usize>,
) -> Vec<VirtualTurnMark> {
    if count == 0 || viewport_height <= 0.0 {
        return Vec::new();
    }
    let first = ((scroll_top - TURN_SPACING_PX * OVERSCAN_MARKS as f32) / TURN_SPACING_PX)
        .floor()
        .max(0.0) as usize;
    let last = ((scroll_top + viewport_height + TURN_SPACING_PX * OVERSCAN_MARKS as f32)
        / TURN_SPACING_PX)
        .ceil() as usize;
    let last = last.min(count);
    let mut indexes: Vec<usize> = (first..last).collect();
    if let Some(focused) = focused_index {
        let lower = focused.saturating_sub(1);
        let upper = focused.saturating_add(1).min(count.saturating_sub(1));
        for index in lower..=upper {
            if !indexes.contains(&index) {
                indexes.push(index);
            }
        }
        indexes.sort_unstable();
    }
    indexes
        .into_iter()
        .filter(|index| *index < count)
        .map(|index| VirtualTurnMark {
            index,
            start: turn_mark_start(index),
            size: TURN_SPACING_PX,
        })
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TurnScrollBehavior {
    Auto,
    Smooth,
    Instant,
}

/// Platform preference seam; GPUI hosts forward their reduced-motion setting.
pub fn preferred_scroll_behavior(reduced_motion: bool) -> TurnScrollBehavior {
    if reduced_motion {
        TurnScrollBehavior::Auto
    } else {
        TurnScrollBehavior::Smooth
    }
}

/// Center an index when requested, or only when its center lies inside the
/// fade-free band. The return value is the target scroll top and behavior.
pub fn turn_scroll_target(
    index: usize,
    count: usize,
    scroll_top: f32,
    viewport_height: f32,
    reveal_if_needed: bool,
    reduced_motion: bool,
) -> Option<(f32, TurnScrollBehavior)> {
    if index >= count || viewport_height <= 0.0 {
        return None;
    }
    let center = turn_mark_start(index) + TURN_SPACING_PX / 2.0;
    if reveal_if_needed
        && center >= scroll_top + FADE_PX
        && center <= scroll_top + viewport_height - FADE_PX
    {
        return None;
    }
    let total = turn_rail_total_size(count);
    let max = (total - viewport_height).max(0.0);
    let target = (center - viewport_height / 2.0).clamp(0.0, max);
    (target != scroll_top).then(|| {
        (
            target,
            if reduced_motion {
                TurnScrollBehavior::Auto
            } else {
                TurnScrollBehavior::Smooth
            },
        )
    })
}

/// Imperative controls for known turns; unknown turn numbers are ignored.
/// GPUI adapters implement this trait by owning their item snapshot and applying
/// returned scroll targets to their platform scroll handle.
pub trait TurnNavigatorHandle {
    fn activate_turn(&mut self, items: &[TurnRailItem], turn: u32) -> Option<TurnRailItem>;
    fn scroll_to_turn(
        &mut self,
        items: &[TurnRailItem],
        turn: u32,
    ) -> Option<(f32, TurnScrollBehavior)>;
}

/// Lane-owned controller state for shell adapters. It deliberately stores no
/// DOM or GPUI handle; those adapters apply the returned scroll target.
#[derive(Clone, Debug, Default)]
pub struct TurnNavigatorController {
    pub scroll_top: f32,
    pub viewport_height: f32,
    pub pointer_inside: bool,
    pub reduced_motion: bool,
    follow: Option<(usize, usize, f32)>,
}

impl TurnNavigatorController {
    pub fn index_of(items: &[TurnRailItem], turn: u32) -> Option<usize> {
        items.iter().position(|item| item.turn == turn)
    }

    pub fn scroll_target_for_turn(
        &self,
        items: &[TurnRailItem],
        turn: u32,
        reveal_if_needed: bool,
    ) -> Option<(f32, TurnScrollBehavior)> {
        let index = Self::index_of(items, turn)?;
        turn_scroll_target(
            index,
            items.len(),
            self.scroll_top,
            self.viewport_height,
            reveal_if_needed,
            self.reduced_motion,
        )
    }

    /// Active-turn follow used after layout. Pointer ownership suppresses rail
    /// motion under the reader's hand. Repeated identical state does not jump.
    pub fn follow_active_turn(
        &mut self,
        items: &[TurnRailItem],
        active_turn: Option<u32>,
    ) -> Option<(f32, TurnScrollBehavior)> {
        if self.viewport_height <= 0.0 {
            self.follow = None;
            return None;
        }
        if self.pointer_inside {
            return None;
        }
        let index = active_turn.and_then(|turn| Self::index_of(items, turn))?;
        let key = (index, items.len(), self.viewport_height);
        if self.follow == Some(key) {
            return None;
        }
        let behavior = if self.follow.is_some_and(|(_, count, height)| {
            count == items.len() && height == self.viewport_height
        }) {
            preferred_scroll_behavior(self.reduced_motion)
        } else {
            TurnScrollBehavior::Instant
        };
        self.follow = Some(key);
        turn_scroll_target(
            index,
            items.len(),
            self.scroll_top,
            self.viewport_height,
            true,
            self.reduced_motion,
        )
        .map(|(top, _)| (top, behavior))
    }
}

impl TurnNavigatorHandle for TurnNavigatorController {
    fn activate_turn(&mut self, items: &[TurnRailItem], turn: u32) -> Option<TurnRailItem> {
        Self::index_of(items, turn).map(|index| items[index].clone())
    }

    fn scroll_to_turn(
        &mut self,
        items: &[TurnRailItem],
        turn: u32,
    ) -> Option<(f32, TurnScrollBehavior)> {
        self.scroll_target_for_turn(items, turn, false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn bounded_window_includes_overscan_and_focus_neighbors() {
        let marks = virtual_turn_marks(500, 1000.0, 100.0, Some(250));
        assert_eq!(marks.first().unwrap().index, 97);
        assert!(marks.iter().any(|mark| mark.index == 250));
        assert!(marks.len() < 30);
        assert_eq!(marks[0].start, turn_mark_start(97));
    }

    #[test]
    fn centers_only_outside_fade_free_band() {
        assert_eq!(turn_scroll_target(20, 100, 150.0, 100.0, true, false), None);
        let (target, behavior) = turn_scroll_target(10, 100, 0.0, 100.0, true, false).unwrap();
        assert_eq!(target, 56.0);
        assert_eq!(behavior, TurnScrollBehavior::Smooth);
    }

    #[test]
    fn malformed_wire_entries_drop_and_loaded_anchor_wins() {
        let merged = merge_turn_rail_items(
            &[TurnNavigationItem {
                turn: 2,
                anchor_key: "node".into(),
                prompt: String::new(),
                response: "loaded".into(),
            }],
            &json!([
                {"turn":2,"seq":20,"prompt":"outline","response":"outline response"},
                {"turn":-1,"seq":0}
            ]),
        );
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].prompt, "outline");
        assert_eq!(merged[0].response, "loaded");
        assert_eq!(
            merged[0].anchor,
            TurnRailAnchor::Loaded { key: "node".into() }
        );
    }
}
