//! The intent layer's stateful embedding: one controller per docking surface,
//! GPUI-free, and itself the observable source the UI subscribes to
//! (`subscribe` + `snapshot`, whose reference only changes when the layout
//! does).
//!
//! Every method here is a planner call plus recording plus one notification.
//! The decisions live in `planner` so an embedder holding its layout in an
//! external store shares them rather than reimplementing them; a planner that
//! returns no operations records nothing and notifies nobody.
//!
//! The controller holds no host concepts: what a seeded tab contains arrives
//! as a factory, and a tab's `kind` is an opaque string.

use std::rc::Rc;

use super::constraints::can_split;
use super::initial::{IdMinter, TabFactory, create_initial_state};
use super::planner::{
    OpenContentInput, active_dock_pane_id as docked_active_pane, plan_add_tab, plan_drop_tab,
    plan_duplicate_tab, plan_float_tab, plan_open_content, plan_place_tab, plan_resize_split,
    plan_set_expanded, plan_set_mode, plan_split_pane, plan_unfloat_pane,
};
use super::sequence::Sequencer;
use super::tree::{LayoutError, LayoutResult};
use crate::units::u128b::types::{
    DockMode, DockZone, FloatRect, LayoutOp, LayoutState, PaneId, SplitId, TabId,
};

/// Everything the rendering layer reads, in one immutable value.
#[derive(Clone)]
pub struct DockSnapshot {
    /// The layout state.
    pub state: LayoutState,
    /// Whether a step back exists.
    pub can_undo: bool,
    /// Whether a step forward exists.
    pub can_redo: bool,
    /// Whether the docked grid still has room for another pane.
    pub can_split: bool,
    /// Recorded operation count, redo branch included.
    pub op_count: usize,
    /// How many recorded intents are applied.
    pub cursor: usize,
}

/// What the embedder seeds new panes with.
pub struct DockControllerOptions<'a> {
    /// Builds the tab the starting pane holds; omit to start empty.
    pub make_initial_tab: Option<TabFactory<'a>>,
    /// Builds the tab a pane created by `split_pane` holds; omit to leave it
    /// empty.
    pub make_pane_tab: Option<TabFactory<'a>>,
    /// Starting presentation; defaults to `push`.
    pub mode: DockMode,
}

impl Default for DockControllerOptions<'_> {
    fn default() -> Self {
        Self {
            make_initial_tab: None,
            make_pane_tab: None,
            mode: DockMode::Push,
        }
    }
}

type Listener = Rc<dyn Fn()>;

/// One docking surface: history, interaction limits, and change notification.
///
/// Listeners are `Rc` callbacks: a docking surface is single-threaded UI
/// state, matching the TypeScript embedder contract.
pub struct DockController<'a> {
    minter: IdMinter,
    sequencer: Sequencer,
    listeners: Vec<Listener>,
    make_pane_tab: Option<TabFactory<'a>>,
    snapshot: Rc<DockSnapshot>,
}

impl<'a> DockController<'a> {
    /// Start a surface over `options`' tab factories.
    pub fn new(options: DockControllerOptions<'a>) -> Self {
        let mut minter = IdMinter::default();
        let initial = create_initial_state(&mut minter, options.make_initial_tab, options.mode);
        let sequencer = Sequencer::new(initial);
        let snapshot = DockSnapshot {
            state: sequencer.state().clone(),
            can_undo: sequencer.can_undo(),
            can_redo: sequencer.can_redo(),
            can_split: can_split(sequencer.state()),
            op_count: 0,
            cursor: sequencer.cursor(),
        };
        Self {
            minter,
            sequencer,
            listeners: Vec::new(),
            make_pane_tab: options.make_pane_tab,
            snapshot: Rc::new(snapshot),
        }
    }

    /// Observe layout changes; the listener is called after every committed
    /// change. Drop the returned index with `unsubscribe` to remove it.
    pub fn subscribe(&mut self, listener: Listener) -> usize {
        self.listeners.push(listener);
        self.listeners.len() - 1
    }

    /// Remove a listener by the index `subscribe` returned. Slots are not
    /// compacted, so indices stay stable.
    pub fn unsubscribe(&mut self, index: usize) {
        if index < self.listeners.len() {
            // Replace with a no-op rather than shifting every later index.
            self.listeners[index] = Rc::new(|| {});
        }
    }

    /// Current snapshot; the same reference until the layout changes.
    pub fn snapshot(&self) -> Rc<DockSnapshot> {
        Rc::clone(&self.snapshot)
    }

    /// Recorded sequence, for tests and the operation readout.
    pub fn ops(&self) -> Vec<LayoutOp> {
        self.sequencer.ops()
    }

    fn build_snapshot(&self) -> DockSnapshot {
        let state = self.sequencer.state().clone();
        DockSnapshot {
            can_undo: self.sequencer.can_undo(),
            can_redo: self.sequencer.can_redo(),
            can_split: can_split(&state),
            op_count: self.sequencer.ops().len(),
            cursor: self.sequencer.cursor(),
            state,
        }
    }

