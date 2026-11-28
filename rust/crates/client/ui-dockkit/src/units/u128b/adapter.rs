//! Outward embedder contract, ported from `contract/adapter.ts`: state in,
//! settled intents out. The kit owns no copy, no icon set, and no knowledge of
//! what a tab's `kind` means.
//!
//! React nodes have no meaning in the native port, so render callbacks are
//! generic over the host's node type (`N`). The GPUI view instantiates them
//! with GPUI elements; keeping the type parameter here leaves this contract
//! usable by a future browser UI without retyping the docking kit.

use std::rc::Rc;

use super::types::{DockZone, FloatRect, PaneId, SplitId, TabId, TabRecord};

/// Localized copy the kit's controls read. Every label is required: the kit
/// renders no copy of its own.
#[derive(Clone, PartialEq, Debug)]
pub struct DockLabels {
    /// Body of a pane holding no tabs.
    pub empty_pane: String,
    /// The split control, while splitting is allowed.
    pub split_pane: String,
    /// ARIA combination from the effective binding, when bound.
    pub split_pane_shortcut: Option<String>,
    /// Effective split keys shown as separate tooltip keycaps.
    pub split_pane_keys: Option<Vec<String>>,
    /// The split control, once the pane budget is spent.
    pub split_pane_disabled: String,
    /// The split control, while the pane is too narrow for two working halves.
    pub split_pane_narrow: String,
    /// Destroy a tab: the chip's close control and the menu's close item.
    pub close_tab: String,
    /// Effective close combination, when bound.
    pub close_tab_shortcut: Option<String>,
    /// Effective close keys shown as separate tooltip keycaps.
    pub close_tab_keys: Option<Vec<String>>,
    /// The strip's add control, which seats the embedder's seeded tab.
    pub add_tab: String,
    /// Send a floating panel back into the docked tree.
    pub dock_float: String,
    /// Close a floating panel.
    pub close_float: String,
    /// The drop hint's caption for each body zone a dragged tab can land on.
    pub drop_zone: DropZoneLabels,
}

/// The drop hint captions, one per body zone.
#[derive(Clone, PartialEq, Debug)]
pub struct DropZoneLabels {
    /// Centre: move the tab into the pane.
    pub center: String,
    /// Top edge: split above.
    pub top: String,
    /// Right edge: split right.
    pub right: String,
    /// Bottom edge: split below.
    pub bottom: String,
    /// Left edge: split left.
    pub left: String,
}

impl DropZoneLabels {
    /// The caption for one zone.
    pub fn get(&self, zone: DockZone) -> &str {
        match zone {
            DockZone::Center => &self.center,
            DockZone::Top => &self.top,
            DockZone::Right => &self.right,
            DockZone::Bottom => &self.bottom,
            DockZone::Left => &self.left,
        }
    }
}

/// Renders one tab's body or title in the host's element type. The embedder
/// dispatches on `tab.kind`, the only place that string carries meaning.
pub type TabRenderer<N> = Rc<dyn Fn(&TabRecord) -> N>;

/// Renders extra items at the end of one tab's context menu. An item that
/// acts must call the dismiss callback; in the native port the view layer
/// supplies it as the menu's close operation.
pub type TabMenuExtras<N> = Rc<dyn Fn(&TabRecord, Rc<dyn Fn()>) -> N>;

/// Net gesture results the kit reports. Each call is one settled intent —
/// never a drag frame — so an embedder recording them produces one operation
/// per gesture.
///
/// `DockController` implements the same operation surface; an embedder that
/// routes through its own store implements this trait instead.
pub trait DockIntents {
    /// The implementation's failure type. TypeScript reports operation failures
    /// by throwing; Rust carries them explicitly. Infallible embedders may use
    /// `std::convert::Infallible`.
    type Error;

    /// Focus a tab and its pane.
    fn focus_tab(&mut self, tab_id: &TabId) -> Result<(), Self::Error>;
    /// Focus a pane, raising it when it floats.
    fn focus_pane(&mut self, pane_id: &PaneId) -> Result<(), Self::Error>;
    /// Split a pane and seed the new one.
    fn split_pane(&mut self, pane_id: &PaneId) -> Result<(), Self::Error>;
    /// Add the embedder's seeded tab to a pane (the strip's `+`).
    fn add_tab(&mut self, pane_id: &PaneId) -> Result<(), Self::Error>;
    /// Destroy a tab.
    fn close_tab(&mut self, tab_id: &TabId) -> Result<(), Self::Error>;
    /// Copy a tab beside itself.
    fn duplicate_tab(&mut self, tab_id: &TabId) -> Result<(), Self::Error>;
    /// Float a tab, at `rect` when the release point decided one.
    fn float_tab(&mut self, tab_id: &TabId, rect: Option<FloatRect>) -> Result<(), Self::Error>;
    /// Return a floating panel's tab to the docked tree.
    fn unfloat_pane(&mut self, pane_id: &PaneId) -> Result<(), Self::Error>;
    /// Put a tab at an explicit strip slot. `index` is the caret slot counted
    /// over the destination strip's chips as drawn, the dragged chip included
    /// when the strip is its own.
    fn place_tab(
        &mut self,
        tab_id: &TabId,
        to_pane_id: &PaneId,
        index: usize,
    ) -> Result<(), Self::Error>;
    /// Resolve a release on a pane body: the centre moves in, an edge splits.
    fn drop_tab(
        &mut self,
        tab_id: &TabId,
        pane_id: &PaneId,
        zone: DockZone,
    ) -> Result<(), Self::Error>;
    /// Net position of a floating-panel drag; focusing and raising travel in
    /// the same recorded operation.
    fn move_float(&mut self, pane_id: &PaneId, x: f64, y: f64) -> Result<(), Self::Error>;
    /// Net rectangle of a floating-panel resize; focusing and raising travel
    /// in the same recorded operation.
    fn resize_float(&mut self, pane_id: &PaneId, rect: FloatRect) -> Result<(), Self::Error>;
    /// Net fractions of a divider drag.
    fn resize_split(&mut self, split_id: &SplitId, sizes: &[f64]) -> Result<(), Self::Error>;
}
