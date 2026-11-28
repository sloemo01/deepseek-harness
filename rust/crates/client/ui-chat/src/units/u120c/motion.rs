//! Viewport-owned fold motion coordination.
//!
//! The TypeScript implementation coordinates DOM CSS transitions, `requestAnimationFrame`,
//! and browser microtasks. GPUI owns layout and paint rather than DOM boxes, so the same
//! externally visible state machine is implemented against [`MotionSurface`]: a native
//! adapter supplies measurement, containment/order, hidden state, reduced-motion policy,
//! and applies the interpolated box style. Time is explicit (`advance_time`) and the
//! adapter calls `flush_batches` after a commit, which is the native equivalent of the
//! source's post-commit microtask. No cross-viewport broadcast exists; every instance owns
//! its rows, driver, clock, and idle listeners.

use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::{Rc, Weak};

pub const FADE_OUT_MS: f64 = 70.0;
pub const CLOSE_DELAY_MS: f64 = 50.0;
pub const CLOSE_MS: f64 = 110.0;
pub const SETTLE_SLACK_MS: f64 = 80.0;
pub const MOTION_SCOPE_ATTR: &str = "data-chat-motion";
pub const MOTION_COLLAPSE: &str = "collapse";
pub const MOTION_REVEAL: &str = "reveal";

/// Native row identity. The adapter commonly uses a stable node key hash or entity id.
pub type MotionElement = u64;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MotionMeasurement {
    pub height: f64,
    pub margin_top: f64,
}

/// Interpolated visual geometry for one owned row. `None` leaves the property at its
/// layout-controlled value; `clear_motion` restores every property and removes the marker.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MotionStyle {
    pub height: Option<f64>,
    pub margin_top: Option<f64>,
    pub opacity: Option<f64>,
    pub overflow_hidden: bool,
    pub translate_y: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MotionKind {
    Collapse,
    Reveal,
}

/// Platform geometry/style surface consumed by the deterministic coordinator.
///
/// Implementations must preserve DOM semantics in the four tree queries: ancestor queries
/// start at the row's parent, document order is visual tree order, and `in_motion_scope`
/// answers whether any ancestor or the row itself carries the Chat motion scope marker.
pub trait MotionSurface {
    fn measure(&mut self, element: MotionElement) -> MotionMeasurement;
    fn apply_motion(&mut self, element: MotionElement, kind: MotionKind, style: MotionStyle);
    fn clear_motion(&mut self, element: MotionElement);
    fn motion_kind(&self, element: MotionElement) -> Option<MotionKind>;
    fn is_hidden(&self, element: MotionElement) -> bool;
    fn set_hidden(&mut self, element: MotionElement, hidden: bool, searchable: bool);
    fn inside_hidden_ancestor(&self, element: MotionElement) -> bool;
    fn inside_closing_ancestor(&self, element: MotionElement) -> bool;
    fn in_motion_scope(&self, element: MotionElement) -> bool;
    fn contains(&self, ancestor: MotionElement, descendant: MotionElement) -> bool;
    fn document_order(&self, left: MotionElement, right: MotionElement) -> Ordering;
    fn reduced_motion(&self) -> bool;
}

/// Geometry captured before one fold batch changes its boxes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InputFoldBox {
    pub element: MotionElement,
    pub height: f64,
    pub margin_top: f64,
    pub closing: bool,
}

pub type TravelSet = Rc<RefCell<HashSet<MotionElement>>>;

/// The viewport moves on the same progress that changes folded boxes.
pub trait InputFoldDriver {
    /// Capture geometry and choose the landing before the frame clock changes boxes.
    /// The returned set is shared intentionally: a driver may add travelling rows while
    /// the batch runs, exactly as newer tail requests do in the browser implementation.
    fn begin(&mut self, boxes: &[InputFoldBox]) -> TravelSet;
    fn prepare(&mut self, progress: f64, cancelled: bool);
    /// Return actual scroll-top displacement since batch start.
    fn frame(&mut self, progress: f64, cancelled: bool) -> f64;
    fn finish(&mut self, cancelled: bool);
}

/// Row-local operations exposed to integration adapters. `NativeFlowMotion` implements
/// the same operations as methods; this object interface exists so a shell can wrap its
/// surface/clock ownership in `Rc<RefCell<_>>` and hand rows the browser-shaped API.
pub trait FlowMotionRows {
    fn collapse(&self, element: MotionElement, done: Box<dyn FnOnce()>);
    fn reveal(&self, element: MotionElement);
    fn cancel_motion(&self, element: MotionElement);
    fn hide_now(&self, element: MotionElement, commit: Box<dyn FnOnce()>);
}

struct IndependentTransition {
    start_ms: f64,
}

struct OwnedBox {
    element: MotionElement,
    generation: u64,
    height: f64,
    margin_top: f64,
    from_height: f64,
    from_margin_top: f64,
    closing: bool,
    held: bool,
    done: Option<Box<dyn FnOnce()>>,
    transition: Option<IndependentTransition>,
}

struct BatchState {
    driver: Box<dyn InputFoldDriver>,
    /// Every box owned when the batch started, with its generation. Rows inserted while
    /// it runs are held outside this list and must survive settlement for the next flush.
    owned: Vec<(MotionElement, u64)>,
    members: Vec<MotionElement>,
    travelling: TravelSet,
    settled_travel: HashSet<MotionElement>,
    started_ms: Option<f64>,
    cancelled: bool,
}

type IdleListenerMap = Rc<RefCell<BTreeMap<u64, Box<dyn FnOnce()>>>>;

