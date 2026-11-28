//! Session-row watermark accounting, ported from `rows/WorkspaceBrowser.tsx`.
//!
//! A watermark is the count of non-blank Session rows visible per group. Blank
//! rows are always visible and never counted. User expansion can raise a mark
//! without bound (`f64::INFINITY` mirrors the TypeScript `Infinity` commit),
//! while attention-bearing rows raise it automatically only up to
//! [`SESSION_WATERMARK_AUTO_MAX`].

use std::collections::HashMap;

use crate::units::u163a::model::SessionId;
use crate::units::u163a::tree::SessionNode;

/// Column slide length (--ds-transition-duration-slow): rail-search focus waits
/// it out because focusing forces a synchronous layout that would jank the slide.
pub const EXPAND_SLIDE_MS: u64 = 300;
/// Pause between the latest keystroke and a Host content-search request.
pub const SEARCH_DEBOUNCE_MS: u64 = 250;
/// `session.search` wire bound, measured in JavaScript UTF-16 code units.
pub const SEARCH_QUERY_MAX_CODE_UNITS: usize = 500;
/// Non-blank Session rows visible per Workspace while no Session raises its watermark.
pub const SESSION_WATERMARK_BASE: u32 = 5;
/// Highest watermark that attention-bearing Sessions raise automatically;
/// Show-more and search reveals may exceed it.
pub const SESSION_WATERMARK_AUTO_MAX: u32 = 50;

/// Rows projected through a watermark: the visible prefix plus the hidden count.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WatermarkedRows {
    pub rows: Vec<SessionNode>,
    pub hidden_count: usize,
}

impl WatermarkedRows {
    /// Every non-blank row is visible, so the button reads "Show less".
    pub fn sessions_expanded(&self) -> bool {
        self.hidden_count == 0
    }
}

/// Show the blank row plus the first `watermark` non-blank rows, in list order.
pub fn watermark_rows(sessions: &[SessionNode], watermark: f64) -> WatermarkedRows {
    let mut count = 0_usize;
    let mut rows = Vec::new();
    for session in sessions {
        if session.blank {
            rows.push(session.clone());
            continue;
        }
        count += 1;
        if (count as f64) <= watermark {
            rows.push(session.clone());
        }
    }
    WatermarkedRows {
        hidden_count: sessions.len() - rows.len(),
        rows,
    }
}

/// Smallest watermark covering every non-blank row within the automatic maximum
/// that is running, has a running child, awaits the user, carries an unread
/// completion, or is current — plus the reveal target at any position.
pub fn required_watermark(
    sessions: &[SessionNode],
    current: Option<&SessionId>,
    reveal_session_id: Option<&SessionId>,
) -> u32 {
    let mut index = 0_u32;
    let mut required = 0_u32;
    for session in sessions {
        if session.blank {
            continue;
        }
        index += 1;
        let attention = index <= SESSION_WATERMARK_AUTO_MAX
            && (session.running
                || session.running_subagent_count > 0
                || session.pending_interaction.is_some()
                || session.completed
                || current == Some(&session.id));
        if attention || reveal_session_id == Some(&session.id) {
            required = index;
        }
    }
    required
}

/// Raise each listed group's watermark to its requirement. Marks only ever move
/// upward; an absent key reads as the base watermark.
pub fn raise_watermarks(
    marks: &HashMap<String, f64>,
    required: &HashMap<String, u32>,
) -> HashMap<String, f64> {
    let mut raised = marks.clone();
    for (key, watermark) in required {
        let current = raised
            .get(key)
            .copied()
            .unwrap_or(SESSION_WATERMARK_BASE as f64);
        if (*watermark as f64) > current {
            raised.insert(key.clone(), *watermark as f64);
        }
    }
    raised
}

/// Per-group raised watermarks; an absent key means the base watermark.
/// `motion_key` advances on user-driven watermark changes so the row animator
/// settles them; automatic raises animate.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WatermarkLedger {
    pub marks: HashMap<String, f64>,
    pub motion_key: u64,
}

impl WatermarkLedger {
    pub fn watermark_for(&self, key: &str) -> f64 {
        self.marks
            .get(key)
            .copied()
            .unwrap_or(SESSION_WATERMARK_BASE as f64)
    }

    /// Raising is monotonic and never commits a lower frame first; returns
    /// whether any mark moved.
    pub fn raise_required(&mut self, required: &HashMap<String, u32>) -> bool {
        let raised = raise_watermarks(&self.marks, required);
        if raised != self.marks {
            self.marks = raised;
            true
        } else {
            false
        }
    }

    /// Drop the marks matching `drop` and advance the motion key. No-op when
    /// nothing matches.
    pub fn drop_matching(&mut self, drop: impl Fn(&str) -> bool) {
        if !self.marks.keys().any(|key| drop(key)) {
            return;
        }
        self.marks.retain(|key, _| !drop(key));
        self.motion_key += 1;
    }

