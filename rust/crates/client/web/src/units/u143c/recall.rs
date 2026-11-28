//! Platform-neutral window drag recollection state machine.
//!
//! Browser CSS needs a one-frame app-region pulse when a marked chrome row's box
//! moves. GPUI uses native window-control areas instead of DOM app-regions, so this
//! module owns only the exact measurement/grace/reconciliation rules; the windowing
//! adapter that observes row geometry and applies the native recollection hook lives
//! outside this unit.

use std::collections::HashMap;
use std::hash::Hash;

use super::regions::RegionRect;

/// Quiet frames a report tolerates before the loop stops again.
pub const GRACE_FRAMES: u8 = 2;

/// Motion event types that can start or finish movement of a marked row.
pub const MOTION_EVENTS: [&str; 4] = [
    "transitionstart",
    "transitionend",
    "animationstart",
    "animationend",
];

/// A row's viewport box this frame, preserving the source contract's measurement text.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RowBox {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl RowBox {
    pub fn rect(self, draggable: bool) -> RegionRect {
        RegionRect {
            x: self.x,
            y: self.y,
            width: self.width,
            height: self.height,
            draggable,
        }
    }

    /// Serialize exactly like `${x},${y},${width},${height}` for ordinary viewport values.
    pub fn measurement(self) -> String {
        format!(
            "{},{},{},{}",
            js_number(self.x),
            js_number(self.y),
            js_number(self.width),
            js_number(self.height)
        )
    }
}

fn js_number(value: f64) -> String {
    if value == 0. {
        return "0".to_owned();
    }
    if value.is_nan() {
        return "NaN".to_owned();
    }
    if value == f64::INFINITY {
        return "Infinity".to_owned();
    }
    if value == f64::NEG_INFINITY {
        return "-Infinity".to_owned();
    }
    let mut text = format!("{value}");
    if let Some((mantissa, exponent)) = text.split_once('e') {
        let exponent = exponent.strip_prefix('-').map_or_else(
            || format!("+{}", exponent.trim_start_matches('+')),
            |negative| format!("-{negative}"),
        );
        text = format!("{mantissa}e{exponent}");
    }
    text
}

/// The geometry measurement loop independent from a DOM or GPUI frame source.
///
/// `R` is the host's stable row identity. Each measurement input contains every
/// currently marked row in composition order and its serialized box for the frame.
#[derive(Clone, Debug)]
pub struct DragRecall<R> {
    geometry: HashMap<R, String>,
    grace: u8,
    recall_marked: bool,
    disposed: bool,
}

impl<R> Default for DragRecall<R> {
    fn default() -> Self {
        Self {
            geometry: HashMap::new(),
            grace: 0,
            recall_marked: false,
            disposed: false,
        }
    }
}

/// What one frame measurement decided.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RecallFrame {
    /// Whether any row appeared, disappeared, or changed its serialized box.
    pub moved: bool,
    /// Whether the recall mark is set after this frame.
    pub recall_marked: bool,
    /// Whether another frame must be measured.
    pub continue_watching: bool,
}

impl<R: Eq + Hash> DragRecall<R> {
    pub fn new() -> Self {
        Self::default()
    }

    /// Report that the surface may be moving, opening the grace window again.
    ///
    /// Returns whether a frame needs scheduling. A disposed watcher ignores reports.
    pub fn arm(&mut self) -> bool {
        if self.disposed {
            return false;
        }
        self.grace = GRACE_FRAMES;
        true
    }