/// Animation lifetime and fold coordination for one viewport.
pub struct NativeFlowMotion {
    now_ms: f64,
    running: HashMap<MotionElement, u64>,
    next_generation: u64,
    folding: usize,
    idle_listeners: IdleListenerMap,
    next_idle_id: u64,
    batch_scheduled: bool,
    boxes: HashMap<MotionElement, OwnedBox>,
    insertion_order: Vec<MotionElement>,
    batch: Option<BatchState>,
    clear_epoch: u64,
    settling: bool,
    anchoring_disabled: bool,
    driver_factory: Box<dyn FnMut() -> Option<Box<dyn InputFoldDriver>>>,
    folding_changed: Box<dyn FnMut(bool)>,
    before_instant_hide: Option<Box<dyn FnMut(MotionElement)>>,
}

impl std::fmt::Debug for NativeFlowMotion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NativeFlowMotion")
            .field("now_ms", &self.now_ms)
            .field("folding", &self.folding)
            .field("batch_scheduled", &self.batch_scheduled)
            .field("boxes", &self.boxes.len())
            .field("batch", &self.batch.is_some())
            .field("settling", &self.settling)
            .finish_non_exhaustive()
    }
}

impl NativeFlowMotion {
    /// Create animation coordination for one viewport. The driver factory is consulted
    /// only when a flush contains a closing row; `folding_changed` disables/restores the
    /// viewport's native scroll anchoring around the outermost fold interval.
    pub fn new(
        driver_factory: impl FnMut() -> Option<Box<dyn InputFoldDriver>> + 'static,
        folding_changed: impl FnMut(bool) + 'static,
        before_instant_hide: Option<impl FnMut(MotionElement) + 'static>,
    ) -> Self {
        Self {
            now_ms: 0.0,
            running: HashMap::new(),
            next_generation: 1,
            folding: 0,
            idle_listeners: Rc::new(RefCell::new(BTreeMap::new())),
            next_idle_id: 1,
            batch_scheduled: false,
            boxes: HashMap::new(),
            insertion_order: Vec::new(),
            batch: None,
            clear_epoch: 0,
            settling: false,
            anchoring_disabled: false,
            driver_factory: Box::new(driver_factory),
            folding_changed: Box::new(folding_changed),
            before_instant_hide: before_instant_hide
                .map(|f| Box::new(f) as Box<dyn FnMut(MotionElement)>),
        }
    }

    pub fn now_ms(&self) -> f64 {
        self.now_ms
    }

    /// Set the adapter clock without advancing interpolation. Useful before the first commit.
    pub fn set_now(&mut self, now_ms: f64) {
        self.now_ms = now_ms;
    }

    /// Whether owned transitions or a scheduled/running/settling batch remain active.
    pub fn active(&self) -> bool {
        !self.running.is_empty() || self.batch_scheduled || self.batch.is_some() || self.settling
    }

    /// Whether a row owned by this viewport is closing.
    pub fn fold_active(&self) -> bool {
        self.folding > 0
    }

    /// Whether a fold batch runs or one is scheduled for this commit's closing rows.
    pub fn input_active<S: MotionSurface + ?Sized>(&self, surface: &S) -> bool {
        self.batch.is_some()
            || (self.batch_scheduled
                && self.insertion_order.iter().any(|id| {
                    self.boxes.get(id).is_some_and(|b| b.closing)
                        && self.batch_member_with(surface, *id)
                }))
    }

    /// Stop the running batch's automatic target while letting its boxes finish.
    pub fn cancel_input(&mut self) {
        if let Some(batch) = &mut self.batch {
            batch.cancelled = true;
        }
    }

    /// Restore the running batch's automatic target after a newer request takes it over.
    pub fn resume_input(&mut self) {
        if let Some(batch) = &mut self.batch {
            batch.cancelled = false;
        }
    }

    /// Register a callback after the last fold. The cancellation closure is idempotent;
    /// when no fold is active the listener runs immediately and is not retained.
    pub fn on_fold_idle(&mut self, listener: impl FnOnce() + 'static) -> Box<dyn Fn()> {
        if self.folding == 0 {
            listener();
            return Box::new(|| {});
        }
        let id = self.next_idle_id;
        self.next_idle_id += 1;
        self.idle_listeners
            .borrow_mut()
            .insert(id, Box::new(listener));
        let listeners = Rc::downgrade(&self.idle_listeners);
        Box::new(move || {
            if let Some(listeners) = Weak::upgrade(&listeners) {
                listeners.borrow_mut().remove(&id);
            }
        })
    }

    /// Rows inside a closing ancestor change with it and never join a batch on their own.
    fn batch_member_with<S: MotionSurface + ?Sized>(
        &self,
        surface: &S,
        element: MotionElement,
    ) -> bool {
        !surface.inside_closing_ancestor(element)
    }

    fn next_generation(&mut self) -> u64 {
        let generation = self.next_generation;
        self.next_generation += 1;
        generation
    }

    fn insert_box(&mut self, owned: OwnedBox) {
        let element = owned.element;
        if !self.boxes.contains_key(&element) {
            self.insertion_order.push(element);
        }
        self.boxes.insert(element, owned);
    }

    fn remove_order(&mut self, element: MotionElement) {
        self.insertion_order
            .retain(|candidate| *candidate != element);
    }

    fn fold_started(&mut self) {
        self.folding += 1;
        if self.folding == 1 && !self.anchoring_disabled {
            self.anchoring_disabled = true;
            (self.folding_changed)(true);
        }
    }

    fn fold_ended(&mut self) {
        self.folding = self.folding.saturating_sub(1);
        if self.folding == 0 && !self.settling {
            self.notify_idle();
        }
    }

    fn notify_idle(&mut self) {
        if self.anchoring_disabled {
            self.anchoring_disabled = false;
            (self.folding_changed)(false);
        }
        let listeners = std::mem::take(&mut *self.idle_listeners.borrow_mut());
        for (_, listener) in listeners {
            listener();
        }
    }

    fn schedule_batch(&mut self) {
        // The adapter flushes after the whole commit. The boolean is still authoritative
        // for `active`/`input_active` and clear-epoch semantics.
        self.batch_scheduled = true;
    }