    /// The overflow button commit: when already expanded the group collapses
    /// back to the base watermark; otherwise the mark rises by one base page,
    /// or without bound when the remainder fits in one page.
    pub fn overflow_click(&mut self, key: &str, visible: &WatermarkedRows) {
        if visible.sessions_expanded() {
            self.drop_matching(|candidate| candidate == key);
            return;
        }
        let watermark = self.watermark_for(key);
        let next = if visible.hidden_count <= SESSION_WATERMARK_BASE as usize {
            f64::INFINITY
        } else {
            watermark + SESSION_WATERMARK_BASE as f64
        };
        self.marks.insert(key.to_owned(), next);
        self.motion_key += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(id: &str, blank: bool) -> SessionNode {
        SessionNode {
            id: id.to_owned(),
            blank,
            ..SessionNode::default()
        }
    }

    #[test]
    fn watermark_rows_keeps_blank_rows_uncounted() {
        let sessions = vec![
            node("blank", true),
            node("a", false),
            node("b", false),
            node("c", false),
        ];
        let visible = watermark_rows(&sessions, 1.0);
        assert_eq!(visible.rows.len(), 2);
        assert_eq!(visible.rows[0].id, "blank");
        assert_eq!(visible.rows[1].id, "a");
        assert_eq!(visible.hidden_count, 2);
    }

    #[test]
    fn watermark_rows_infinity_shows_everything() {
        let sessions: Vec<_> = (0..20).map(|i| node(&i.to_string(), false)).collect();
        let visible = watermark_rows(&sessions, f64::INFINITY);
        assert_eq!(visible.hidden_count, 0);
        assert!(visible.sessions_expanded());
    }

    #[test]
    fn required_watermark_picks_last_attention_position() {
        let mut sessions: Vec<_> = (0..10).map(|i| node(&i.to_string(), false)).collect();
        sessions[3].running = true;
        sessions[7].completed = true;
        assert_eq!(required_watermark(&sessions, None, None), 8);
        sessions[7].completed = false;
        assert_eq!(required_watermark(&sessions, None, None), 4);
    }

    #[test]
    fn required_watermark_honors_reveal_beyond_attention() {
        let sessions: Vec<_> = (0..10).map(|i| node(&i.to_string(), false)).collect();
        assert_eq!(
            required_watermark(&sessions, None, Some(&"9".to_owned())),
            10
        );
    }

    #[test]
    fn required_watermark_ignores_attention_beyond_auto_max() {
        let mut sessions: Vec<_> = (0..60).map(|i| node(&i.to_string(), false)).collect();
        sessions[55].running = true;
        assert_eq!(required_watermark(&sessions, None, None), 0);
        // The current session at any position inside the max still counts.
        sessions[49].running = true;
        assert_eq!(required_watermark(&sessions, None, None), 50);
    }

    #[test]
    fn required_watermark_skips_blank_rows_in_positions() {
        let sessions = vec![node("b", true), node("x", false)];
        assert_eq!(
            required_watermark(&sessions, Some(&"x".to_owned()), None),
            1
        );
    }

    #[test]
    fn raise_watermarks_only_moves_upward() {
        let mut marks = HashMap::new();
        marks.insert("g".to_owned(), 40.0_f64);
        let mut required = HashMap::new();
        required.insert("g".to_owned(), 10_u32);
        required.insert("h".to_owned(), 9_u32);
        let raised = raise_watermarks(&marks, &required);
        assert_eq!(raised.get("g"), Some(&40.0));
        assert_eq!(raised.get("h"), Some(&9.0));
    }

    #[test]
    fn raise_watermarks_treats_absent_key_as_base() {
        let marks = HashMap::new();
        let mut required = HashMap::new();
        required.insert("g".to_owned(), 3_u32);
        let raised = raise_watermarks(&marks, &required);
        assert!(!raised.contains_key("g"));
        required.insert("g".to_owned(), 6_u32);
        let raised = raise_watermarks(&marks, &required);
        assert_eq!(raised.get("g"), Some(&6.0));
    }

    #[test]
    fn overflow_click_pages_then_unbounds() {
        let mut ledger = WatermarkLedger::default();
        let sessions: Vec<_> = (0..30).map(|i| node(&i.to_string(), false)).collect();
        let visible = watermark_rows(&sessions, ledger.watermark_for("g"));
        assert_eq!(visible.hidden_count, 25);
        ledger.overflow_click("g", &visible);
        assert_eq!(ledger.watermark_for("g"), 10.0);
        assert_eq!(ledger.motion_key, 1);
        // hiddenCount (20) > base: another page.
        let visible = watermark_rows(&sessions, ledger.watermark_for("g"));
        ledger.overflow_click("g", &visible);
        assert_eq!(ledger.watermark_for("g"), 15.0);
        // hiddenCount (15) > base: another page.
        let visible = watermark_rows(&sessions, ledger.watermark_for("g"));
        ledger.overflow_click("g", &visible);
        assert_eq!(ledger.watermark_for("g"), 20.0);
        // hiddenCount (10) > base: another page.
        let visible = watermark_rows(&sessions, ledger.watermark_for("g"));
        ledger.overflow_click("g", &visible);
        assert_eq!(ledger.watermark_for("g"), 25.0);
        // hiddenCount (5) <= base: unbounded.
        let visible = watermark_rows(&sessions, ledger.watermark_for("g"));
        ledger.overflow_click("g", &visible);
        assert_eq!(ledger.watermark_for("g"), f64::INFINITY);
        // Now expanded: clicking drops the mark entirely.
        let visible = watermark_rows(&sessions, ledger.watermark_for("g"));
        assert!(visible.sessions_expanded());
        ledger.overflow_click("g", &visible);
        assert_eq!(ledger.watermark_for("g"), SESSION_WATERMARK_BASE as f64);
    }

    #[test]
    fn drop_matching_is_noop_without_match() {
        let mut ledger = WatermarkLedger::default();
        ledger.drop_matching(|key| key == "missing");
        assert_eq!(ledger.motion_key, 0);
    }
}