    /// Measure every marked row once for the current frame.
    ///
    /// The recall mark is always cleared before geometry is read, matching the
    /// ordering constraint in the browser implementation. A moved frame sets it
    /// again and resets the grace count; an unchanged frame consumes one quiet
    /// grace frame until the surface settles.
    pub fn measure<I>(&mut self, rows: I) -> RecallFrame
    where
        I: IntoIterator<Item = (R, String)>,
    {
        self.recall_marked = false;
        if self.disposed {
            return RecallFrame {
                moved: false,
                recall_marked: false,
                continue_watching: false,
            };
        }
        let next: HashMap<_, _> = rows.into_iter().collect();
        let moved = next.len() != self.geometry.len()
            || next
                .iter()
                .any(|(row, measurement)| self.geometry.get(row) != Some(measurement));
        self.geometry = next;
        if moved {
            self.recall_marked = true;
            self.grace = 0;
            return RecallFrame {
                moved,
                recall_marked: true,
                continue_watching: true,
            };
        }
        if self.grace == 0 {
            return RecallFrame {
                moved,
                recall_marked: false,
                continue_watching: false,
            };
        }
        self.grace -= 1;
        RecallFrame {
            moved,
            recall_marked: false,
            continue_watching: true,
        }
    }

    /// Forget the rows that disappeared and return their stale watcher handles.
    pub fn reconcile_rows<D>(
        &mut self,
        rows: &[R],
        watchers: &mut HashMap<R, D>,
        install: impl FnMut(&R) -> D,
    ) where
        R: Clone,
    {
        reconcile_box_watchers(rows, watchers, install);
    }

    /// Stop the watcher, drop its measurement baseline, and clear the recall mark.
    pub fn dispose(&mut self) {
        self.disposed = true;
        self.geometry.clear();
        self.recall_marked = false;
        self.grace = 0;
    }

    pub fn recall_marked(&self) -> bool {
        self.recall_marked
    }

    pub fn measured_len(&self) -> usize {
        self.geometry.len()
    }

    pub fn grace(&self) -> u8 {
        self.grace
    }
}

/// Keep one box watcher per live row, disposing rows that left the surface.
///
/// The disposer is the handle type `D`'s `Drop` implementation in native adapters.
pub fn reconcile_box_watchers<R, D>(
    rows: &[R],
    watchers: &mut HashMap<R, D>,
    mut install: impl FnMut(&R) -> D,
) where
    R: Clone + Eq + Hash,
{
    let stale: Vec<_> = watchers
        .keys()
        .filter(|row| !rows.contains(row))
        .cloned()
        .collect();
    for row in stale {
        watchers.remove(&row);
    }
    for row in rows {
        if !watchers.contains_key(row) {
            let watcher = install(row);
            watchers.insert(row.clone(), watcher);
        }
    }
}

/// Scheduling decision returned by [`RecallLoop`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScheduleDecision {
    /// No frame is pending; the host must schedule one.
    Schedule,
    /// A frame is already pending and must not be duplicated.
    AlreadyPending,
    /// The watcher is disposed and must not schedule again.
    Disposed,
}

/// Result of running one scheduled frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RecallLoopFrame {
    pub measurement: RecallFrame,
    pub schedule_next: bool,
}

/// Complete frame-loop state machine behind `installWindowDragRecall`.
///
/// A host adapter supplies actual frame scheduling/cancellation, mutation and
/// motion observation, row enumeration, and box watching. This type owns the exact
/// at-most-one-pending-frame and uncancellable-frame-after-dispose rules.
#[derive(Clone, Debug)]
pub struct RecallLoop<R> {
    recall: DragRecall<R>,
    scheduled: bool,
    disposed: bool,
}

impl<R> Default for RecallLoop<R> {
    fn default() -> Self {
        Self {
            recall: DragRecall::default(),
            scheduled: false,
            disposed: false,
        }
    }
}

impl<R: Eq + Hash> RecallLoop<R> {
    /// Install the loop and request the first collection frame.
    pub fn install() -> (Self, ScheduleDecision) {
        let mut loop_state = Self::default();
        let decision = loop_state.arm();
        (loop_state, decision)
    }

    /// Report DOM mutation, box resize, or motion that can move rows.
    pub fn arm(&mut self) -> ScheduleDecision {
        if self.disposed || !self.recall.arm() {
            return ScheduleDecision::Disposed;
        }
        if self.scheduled {
            ScheduleDecision::AlreadyPending
        } else {
            self.scheduled = true;
            ScheduleDecision::Schedule
        }
    }