    /// Post-commit flush; native adapters invoke this from their commit completion hook.
    pub fn flush_batches<S: MotionSurface + ?Sized>(&mut self, surface: &mut S) {
        self.batch_scheduled = false;
        if self.batch.is_some() {
            return;
        }
        let has_closing = self
            .insertion_order
            .iter()
            .any(|id| self.boxes.get(id).is_some_and(|b| b.closing));
        let driver = if has_closing {
            (self.driver_factory)()
        } else {
            None
        };
        if let Some(driver) = driver
            && self.run_batch(surface, driver)
        {
            return;
        }
        let reduced = surface.reduced_motion();
        let ids = self.insertion_order.clone();
        for id in ids {
            let Some(owned) = self.boxes.get(&id) else {
                continue;
            };
            if reduced || (owned.held && owned.closing) {
                self.finish_box(surface, id);
            } else if owned.held {
                self.release_box(surface, id);
            }
        }
    }

    fn release_box<S: MotionSurface + ?Sized>(&mut self, surface: &mut S, element: MotionElement) {
        let Some(owned) = self.boxes.get_mut(&element) else {
            return;
        };
        owned.held = false;
        owned.transition = Some(IndependentTransition {
            start_ms: self.now_ms,
        });
        apply_independent_style(surface, owned, self.now_ms);
    }

    fn finish_box<S: MotionSurface + ?Sized>(&mut self, surface: &mut S, element: MotionElement) {
        let Some(mut owned) = self.boxes.remove(&element) else {
            return;
        };
        self.remove_order(element);
        self.running.remove(&element);
        surface.clear_motion(element);
        if owned.closing {
            if let Some(done) = owned.done.take() {
                done();
            }
            self.fold_ended();
        }
    }

    fn cancel_box<S: MotionSurface + ?Sized>(&mut self, surface: &mut S, element: MotionElement) {
        let Some(owned) = self.boxes.remove(&element) else {
            return;
        };
        self.remove_order(element);
        self.running.remove(&element);
        surface.clear_motion(element);
        if owned.closing {
            self.fold_ended();
        }
    }

    /// Start fading and closing one visible row. `done` commits hidden state before idle
    /// listeners measure the flow. A zero-size row finishes synchronously without motion.
    pub fn collapse<S: MotionSurface + ?Sized>(
        &mut self,
        surface: &mut S,
        element: MotionElement,
        done: Box<dyn FnOnce()>,
    ) {
        self.cancel_motion(surface, element);
        let measurement = surface.measure(element);
        if measurement.height == 0.0 && measurement.margin_top == 0.0 {
            done();
            return;
        }
        let held = self.batch.is_some();
        let generation = self.next_generation();
        self.running.insert(element, generation);
        self.fold_started();
        self.schedule_batch();
        let style = MotionStyle {
            height: Some(measurement.height),
            margin_top: Some(measurement.margin_top),
            opacity: if held { None } else { Some(1.0) },
            overflow_hidden: true,
            translate_y: None,
        };
        surface.apply_motion(element, MotionKind::Collapse, style);
        self.insert_box(OwnedBox {
            element,
            generation,
            height: measurement.height,
            margin_top: measurement.margin_top,
            from_height: measurement.height,
            from_margin_top: measurement.margin_top,
            closing: true,
            held,
            done: Some(done),
            transition: (!held).then_some(IndependentTransition {
                start_ms: self.now_ms,
            }),
        });
    }

    /// Grow one newly visible row to its natural measured size.
    pub fn reveal<S: MotionSurface + ?Sized>(&mut self, surface: &mut S, element: MotionElement) {
        self.cancel_motion(surface, element);
        let measurement = surface.measure(element);
        if measurement.height == 0.0 {
            return;
        }
        self.schedule_batch();
        let held = self.batch.is_some();
        let generation = self.next_generation();
        self.running.insert(element, generation);
        surface.apply_motion(
            element,
            MotionKind::Reveal,
            MotionStyle {
                height: Some(0.0),
                margin_top: Some(0.0),
                opacity: Some(0.0),
                overflow_hidden: true,
                translate_y: None,
            },
        );
        self.insert_box(OwnedBox {
            element,
            generation,
            height: measurement.height,
            margin_top: measurement.margin_top,
            from_height: 0.0,
            from_margin_top: 0.0,
            closing: false,
            held,
            done: None,
            transition: (!held).then_some(IndependentTransition {
                start_ms: self.now_ms,
            }),
        });
    }

    fn batch_box_matches(&self, batch: &BatchState, element: MotionElement) -> bool {
        let Some((_, generation)) = batch
            .owned
            .iter()
            .find(|(candidate, _)| *candidate == element)
        else {
            return false;
        };
        self.boxes
            .get(&element)
            .is_some_and(|owned| owned.generation == *generation)
    }

    /// Cancel one row's active transition without hiding it. If this reopening removed the
    /// last closing member, the empty batch is cancelled before it can rewrite the row.
    pub fn cancel_motion<S: MotionSurface + ?Sized>(
        &mut self,
        surface: &mut S,
        element: MotionElement,
    ) {
        if !self.running.contains_key(&element) {
            return;
        }
        self.cancel_box(surface, element);
        let Some(batch) = &self.batch else {
            return;
        };
        let empty = batch.members.iter().all(|member| {
            !(self.batch_box_matches(batch, *member)
                && self.boxes.get(member).is_some_and(|owned| owned.closing))
        });
        if empty && let Some(batch) = self.batch.take() {
            self.settle_batch(surface, batch, true);
        }
    }

