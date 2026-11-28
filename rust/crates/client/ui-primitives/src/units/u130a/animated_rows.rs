//! Platform-neutral keyed-row movement/entry/exit animation model.
//!
//! The oracle is a React class component because it must measure immediately
//! around a commit. GPUI owns layout asynchronously, so the measurable facts
//! (row rectangles, opacity, list/window intersection, readiness, reset keys)
//! are explicit inputs here. The transition decisions and generated keyframes
//! are the product behavior; a render adapter supplies fresh measurements and
//! consumes the plan.

use std::collections::{HashMap, HashSet};

pub const ROW_FADE_MS: u64 = 100;
pub const ROW_GLIDE_MS: u64 = 200;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RowRect {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl RowRect {
    pub const fn new(left: f32, top: f32, right: f32, bottom: f32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    pub fn width(self) -> f32 {
        self.right - self.left
    }

    pub fn height(self) -> f32 {
        self.bottom - self.top
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct VisibleViewport {
    pub top: f32,
    pub bottom: f32,
    pub left: f32,
    pub right: f32,
}

/// `visibleViewport(list)`: clip the list rectangle to the window rectangle.
pub fn visible_viewport(list: RowRect, window_width: f32, window_height: f32) -> VisibleViewport {
    VisibleViewport {
        top: 0.0f32.max(list.top),
        bottom: window_height.min(list.bottom),
        left: 0.0f32.max(list.left),
        right: window_width.min(list.right),
    }
}

pub fn intersects(row: RowRect, viewport: VisibleViewport) -> bool {
    row.bottom > viewport.top
        && row.top < viewport.bottom
        && row.right > viewport.left
        && row.left < viewport.right
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RowPosition {
    pub rect: RowRect,
    pub opacity: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RowSnapshot {
    pub viewport: VisibleViewport,
    pub positions: HashMap<String, RowPosition>,
    pub removed: HashMap<String, RowPosition>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum RowAnimation {
    Move {
        key: String,
        dx: f32,
        dy: f32,
        from_opacity: f32,
        duration_ms: u64,
    },
    Enter {
        key: String,
        duration_ms: u64,
    },
    Exit {
        key: String,
        opacity: f32,
        duration_ms: u64,
        left: f32,
        top: f32,
        width: f32,
        height: f32,
    },
}

impl RowAnimation {
    pub fn key(&self) -> &str {
        match self {
            Self::Move { key, .. } | Self::Enter { key, .. } | Self::Exit { key, .. } => key,
        }
    }

    pub fn duration_ms(&self) -> u64 {
        match self {
            Self::Move { duration_ms, .. }
            | Self::Enter { duration_ms, .. }
            | Self::Exit { duration_ms, .. } => *duration_ms,
        }
    }
}

/// Measured commit input equivalent to the DOM read the oracle performs.
#[derive(Clone, Debug)]
pub struct AnimatedRowsCommit {
    pub previous_keys: Vec<String>,
    pub next_keys: Vec<String>,
    pub previous_reset_key: String,
    pub next_reset_key: String,
    pub previous_ready: bool,
    pub next_ready: bool,
    pub reduced_motion: bool,
    pub animation_supported: bool,
    pub list_rect: RowRect,
    pub overlay_rect: RowRect,
    pub window_width: f32,
    pub window_height: f32,
    pub previous_positions: HashMap<String, RowPosition>,
    pub next_positions: HashMap<String, RowPosition>,
}

fn same_rows(previous: &[String], next: &[String]) -> bool {
    previous == next
}

/// `getSnapshotBeforeUpdate`: decide whether measurement is even eligible and
/// collect the exiting rows that intersect the pre-commit visible viewport.
pub fn snapshot_before_update(commit: &AnimatedRowsCommit, armed: bool) -> Option<RowSnapshot> {
    if !armed
        || same_rows(&commit.previous_keys, &commit.next_keys)
        || commit.previous_reset_key != commit.next_reset_key
        || !commit.previous_ready
        || !commit.next_ready
        || !commit.animation_supported
        || commit.reduced_motion
    {
        return None;
    }
    let viewport = visible_viewport(commit.list_rect, commit.window_width, commit.window_height);
    let next: HashSet<&str> = commit.next_keys.iter().map(String::as_str).collect();
    let removed = commit
        .previous_positions
        .iter()
        .filter(|(key, row)| !next.contains(key.as_str()) && intersects(row.rect, viewport))
        .map(|(key, row)| (key.clone(), *row))
        .collect();
    Some(RowSnapshot {
        viewport,
        positions: commit.previous_positions.clone(),
        removed,
    })
}

/// `componentDidUpdate`: plan movement first, entries second in next-row order,
/// and exits after them. Moving rows are skipped only when they intersect neither
/// the pre-commit nor post-commit visible viewport.
pub fn animation_plan(commit: &AnimatedRowsCommit, snapshot: &RowSnapshot) -> Vec<RowAnimation> {
    let viewport = visible_viewport(commit.list_rect, commit.window_width, commit.window_height);
    let mut out = Vec::new();
    for key in &commit.next_keys {
        let Some(row) = commit.next_positions.get(key) else {
            continue;
        };
        let previous = snapshot.positions.get(key);
        if !intersects(row.rect, viewport)
            && previous.is_none_or(|previous| !intersects(previous.rect, snapshot.viewport))
        {
            continue;
        }
        match previous {
            None => out.push(RowAnimation::Enter {
                key: key.clone(),
                duration_ms: ROW_FADE_MS,
            }),
            Some(previous) => {
                let dx = previous.rect.left - row.rect.left;
                let dy = previous.rect.top - row.rect.top;
                if dx != 0.0 || dy != 0.0 || previous.opacity != 1.0 {
                    out.push(RowAnimation::Move {
                        key: key.clone(),
                        dx,
                        dy,
                        from_opacity: previous.opacity,
                        duration_ms: ROW_GLIDE_MS,
                    });
                }
            }
        }
    }
    for (key, row) in &snapshot.removed {
        out.push(RowAnimation::Exit {
            key: key.clone(),
            opacity: row.opacity,
            duration_ms: ROW_FADE_MS,
            left: row.rect.left - commit.overlay_rect.left,
            top: row.rect.top - commit.overlay_rect.top,
            width: row.rect.width(),
            height: row.rect.height(),
        });
    }
    out
}

/// Interaction arm state. Pointer or keyboard capture inside the mounted list
/// arms movement permanently; resets/readiness changes settle without animation.
#[derive(Clone, Debug, Default)]
pub struct AnimatedRowsModel {
    pub armed: bool,
    pub active_movements: HashSet<String>,
    pub active_exits: HashSet<String>,
}

impl AnimatedRowsModel {
    pub fn pointer_or_key_down(&mut self) {
        self.armed = true;
    }

    pub fn clear(&mut self) {
        self.active_movements.clear();
        self.active_exits.clear();
    }

    pub fn apply_plan(&mut self, plan: &[RowAnimation]) {
        self.active_movements.clear();
        self.active_exits.clear();
        for animation in plan {
            match animation {
                RowAnimation::Move { key, .. } | RowAnimation::Enter { key, .. } => {
                    self.active_exits.remove(key);
                    self.active_movements.insert(key.clone());
                }
                RowAnimation::Exit { key, .. } => {
                    self.active_movements.remove(key);
                    self.active_exits.insert(key.clone());
                }
            }
        }
    }

    pub fn finish(&mut self, key: &str) {
        self.active_movements.remove(key);
        self.active_exits.remove(key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn commit() -> AnimatedRowsCommit {
        let previous_positions = [
            (
                "a".to_string(),
                RowPosition {
                    rect: RowRect::new(0.0, 0.0, 200.0, 32.0),
                    opacity: 1.0,
                },
            ),
            (
                "b".to_string(),
                RowPosition {
                    rect: RowRect::new(0.0, 34.0, 200.0, 66.0),
                    opacity: 1.0,
                },
            ),
        ]
        .into_iter()
        .collect();
        let next_positions = [
            (
                "b".to_string(),
                RowPosition {
                    rect: RowRect::new(0.0, 0.0, 200.0, 32.0),
                    opacity: 1.0,
                },
            ),
            (
                "a".to_string(),
                RowPosition {
                    rect: RowRect::new(0.0, 34.0, 200.0, 66.0),
                    opacity: 1.0,
                },
            ),
        ]
        .into_iter()
        .collect();
        AnimatedRowsCommit {
            previous_keys: vec!["a".into(), "b".into()],
            next_keys: vec!["b".into(), "a".into()],
            previous_reset_key: "x".into(),
            next_reset_key: "x".into(),
            previous_ready: true,
            next_ready: true,
            reduced_motion: false,
            animation_supported: true,
            list_rect: RowRect::new(0.0, 0.0, 200.0, 102.0),
            overlay_rect: RowRect::new(0.0, 0.0, 200.0, 102.0),
            window_width: 500.0,
            window_height: 500.0,
            previous_positions,
            next_positions,
        }
    }

    #[test]
    fn reorder_glides_both_rows_in_dom_order() {
        let commit = commit();
        let snapshot = snapshot_before_update(&commit, true).unwrap();
        let plan = animation_plan(&commit, &snapshot);
        assert_eq!(plan.len(), 2);
        assert!(
            matches!(&plan[0], RowAnimation::Move { key, dy, .. } if key == "b" && *dy == 34.0)
        );
        assert!(
            matches!(&plan[1], RowAnimation::Move { key, dy, .. } if key == "a" && *dy == -34.0)
        );
    }

    #[test]
    fn unarmed_or_content_only_commit_settles() {
        let commit = commit();
        assert!(snapshot_before_update(&commit, false).is_none());
        let mut same = commit.clone();
        same.next_keys = same.previous_keys.clone();
        assert!(snapshot_before_update(&same, true).is_none());
    }
}