    /// Run one frame delivered by the host scheduler.
    ///
    /// When a host cancellation seam cannot really cancel, the frame can still run
    /// after disposal; in that case it measures nothing, marks nothing, and never
    /// schedules again, matching the source's explicit disposed guard.
    pub fn frame<I>(&mut self, rows: I) -> RecallLoopFrame
    where
        I: IntoIterator<Item = (R, String)>,
    {
        self.scheduled = false;
        if self.disposed {
            return RecallLoopFrame {
                measurement: RecallFrame {
                    moved: false,
                    recall_marked: false,
                    continue_watching: false,
                },
                schedule_next: false,
            };
        }
        let measurement = self.recall.measure(rows);
        let schedule_next = measurement.continue_watching && self.schedule();
        RecallLoopFrame {
            measurement,
            schedule_next,
        }
    }

    fn schedule(&mut self) -> bool {
        if self.scheduled || self.disposed {
            return false;
        }
        self.scheduled = true;
        true
    }

    /// Dispose the loop. Returns whether the host must cancel a pending frame.
    pub fn dispose(&mut self) -> bool {
        self.disposed = true;
        self.recall.dispose();
        let cancel_pending = self.scheduled;
        self.scheduled = false;
        cancel_pending
    }

    pub fn recall(&self) -> &DragRecall<R> {
        &self.recall
    }

    pub fn has_pending_frame(&self) -> bool {
        self.scheduled
    }

    pub fn is_disposed(&self) -> bool {
        self.disposed
    }
}

/// Host-derived facts needed to classify one DOM-like mutation without exposing
/// browser types to the platform-neutral core.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MutationContact {
    /// The mutation wrote the recall mark itself.
    pub recall_attribute: bool,
    /// An added or removed node is a marked row or contains one.
    pub added_or_removed_contains_row: bool,
    /// Whether the mutation is a child-list mutation.
    pub child_list: bool,
    /// For a child-list mutation, whether its target contains a previously measured row.
    pub target_contains_measured_row: bool,
    /// For attribute/text mutations, whether the target is inside, is, or contains a marked row.
    pub target_touches_row: bool,
}

/// Whether one DOM-like change can have moved the drag surface.
pub fn touches_rows(contact: MutationContact) -> bool {
    if contact.recall_attribute {
        return false;
    }
    if contact.added_or_removed_contains_row {
        return true;
    }
    if contact.child_list {
        return contact.target_contains_measured_row;
    }
    contact.target_touches_row
}