    /// Restore or remove all temporary work when the viewport detaches.
    pub fn clear<S: MotionSurface + ?Sized>(&mut self, surface: &mut S) {
        self.clear_epoch += 1;
        self.batch_scheduled = false;
        if let Some(mut batch) = self.batch.take() {
            batch.driver.finish(true);
        }
        self.idle_listeners.borrow_mut().clear();
        let ids = self.insertion_order.clone();
        for id in ids {
            self.cancel_box(surface, id);
        }
        self.running.clear();
        self.boxes.clear();
        self.insertion_order.clear();
    }

    /// Hide at once outside a motion scope; the owning viewport measures layout first.
    pub fn hide_now(&mut self, element: MotionElement, commit: impl FnOnce()) {
        if let Some(before) = &mut self.before_instant_hide {
            before(element);
        }
        commit();
    }

    /// Advance the explicit native frame clock and apply all due interpolation.
    pub fn advance_time<S: MotionSurface + ?Sized>(&mut self, surface: &mut S, now_ms: f64) {
        self.now_ms = now_ms;
        let ids = self.insertion_order.clone();
        for id in ids {
            let Some(owned) = self.boxes.get(&id) else {
                continue;
            };
            if owned.transition.is_none() || self.batch.is_some() {
                continue;
            }
            let finished = independent_finished(owned, now_ms);
            if finished {
                self.finish_box(surface, id);
            } else if let Some(owned) = self.boxes.get(&id) {
                apply_independent_style(surface, owned, now_ms);
            }
        }
        if self.batch.is_some() {
            self.batch_tick(surface, now_ms, surface.reduced_motion());
        }
    }

    fn run_batch<S: MotionSurface + ?Sized>(
        &mut self,
        surface: &mut S,
        mut driver: Box<dyn InputFoldDriver>,
    ) -> bool {
        // Re-measure members so the driver and box writes describe the same current geometry.
        for id in self.insertion_order.clone() {
            if !self.batch_member_with(surface, id) {
                continue;
            }
            if surface.inside_hidden_ancestor(id) {
                self.finish_box(surface, id);
                continue;
            }
            let measurement = surface.measure(id);
            let Some(owned) = self.boxes.get_mut(&id) else {
                continue;
            };
            if !owned.closing {
                owned.from_height = measurement.height.min(owned.height);
                owned.from_margin_top = measurement.margin_top.min(owned.margin_top);
                continue;
            }
            owned.height = measurement.height;
            owned.margin_top = measurement.margin_top;
            if measurement.height == 0.0 && measurement.margin_top == 0.0 {
                self.finish_box(surface, id);
            }
        }

        let mut members = self
            .insertion_order
            .iter()
            .copied()
            .filter(|id| self.boxes.contains_key(id) && self.batch_member_with(surface, *id))
            .collect::<Vec<_>>();
        members.sort_by(|left, right| surface.document_order(*left, *right));
        if !members
            .iter()
            .any(|id| self.boxes.get(id).is_some_and(|owned| owned.closing))
        {
            return false;
        }

        let input_boxes = members
            .iter()
            .map(|id| {
                let owned = &self.boxes[id];
                if owned.closing {
                    InputFoldBox {
                        element: owned.element,
                        height: owned.height,
                        margin_top: owned.margin_top,
                        closing: true,
                    }
                } else {
                    InputFoldBox {
                        element: owned.element,
                        height: owned.height - owned.from_height,
                        margin_top: owned.margin_top - owned.from_margin_top,
                        closing: false,
                    }
                }
            })
            .collect::<Vec<_>>();
        let travelling = driver.begin(&input_boxes);
        for owned in self.boxes.values_mut() {
            owned.transition = None;
        }
        for id in &members {
            if let Some(owned) = self.boxes.get(id) {
                let style = if owned.closing {
                    MotionStyle {
                        height: Some(owned.height),
                        margin_top: Some(owned.margin_top),
                        opacity: Some(1.0),
                        overflow_hidden: true,
                        translate_y: None,
                    }
                } else {
                    MotionStyle {
                        height: Some(owned.from_height),
                        margin_top: Some(owned.from_margin_top),
                        opacity: Some(revealed_share(owned.into(), 0.0)),
                        overflow_hidden: true,
                        translate_y: None,
                    }
                };
                surface.apply_motion(
                    *id,
                    if owned.closing {
                        MotionKind::Collapse
                    } else {
                        MotionKind::Reveal
                    },
                    style,
                );
            }
        }
        let owned = self
            .insertion_order
            .iter()
            .copied()
            .filter_map(|id| self.boxes.get(&id).map(|owned| (id, owned.generation)))
            .collect::<Vec<_>>();
        let batch = BatchState {
            driver,
            owned,
            members,
            travelling,
            settled_travel: HashSet::new(),
            started_ms: None,
            cancelled: false,
        };
        self.batch = Some(batch);
        self.freeze_travelling(surface);
        if surface.reduced_motion() {
            self.batch_tick(surface, self.now_ms, true);
        }
        true
    }

    fn freeze_travelling<S: MotionSurface + ?Sized>(&mut self, surface: &mut S) {
        let Some(batch) = &mut self.batch else {
            return;
        };
        let travelling = batch
            .travelling
            .borrow()
            .iter()
            .copied()
            .collect::<Vec<_>>();
        for element in travelling {
            if batch.settled_travel.contains(&element) {
                continue;
            }
            batch.settled_travel.insert(element);
            let member_set = batch.members.iter().copied().collect::<HashSet<_>>();
            for id in self.insertion_order.clone() {
                if member_set.contains(&id) || !surface.contains(element, id) {
                    continue;
                }
                if let Some(owned) = self.boxes.get(&id) {
                    surface.apply_motion(
                        id,
                        if owned.closing {
                            MotionKind::Collapse
                        } else {
                            MotionKind::Reveal
                        },
                        MotionStyle {
                            height: Some(owned.height),
                            margin_top: Some(owned.margin_top),
                            opacity: Some(1.0),
                            overflow_hidden: true,
                            translate_y: None,
                        },
                    );
                }
            }
        }
    }