    fn commit(&mut self) {
        self.snapshot = Rc::new(self.build_snapshot());
        for listener in &self.listeners {
            listener();
        }
    }

    fn state(&self) -> &LayoutState {
        self.sequencer.state()
    }

    /// Record a planned intent as one history entry. Empty plans record
    /// nothing and notify nobody.
    fn run(&mut self, ops: &[LayoutOp]) -> LayoutResult<bool> {
        if ops.is_empty() {
            return Ok(false);
        }
        self.sequencer.dispatch_all(ops)?;
        self.commit();
        Ok(true)
    }

    /// Expand or collapse the docked area. Floating panels are unaffected.
    pub fn set_expanded(&mut self, expanded: bool) -> LayoutResult<()> {
        self.run(&plan_set_expanded(self.state(), expanded))?;
        Ok(())
    }

    /// Flip the docked area between expanded and collapsed.
    pub fn toggle_expanded(&mut self) -> LayoutResult<()> {
        self.set_expanded(!self.state().expanded)
    }

    /// Switch how the docked area is presented.
    pub fn set_mode(&mut self, mode: DockMode) -> LayoutResult<()> {
        self.run(&plan_set_mode(self.state(), mode))?;
        Ok(())
    }

    /// Split a pane to its right and seat the embedder's pane tab in the new
    /// pane. Returns false when the docked grid is already at `MAX_DOCK_PANES`.
    pub fn split_pane(&mut self, pane_id: Option<&PaneId>) -> LayoutResult<bool> {
        let ops = {
            let state = self.state().clone();
            plan_split_pane(&state, &mut self.minter, pane_id, self.make_pane_tab)?
        };
        self.run(&ops)
    }

    /// Seat the pane-tab factory's tab at the end of a pane's strip. Returns
    /// false when there is no factory or the pane is not docked.
    pub fn add_tab(&mut self, pane_id: &PaneId) -> LayoutResult<bool> {
        let ops = {
            let state = self.state().clone();
            plan_add_tab(&state, &mut self.minter, pane_id, self.make_pane_tab)?
        };
        self.run(&ops)
    }

    /// Open content, or focus the tab already showing it.
    pub fn open_content(&mut self, input: &OpenContentInput) -> LayoutResult<TabId> {
        let planned = {
            let state = self.state().clone();
            plan_open_content(&state, &mut self.minter, input)?
        };
        self.run(&planned.ops)?;
        Ok(planned.tab_id)
    }

    /// Open a second, independent tab on the same content.
    pub fn duplicate_tab(&mut self, tab_id: &TabId) -> LayoutResult<TabId> {
        let planned = {
            let state = self.state().clone();
            plan_duplicate_tab(&state, &mut self.minter, tab_id)?
        };
        self.run(&planned.ops)?;
        Ok(planned.tab_id)
    }

    /// Destroy a tab and its content state. A floating host panel goes with
    /// it.
    pub fn close_tab(&mut self, tab_id: &TabId) -> LayoutResult<()> {
        self.run(&[LayoutOp::CloseTab {
            tab_id: tab_id.clone(),
        }])?;
        Ok(())
    }

    /// Focus a tab, its pane, and raise that pane when it floats.
    pub fn focus_tab(&mut self, tab_id: &TabId) -> LayoutResult<()> {
        self.run(&[LayoutOp::FocusTab {
            tab_id: tab_id.clone(),
        }])?;
        Ok(())
    }

    /// Focus a pane, raising it when it floats.
    pub fn focus_pane(&mut self, pane_id: &PaneId) -> LayoutResult<()> {
        self.run(&[LayoutOp::FocusPane {
            pane_id: pane_id.clone(),
        }])?;
        Ok(())
    }

    /// Move a tab inside its own pane; `index` is its position in the strip
    /// without it.
    pub fn reorder_tab(&mut self, tab_id: &TabId, index: usize) -> LayoutResult<()> {
        self.run(&[LayoutOp::ReorderTab {
            tab_id: tab_id.clone(),
            index,
        }])?;
        Ok(())
    }

    /// Put a tab at an explicit slot: a reorder inside its own pane, otherwise
    /// a move (or a return, when it currently floats). Returns false when the
    /// placement changes nothing.
    pub fn place_tab(
        &mut self,
        tab_id: &TabId,
        to_pane_id: &PaneId,
        index: usize,
    ) -> LayoutResult<bool> {
        let ops = plan_place_tab(self.state(), tab_id, to_pane_id, index)?;
        self.run(&ops)
    }

    /// Resolve a tab drop inside the docked area. Returns false when the drop
    /// changes nothing or the grid is full.
    pub fn drop_tab(
        &mut self,
        tab_id: &TabId,
        target_pane_id: &PaneId,
        zone: DockZone,
    ) -> LayoutResult<bool> {
        let ops = {
            let state = self.state().clone();
            // The controller passes no backfill factory: a pane's only tab
            // released on its own edge changes nothing here, matching the
            // TypeScript controller exactly.
            plan_drop_tab(&state, &mut self.minter, tab_id, target_pane_id, zone, None)?
        };
        self.run(&ops)
    }

