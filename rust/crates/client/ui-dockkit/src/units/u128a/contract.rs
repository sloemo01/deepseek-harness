//! The embedder-facing contract, ported from `contract/adapter.ts`: the
//! localized label set every control reads, and the intent surface the
//! controller exposes. Gesture capture and DOM measurement from the
//! TypeScript component layer are replaced by GPUI's own pointer events and
//! layout system in the view layer; the pure measurement rules they feed
//! live in [`crate::units::u128a::geometry`].

use super::types::DockZone;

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
    /// The split control, while the pane is too narrow for two working
    /// halves.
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

/// Why a pane cannot split right now.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SplitBlock {
    /// The pane budget (`MAX_DOCK_PANES`) is spent.
    Budget,
    /// The pane is too narrow for two working halves.
    Width,
}