    fn batch_tick<S: MotionSurface + ?Sized>(
        &mut self,
        surface: &mut S,
        now_ms: f64,
        reduced: bool,
    ) {
        let Some(mut batch) = self.batch.take() else {
            return;
        };
        let started = batch.started_ms.unwrap_or(now_ms);
        batch.started_ms = Some(started);
        let elapsed = if reduced {
            CLOSE_DELAY_MS + CLOSE_MS
        } else {
            (now_ms - started).max(0.0)
        };
        let linear = ((elapsed - CLOSE_DELAY_MS) / CLOSE_MS).clamp(0.0, 1.0);
        let progress = linear * linear * (3.0 - 2.0 * linear);
        batch.driver.prepare(progress, batch.cancelled);
        self.batch = Some(batch);
        self.freeze_travelling(surface);
        let Some(mut batch) = self.batch.take() else {
            return;
        };
        for id in &batch.members {
            if !self.batch_box_matches(&batch, *id) {
                continue;
            }
            let Some(owned) = self.boxes.get(id) else {
                continue;
            };
            let travelling = batch.travelling.borrow().contains(id);
            let style = if owned.closing {
                MotionStyle {
                    height: Some(owned.height * (1.0 - progress)),
                    margin_top: Some(owned.margin_top * (1.0 - progress)),
                    opacity: Some(if travelling {
                        1.0
                    } else {
                        (1.0 - elapsed / FADE_OUT_MS).max(0.0)
                    }),
                    overflow_hidden: true,
                    translate_y: None,
                }
            } else {
                MotionStyle {
                    height: Some(owned.from_height + (owned.height - owned.from_height) * progress),
                    margin_top: Some(
                        owned.from_margin_top
                            + (owned.margin_top - owned.from_margin_top) * progress,
                    ),
                    opacity: Some(revealed_share(owned.into(), progress)),
                    overflow_hidden: true,
                    translate_y: None,
                }
            };
            surface.apply_motion(
                *id,
                if owned.closing {
                    MotionKind::Collapse
                } else {
                    MotionKind::Reveal
                },
                style,
            );
        }
        let displacement = batch.driver.frame(progress, batch.cancelled);
        let mut removed_before = 0.0;
        for id in &batch.members {
            if !self.batch_box_matches(&batch, *id) {
                continue;
            }
            let Some(owned) = self.boxes.get(id) else {
                continue;
            };
            if owned.closing {
                if !batch.travelling.borrow().contains(id) {
                    if let Some(mut_style) = surface_style_update(
                        owned,
                        progress,
                        (1.0 - elapsed / FADE_OUT_MS).max(0.0),
                    ) {
                        surface.apply_motion(
                            *id,
                            MotionKind::Collapse,
                            MotionStyle {
                                translate_y: Some(displacement + removed_before),
                                ..mut_style
                            },
                        );
                    }
                }
                removed_before += (owned.height + owned.margin_top) * progress;
            } else {
                removed_before -= (owned.height - owned.from_height + owned.margin_top
                    - owned.from_margin_top)
                    * progress;
            }
        }
        if linear < 1.0 {
            self.batch = Some(batch);
        } else {
            let cancelled = batch.cancelled;
            self.settle_batch(surface, batch, cancelled);
        }
    }

    fn settle_batch<S: MotionSurface + ?Sized>(
        &mut self,
        surface: &mut S,
        mut batch: BatchState,
        cancelled: bool,
    ) {
        self.settling = true;
        let owned = batch.owned.clone();
        for (id, generation) in owned {
            if self
                .boxes
                .get(&id)
                .is_some_and(|owned| owned.generation == generation)
            {
                self.finish_box(surface, id);
            }
        }
        batch.driver.finish(cancelled);
        self.settling = false;
        if self.folding == 0 {
            self.notify_idle();
        }
        if self
            .insertion_order
            .iter()
            .any(|id| self.boxes.get(id).is_some_and(|owned| owned.held))
        {
            self.flush_batches(surface);
        }
    }
}

fn surface_style_update(owned: &OwnedBox, progress: f64, opacity: f64) -> Option<MotionStyle> {
    (owned.closing).then_some(MotionStyle {
        height: Some(owned.height * (1.0 - progress)),
        margin_top: Some(owned.margin_top * (1.0 - progress)),
        opacity: Some(opacity),
        overflow_hidden: true,
        translate_y: None,
    })
}

/// Adapter-facing hidden-state decision exactly matching `useFlowTransition`.
pub struct FlowTransition {
    current: Option<MotionElement>,
}

impl Default for FlowTransition {
    fn default() -> Self {
        Self::new()
    }
}

impl FlowTransition {
    pub const fn new() -> Self {
        Self { current: None }
    }

    /// Forget the element without hiding it; call when the row unmounts.
    pub fn unmount<S: MotionSurface + ?Sized>(
        &mut self,
        motion: &mut NativeFlowMotion,
        surface: &mut S,
    ) {
        if let Some(element) = self.current.take() {
            motion.cancel_motion(surface, element);
        }
    }

    /// Apply one desired visibility transition. `commit` performs the actual hidden-state
    /// mutation; `grow` controls whether a newly revealed row grows on the fold clock.
    pub fn apply<S: MotionSurface + ?Sized>(
        &mut self,
        motion: &mut NativeFlowMotion,
        surface: &mut S,
        element: MotionElement,
        hidden: bool,
        grow: bool,
        commit: impl FnOnce() + 'static,
    ) {
        let mounted = self.current == Some(element);
        let animate = mounted && motion_enabled(surface, element);
        self.current = Some(element);
        if hidden {
            if hidden_or_collapsing(surface, element) {
                return;
            }
            if mounted && surface.in_motion_scope(element) {
                motion.collapse(surface, element, Box::new(commit));
            } else if mounted {
                motion.hide_now(element, commit);
            } else {
                commit();
            }
            return;
        }
        motion.cancel_motion(surface, element);
        let was_hidden = surface.is_hidden(element);
        commit();
        if was_hidden && animate && grow {
            motion.reveal(surface, element);
        }
    }
}