    /// Take a tab out into a floating panel. Returns the new floating pane id.
    pub fn float_tab(&mut self, tab_id: &TabId, rect: Option<FloatRect>) -> LayoutResult<PaneId> {
        let (ops, pane_id) = {
            let state = self.state().clone();
            plan_float_tab(&state, &mut self.minter, tab_id, rect)
        };
        self.run(&ops)?;
        Ok(pane_id)
    }

    /// Send a floating panel's tab back into the docked tree.
    pub fn unfloat_pane(
        &mut self,
        pane_id: &PaneId,
        to_pane_id: Option<&PaneId>,
    ) -> LayoutResult<()> {
        let ops = plan_unfloat_pane(self.state(), pane_id, to_pane_id)?;
        self.run(&ops)?;
        Ok(())
    }

    /// Record the net position of a floating-panel drag; the panel is focused
    /// and raised with it.
    pub fn move_float(&mut self, pane_id: &PaneId, x: f64, y: f64) -> LayoutResult<()> {
        self.run(&[LayoutOp::MoveFloat {
            pane_id: pane_id.clone(),
            x,
            y,
        }])?;
        Ok(())
    }

    /// Record the net rectangle of a floating-panel resize; the panel is
    /// focused and raised with it.
    pub fn resize_float(&mut self, pane_id: &PaneId, rect: FloatRect) -> LayoutResult<()> {
        self.run(&[LayoutOp::ResizeFloat {
            pane_id: pane_id.clone(),
            rect,
        }])?;
        Ok(())
    }

    /// Record the net sizes of a divider drag, clamped to the pane minimum.
    pub fn resize_split(&mut self, split_id: &SplitId, sizes: &[f64]) -> LayoutResult<()> {
        self.run(&plan_resize_split(split_id, sizes, None))?;
        Ok(())
    }

    /// Step back one intent, or one run of consecutive focus-only intents.
    /// Returns false when there is nothing to undo.
    pub fn undo(&mut self) -> LayoutResult<bool> {
        if !self.sequencer.undo()? {
            return Ok(false);
        }
        self.commit();
        Ok(true)
    }

    /// Step forward over what the matching undo stepped back. Returns false
    /// when there is nothing to redo.
    pub fn redo(&mut self) -> LayoutResult<bool> {
        if !self.sequencer.redo()? {
            return Ok(false);
        }
        self.commit();
        Ok(true)
    }

    /// The pane a new tab lands in, for an embedder that needs to name it: the
    /// active pane when docked, else the first docked pane.
    pub fn active_dock_pane_id(&self) -> LayoutResult<PaneId> {
        docked_active_pane(self.state())
    }
}

impl crate::units::u128b::adapter::DockIntents for DockController<'_> {
    type Error = LayoutError;

    fn focus_tab(&mut self, tab_id: &TabId) -> LayoutResult<()> {
        DockController::focus_tab(self, tab_id)
    }

    fn focus_pane(&mut self, pane_id: &PaneId) -> LayoutResult<()> {
        DockController::focus_pane(self, pane_id)
    }

    fn split_pane(&mut self, pane_id: &PaneId) -> LayoutResult<()> {
        DockController::split_pane(self, Some(pane_id)).map(|_| ())
    }

    fn add_tab(&mut self, pane_id: &PaneId) -> LayoutResult<()> {
        DockController::add_tab(self, pane_id).map(|_| ())
    }

    fn close_tab(&mut self, tab_id: &TabId) -> LayoutResult<()> {
        DockController::close_tab(self, tab_id)
    }

    fn duplicate_tab(&mut self, tab_id: &TabId) -> LayoutResult<()> {
        DockController::duplicate_tab(self, tab_id).map(|_| ())
    }

    fn float_tab(&mut self, tab_id: &TabId, rect: Option<FloatRect>) -> LayoutResult<()> {
        DockController::float_tab(self, tab_id, rect).map(|_| ())
    }

    fn unfloat_pane(&mut self, pane_id: &PaneId) -> LayoutResult<()> {
        DockController::unfloat_pane(self, pane_id, None)
    }

    fn place_tab(&mut self, tab_id: &TabId, to_pane_id: &PaneId, index: usize) -> LayoutResult<()> {
        DockController::place_tab(self, tab_id, to_pane_id, index).map(|_| ())
    }

    fn drop_tab(&mut self, tab_id: &TabId, pane_id: &PaneId, zone: DockZone) -> LayoutResult<()> {
        DockController::drop_tab(self, tab_id, pane_id, zone).map(|_| ())
    }

    fn move_float(&mut self, pane_id: &PaneId, x: f64, y: f64) -> LayoutResult<()> {
        DockController::move_float(self, pane_id, x, y)
    }

    fn resize_float(&mut self, pane_id: &PaneId, rect: FloatRect) -> LayoutResult<()> {
        DockController::resize_float(self, pane_id, rect)
    }

    fn resize_split(&mut self, split_id: &SplitId, sizes: &[f64]) -> LayoutResult<()> {
        DockController::resize_split(self, split_id, sizes)
    }
}