/// Whether a motion event target is a marked row, holds one, or lives inside one.
pub fn moves_rows(target_touches_row: bool) -> bool {
    target_touches_row
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(rows: &[(u32, (f64, f64, f64, f64))]) -> Vec<(u32, String)> {
        rows.iter()
            .map(|(row, (x, y, width, height))| {
                (
                    *row,
                    RowBox {
                        x: *x,
                        y: *y,
                        width: *width,
                        height: *height,
                    }
                    .measurement(),
                )
            })
            .collect()
    }

    #[test]
    fn measurement_text_uses_javascript_style_numbers() {
        assert_eq!(
            RowBox {
                x: 0.,
                y: 20.,
                width: 100.5,
                height: 52.,
            }
            .measurement(),
            "0,20,100.5,52"
        );
    }

    #[test]
    fn movement_pulses_until_geometry_settles() {
        let mut recall = DragRecall::new();
        assert!(recall.arm());
        let rows = frame(&[(1, (0., 0., 100., 52.))]);
        let first = recall.measure(rows.clone());
        assert_eq!(
            first,
            RecallFrame {
                moved: true,
                recall_marked: true,
                continue_watching: true,
            }
        );
        let moved_box = frame(&[(1, (0., 20., 100., 52.))]);
        let moved = recall.measure(moved_box.clone());
        assert!(moved.moved);
        assert!(moved.recall_marked);
        let final_frame = recall.measure(moved_box);
        assert!(!final_frame.moved);
        assert!(!final_frame.recall_marked);
        assert!(!final_frame.continue_watching);
    }

    #[test]
    fn unchanged_reports_consume_the_grace_window_before_stopping() {
        let mut recall: DragRecall<u32> = DragRecall::new();
        assert!(recall.arm());
        for expected in [true, true] {
            assert!(
                recall
                    .measure(std::iter::empty::<(u32, String)>())
                    .continue_watching
                    == expected
            );
        }
        assert!(
            !recall
                .measure(std::iter::empty::<(u32, String)>())
                .continue_watching
        );
    }

    #[test]
    fn watcher_reconciliation_drops_removed_rows_and_keeps_stable_rows() {
        let mut watchers = HashMap::new();
        let mut installed = Vec::new();
        reconcile_box_watchers(&[1, 2], &mut watchers, |row| {
            installed.push(*row);
            format!("watcher-{row}")
        });
        reconcile_box_watchers(&[2], &mut watchers, |row| {
            installed.push(*row);
            format!("watcher-{row}")
        });
        assert_eq!(installed, [1, 2]);
        assert_eq!(watchers.keys().copied().collect::<Vec<_>>(), [2]);
    }

    #[test]
    fn mutation_classification_matches_the_browser_decision_tree() {
        assert!(!touches_rows(MutationContact {
            recall_attribute: true,
            added_or_removed_contains_row: true,
            ..MutationContact::default()
        }));
        assert!(touches_rows(MutationContact {
            added_or_removed_contains_row: true,
            ..MutationContact::default()
        }));
        assert!(touches_rows(MutationContact {
            child_list: true,
            target_contains_measured_row: true,
            ..MutationContact::default()
        }));
        assert!(!touches_rows(MutationContact {
            child_list: true,
            target_touches_row: true,
            ..MutationContact::default()
        }));
        assert!(touches_rows(MutationContact {
            target_touches_row: true,
            ..MutationContact::default()
        }));
        assert!(moves_rows(true));
        assert!(!moves_rows(false));
    }

    #[test]
    fn disposal_clears_geometry_and_ignores_reports() {
        let mut recall = DragRecall::new();
        recall.measure(frame(&[(1, (0., 0., 100., 52.))]));
        assert!(recall.recall_marked());
        recall.dispose();
        assert!(!recall.recall_marked());
        assert_eq!(recall.measured_len(), 0);
        assert!(!recall.arm());
        assert!(
            !recall
                .measure(frame(&[(1, (0., 0., 100., 52.))]))
                .continue_watching
        );
    }

    #[test]
    fn the_frame_loop_keeps_at_most_one_pending_frame() {
        let (mut recall, decision) = RecallLoop::<u32>::install();
        assert_eq!(decision, ScheduleDecision::Schedule);
        assert!(recall.has_pending_frame());
        assert_eq!(recall.arm(), ScheduleDecision::AlreadyPending);
        let first_frame = recall.frame(frame(&[(1, (0., 0., 100., 52.))]));
        assert!(first_frame.measurement.recall_marked);
        assert!(first_frame.schedule_next);
        assert!(recall.has_pending_frame());
        let settled = recall.frame(frame(&[(1, (0., 0., 100., 52.))]));
        assert!(!settled.measurement.recall_marked);
        assert!(!settled.schedule_next);
        assert!(!recall.has_pending_frame());
    }

    #[test]
    fn an_uncancellable_frame_after_dispose_never_measures_or_rearms() {
        let (mut recall, _) = RecallLoop::<u32>::install();
        assert!(recall.dispose());
        assert_eq!(recall.arm(), ScheduleDecision::Disposed);
        let frame = recall.frame(frame(&[(1, (0., 0., 100., 52.))]));
        assert!(!frame.measurement.moved);
        assert!(!frame.measurement.recall_marked);
        assert!(!frame.schedule_next);
        assert!(!recall.has_pending_frame());
    }
}