/// Hidden attribute arm selected by the caller: searchable `until-found` or plain hidden.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HiddenMode {
    Plain,
    Searchable,
}

/// Commit helper used by native adapters for both hook equivalents.
pub fn commit_hidden<S: MotionSurface + ?Sized>(
    surface: &mut S,
    element: MotionElement,
    hidden: bool,
    mode: HiddenMode,
) {
    surface.set_hidden(element, hidden, mode == HiddenMode::Searchable);
}

/// Decide whether a row may animate: inside a live scope and not under reduced motion.
pub fn motion_enabled<S: MotionSurface + ?Sized>(surface: &S, element: MotionElement) -> bool {
    surface.in_motion_scope(element) && !surface.reduced_motion()
}

/// Whether a row is already hidden or on its way there.
pub fn hidden_or_collapsing<S: MotionSurface + ?Sized>(
    surface: &S,
    element: MotionElement,
) -> bool {
    surface.is_hidden(element) || surface.motion_kind(element) == Some(MotionKind::Collapse)
}

/// Opacity of a revealing box at batch progress, continuing from the share its own
/// transition reached.
pub fn revealed_share(box_state: RevealShareBox, progress: f64) -> f64 {
    let start = if box_state.height == 0.0 {
        0.0
    } else {
        box_state.from_height / box_state.height
    };
    start + (1.0 - start) * progress
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RevealShareBox {
    pub height: f64,
    pub from_height: f64,
}

impl From<&OwnedBox> for RevealShareBox {
    fn from(value: &OwnedBox) -> Self {
        Self {
            height: value.height,
            from_height: value.from_height,
        }
    }
}

fn independent_finished(owned: &OwnedBox, now_ms: f64) -> bool {
    owned
        .transition
        .as_ref()
        .is_some_and(|transition| now_ms - transition.start_ms >= CLOSE_DELAY_MS + CLOSE_MS)
}

fn apply_independent_style<S: MotionSurface + ?Sized>(
    surface: &mut S,
    owned: &OwnedBox,
    now_ms: f64,
) {
    let Some(transition) = &owned.transition else {
        return;
    };
    let elapsed = (now_ms - transition.start_ms).max(0.0);
    let close_linear = ((elapsed - CLOSE_DELAY_MS) / CLOSE_MS).clamp(0.0, 1.0);
    let close_progress = cubic_bezier_ease(close_linear, 0.4, 0.0, 0.2, 1.0);
    let fade_linear = (elapsed / FADE_OUT_MS).clamp(0.0, 1.0);
    let fade_progress = cubic_bezier_ease(fade_linear, 0.4, 0.0, 0.2, 1.0);
    let style = if owned.closing {
        MotionStyle {
            height: Some(owned.height * (1.0 - close_progress)),
            margin_top: Some(owned.margin_top * (1.0 - close_progress)),
            opacity: Some(1.0 - fade_progress),
            overflow_hidden: true,
            translate_y: None,
        }
    } else {
        MotionStyle {
            height: Some(owned.height * close_progress),
            margin_top: Some(owned.margin_top * close_progress),
            opacity: Some(close_progress),
            overflow_hidden: true,
            translate_y: None,
        }
    };
    surface.apply_motion(
        owned.element,
        if owned.closing {
            MotionKind::Collapse
        } else {
            MotionKind::Reveal
        },
        style,
    );
}

/// CSS `cubic-bezier(0.4, 0, 0.2, 1)` evaluation. The input is linear time share;
/// the result is the eased y share, using Newton iteration with bisection fallback.
pub fn cubic_bezier_ease(x: f64, x1: f64, y1: f64, x2: f64, y2: f64) -> f64 {
    if x <= 0.0 {
        return 0.0;
    }
    if x >= 1.0 {
        return 1.0;
    }
    fn sample(a1: f64, a2: f64, t: f64) -> f64 {
        3.0 * (1.0 - t) * (1.0 - t) * t * a1 + 3.0 * (1.0 - t) * t * t * a2 + t * t * t
    }
    fn derivative(a1: f64, a2: f64, t: f64) -> f64 {
        3.0 * (1.0 - t) * (1.0 - t) * a1
            + 6.0 * (1.0 - t) * t * (a2 - a1)
            + 3.0 * t * t * (1.0 - a2)
    }
    let mut t = x;
    for _ in 0..8 {
        let error = sample(x1, x2, t) - x;
        if error.abs() < 1e-6 {
            return sample(y1, y2, t);
        }
        let slope = derivative(x1, x2, t);
        if slope.abs() < 1e-6 {
            break;
        }
        t = (t - error / slope).clamp(0.0, 1.0);
    }
    let mut low = 0.0;
    let mut high = 1.0;
    t = x;
    for _ in 0..32 {
        let value = sample(x1, x2, t);
        if (value - x).abs() < 1e-7 {
            break;
        }
        if value < x {
            low = t;
        } else {
            high = t;
        }
        t = (low + high) * 0.5;
    }
    sample(y1, y2, t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct TestSurface {
        rows: HashMap<MotionElement, TestRow>,
        order: Vec<MotionElement>,
        reduced: bool,
    }

    struct TestRow {
        parent: Option<MotionElement>,
        height: f64,
        margin_top: f64,
        hidden: bool,
        scoped: bool,
        kind: Option<MotionKind>,
        style: MotionStyle,
    }

    impl TestSurface {
        fn row(&mut self, id: MotionElement, height: f64, parent: Option<MotionElement>) {
            self.rows.insert(
                id,
                TestRow {
                    parent,
                    height,
                    margin_top: 0.0,
                    hidden: false,
                    scoped: false,
                    kind: None,
                    style: MotionStyle::default(),
                },
            );
            self.order.push(id);
        }

        fn row_ref(&self, id: MotionElement) -> &TestRow {
            &self.rows[&id]
        }
    }

    impl MotionSurface for TestSurface {
        fn measure(&mut self, element: MotionElement) -> MotionMeasurement {
            let row = self.row_ref(element);
            MotionMeasurement {
                height: row.style.height.unwrap_or(row.height),
                margin_top: row.style.margin_top.unwrap_or(row.margin_top),
            }
        }
        fn apply_motion(&mut self, element: MotionElement, kind: MotionKind, style: MotionStyle) {
            let row = self.rows.get_mut(&element).unwrap();
            row.kind = Some(kind);
            row.style = style;
        }
        fn clear_motion(&mut self, element: MotionElement) {
            let row = self.rows.get_mut(&element).unwrap();
            row.kind = None;
            row.style = MotionStyle::default();
        }
        fn motion_kind(&self, element: MotionElement) -> Option<MotionKind> {
            self.rows[&element].kind
        }
        fn is_hidden(&self, element: MotionElement) -> bool {
            self.rows[&element].hidden
        }
        fn set_hidden(&mut self, element: MotionElement, hidden: bool, _searchable: bool) {
            self.rows.get_mut(&element).unwrap().hidden = hidden;
        }
        fn inside_hidden_ancestor(&self, element: MotionElement) -> bool {
            let mut parent = self.rows[&element].parent;
            while let Some(id) = parent {
                if self.rows[&id].hidden {
                    return true;
                }
                parent = self.rows[&id].parent;
            }
            false
        }
        fn inside_closing_ancestor(&self, element: MotionElement) -> bool {
            let mut parent = self.rows[&element].parent;
            while let Some(id) = parent {
                if self.rows[&id].kind == Some(MotionKind::Collapse) {
                    return true;
                }
                parent = self.rows[&id].parent;
            }
            false
        }
        fn in_motion_scope(&self, element: MotionElement) -> bool {
            let mut current = Some(element);
            while let Some(id) = current {
                if self.rows[&id].scoped {
                    return true;
                }
                current = self.rows[&id].parent;
            }
            false
        }
        fn contains(&self, ancestor: MotionElement, descendant: MotionElement) -> bool {
            let mut parent = self.rows[&descendant].parent;
            while let Some(id) = parent {
                if id == ancestor {
                    return true;
                }
                parent = self.rows[&id].parent;
            }
            false
        }
        fn document_order(&self, left: MotionElement, right: MotionElement) -> Ordering {
            self.order
                .iter()
                .position(|id| *id == left)
                .cmp(&self.order.iter().position(|id| *id == right))
        }
        fn reduced_motion(&self) -> bool {
            self.reduced
        }
    }

    fn motion() -> NativeFlowMotion {
        NativeFlowMotion::new(
            || -> Option<Box<dyn InputFoldDriver>> { None },
            |_| {},
            None::<fn(MotionElement)>,
        )
    }

    #[test]
    fn zero_size_collapse_commits_synchronously() {
        let mut surface = TestSurface::default();
        surface.row(1, 0.0, None);
        let mut motion = motion();
        let called = Rc::new(RefCell::new(false));
        let mark = called.clone();
        motion.collapse(&mut surface, 1, Box::new(move || *mark.borrow_mut() = true));
        assert!(*called.borrow());
        assert!(!motion.fold_active());
        assert!(!motion.active());
    }

    #[test]
    fn independent_collapse_finishes_on_the_close_clock_and_notifies_idle() {
        let mut surface = TestSurface::default();
        surface.row(1, 80.0, None);
        let mut motion = motion();
        let events = Rc::new(RefCell::new(Vec::new()));
        let hidden = events.clone();
        motion.collapse(
            &mut surface,
            1,
            Box::new(move || hidden.borrow_mut().push("hidden")),
        );
        let idle = events.clone();
        let _cancel_idle = motion.on_fold_idle(move || idle.borrow_mut().push("idle"));
        assert!(motion.fold_active());
        motion.advance_time(&mut surface, 51.0);
        assert_eq!(surface.row_ref(1).kind, Some(MotionKind::Collapse));
        motion.advance_time(&mut surface, 160.0);
        assert_eq!(&*events.borrow(), &["hidden", "idle"]);
        assert!(!motion.fold_active());
        assert_eq!(surface.row_ref(1).kind, None);
    }

    #[test]
    fn cancelling_a_collapse_restores_the_row_and_never_commits() {
        let mut surface = TestSurface::default();
        surface.row(1, 80.0, None);
        let mut motion = motion();
        let committed = Rc::new(RefCell::new(false));
        let mark = committed.clone();
        motion.collapse(&mut surface, 1, Box::new(move || *mark.borrow_mut() = true));
        motion.cancel_motion(&mut surface, 1);
        motion.advance_time(&mut surface, 300.0);
        assert!(!*committed.borrow());
        assert_eq!(surface.row_ref(1).kind, None);
        assert!(!motion.fold_active());
    }

    #[test]
    fn batch_includes_non_nested_closing_and_remaining_reveal_growth_in_order() {
        struct Driver {
            seen: Rc<RefCell<Vec<(MotionElement, f64, bool)>>>,
        }
        impl InputFoldDriver for Driver {
            fn begin(&mut self, boxes: &[InputFoldBox]) -> TravelSet {
                self.seen
                    .borrow_mut()
                    .extend(boxes.iter().map(|b| (b.element, b.height, b.closing)));
                Rc::new(RefCell::new(HashSet::new()))
            }
            fn prepare(&mut self, _progress: f64, _cancelled: bool) {}
            fn frame(&mut self, _progress: f64, _cancelled: bool) -> f64 {
                0.0
            }
            fn finish(&mut self, _cancelled: bool) {}
        }
        let seen = Rc::new(RefCell::new(Vec::new()));
        let driver_seen = seen.clone();
        let mut motion = NativeFlowMotion::new(
            move || {
                Some(Box::new(Driver {
                    seen: driver_seen.clone(),
                }) as Box<dyn InputFoldDriver>)
            },
            |_| {},
            None::<fn(MotionElement)>,
        );
        let mut surface = TestSurface::default();
        surface.row(1, 180.0, None);
        surface.row(2, 80.0, Some(1));
        surface.row(3, 50.0, None);
        surface.row(4, 30.0, None);
        motion.collapse(&mut surface, 2, Box::new(|| {}));
        motion.collapse(&mut surface, 1, Box::new(|| {}));
        motion.collapse(&mut surface, 3, Box::new(|| {}));
        motion.reveal(&mut surface, 4);
        motion.flush_batches(&mut surface);
        assert_eq!(
            seen.borrow().as_slice(),
            &[(1, 180.0, true), (3, 50.0, true), (4, 30.0, false)]
        );
    }

    #[test]
    fn rows_closing_during_a_batch_survive_settlement_and_drive_the_next_batch() {
        struct Driver {
            begins: Rc<RefCell<Vec<Vec<MotionElement>>>>,
        }
        impl InputFoldDriver for Driver {
            fn begin(&mut self, boxes: &[InputFoldBox]) -> TravelSet {
                self.begins
                    .borrow_mut()
                    .push(boxes.iter().map(|b| b.element).collect());
                Rc::new(RefCell::new(HashSet::new()))
            }
            fn prepare(&mut self, _progress: f64, _cancelled: bool) {}
            fn frame(&mut self, _progress: f64, _cancelled: bool) -> f64 {
                0.0
            }
            fn finish(&mut self, _cancelled: bool) {}
        }
        let begins = Rc::new(RefCell::new(Vec::<Vec<MotionElement>>::new()));
        let driver_begins = begins.clone();
        let mut motion = NativeFlowMotion::new(
            move || {
                Some(Box::new(Driver {
                    begins: driver_begins.clone(),
                }) as Box<dyn InputFoldDriver>)
            },
            |_| {},
            None::<fn(MotionElement)>,
        );
        let mut surface = TestSurface::default();
        surface.row(1, 180.0, None);
        motion.collapse(&mut surface, 1, Box::new(|| {}));
        motion.flush_batches(&mut surface);
        motion.advance_time(&mut surface, 32.0);
        surface.row(2, 60.0, None);
        let late_done = Rc::new(RefCell::new(false));
        let mark_done = late_done.clone();
        motion.collapse(
            &mut surface,
            2,
            Box::new(move || *mark_done.borrow_mut() = true),
        );
        assert!(!*late_done.borrow());
        motion.advance_time(&mut surface, 232.0);
        assert_eq!(begins.borrow().as_slice(), &[vec![1], vec![2]]);
        assert!(surface.rows.contains_key(&2));
        motion.advance_time(&mut surface, 600.0);
        assert!(!*late_done.borrow());
        motion.advance_time(&mut surface, 800.0);
        assert!(*late_done.borrow());
    }

    #[test]
    fn reduced_motion_completes_a_driver_batch_synchronously() {
        struct Driver {
            finished: Rc<RefCell<Option<bool>>>,
        }
        impl InputFoldDriver for Driver {
            fn begin(&mut self, _boxes: &[InputFoldBox]) -> TravelSet {
                Rc::new(RefCell::new(HashSet::new()))
            }
            fn prepare(&mut self, _progress: f64, _cancelled: bool) {}
            fn frame(&mut self, _progress: f64, _cancelled: bool) -> f64 {
                0.0
            }
            fn finish(&mut self, cancelled: bool) {
                *self.finished.borrow_mut() = Some(cancelled);
            }
        }
        let finished = Rc::new(RefCell::new(None));
        let driver_finished = finished.clone();
        let mut motion = NativeFlowMotion::new(
            move || {
                Some(Box::new(Driver {
                    finished: driver_finished.clone(),
                }) as Box<dyn InputFoldDriver>)
            },
            |_| {},
            None::<fn(MotionElement)>,
        );
        let mut surface = TestSurface::default();
        surface.reduced = true;
        surface.row(1, 180.0, None);
        let committed = Rc::new(RefCell::new(false));
        let mark = committed.clone();
        motion.collapse(&mut surface, 1, Box::new(move || *mark.borrow_mut() = true));
        motion.flush_batches(&mut surface);
        assert!(*committed.borrow());
        assert_eq!(*finished.borrow(), Some(false));
    }

    #[test]
    fn visibility_transition_cancels_a_stale_hide_when_reopened() {
        let mut surface = TestSurface::default();
        surface.row(0, 0.0, None);
        surface.rows.get_mut(&0).unwrap().scoped = true;
        surface.row(1, 80.0, Some(0));
        let mut motion = motion();
        let mut transition = FlowTransition::new();
        transition.apply(&mut motion, &mut surface, 1, false, true, || {});
        transition.apply(&mut motion, &mut surface, 1, true, true, || {
            // The collapse commit is intentionally absent; reopening must cancel it.
        });
        assert!(motion.fold_active());
        transition.apply(&mut motion, &mut surface, 1, false, true, || {});
        assert!(!motion.fold_active());
        assert_eq!(surface.row_ref(1).kind, None);
    }

    #[test]
    fn cubic_bezier_matches_standard_endpoints_and_midpoint_direction() {
        assert_eq!(cubic_bezier_ease(0.0, 0.4, 0.0, 0.2, 1.0), 0.0);
        assert_eq!(cubic_bezier_ease(1.0, 0.4, 0.0, 0.2, 1.0), 1.0);
        let mid = cubic_bezier_ease(0.5, 0.4, 0.0, 0.2, 1.0);
        assert!(mid > 0.5 && mid < 1.0);
    }
}
