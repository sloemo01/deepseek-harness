//! Internal prop-share types the kit's components pass among themselves,
//! ported from `components/render.ts`.
//!
//! React events and nodes are host types, so this native contract is generic
//! over the rendered node `N` and carries platform-neutral pointer/key facts.
//! The GPUI component layer owns conversion from GPUI events at its boundary;
//! no docking behavior is reimplemented there.

use std::rc::Rc;

use super::adapter::{DockLabels, TabMenuExtras, TabRenderer};
use super::pointer::PointerEventData;
use super::types::{PaneId, SplitId, TabId, TabRecord};
use crate::units::u128c::geometry::DropTarget;

/// Why a pane's split control is disabled: the pane budget, or too little
/// width for two halves.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SplitBlock {
    /// The pane budget (`MAX_DOCK_PANES`) is spent.
    Budget,
    /// The pane is too narrow for two working halves.
    Width,
}

/// Keyboard facts a tab-trigger override may inspect.
#[derive(Clone, PartialEq, Debug)]
pub struct TriggerKeyEvent {
    /// Logical key text (`Enter`, `ArrowDown`, a character, ...).
    pub key: String,
    /// Whether shift was held.
    pub shift: bool,
    /// Whether control was held.
    pub ctrl: bool,
    /// Whether alt/option was held.
    pub alt: bool,
    /// Whether the platform command/meta key was held.
    pub meta: bool,
}

/// Context-menu pointer facts supplied to a tab-trigger override.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct TriggerContextMenuEvent {
    /// Viewport x.
    pub client_x: f64,
    /// Viewport y.
    pub client_y: f64,
    /// Button that opened the menu, when known.
    pub button: Option<i32>,
}

/// The trigger behavior the kit would otherwise put on its chip. The native
/// analog of the HTML attribute pick is a small value of event handlers and
/// focus participation.
#[derive(Clone, Default)]
pub struct TabTriggerHandlers {
    /// Secondary-click/menu gesture.
    pub on_context_menu: Option<Rc<dyn Fn(&TriggerContextMenuEvent)>>,
    /// Keyboard trigger handling.
    pub on_key_down: Option<Rc<dyn Fn(&TriggerKeyEvent)>>,
    /// Whether the trigger participates in sequential keyboard focus.
    pub tab_index: Option<i32>,
}

/// Overrides the kit popup trigger; the embedder owns rendering and dismissal.
pub type GetTabTriggerProps =
    Rc<dyn Fn(&TabRecord, &PaneId, Option<TabTriggerHandlers>) -> TabTriggerHandlers>;

/// What a pane subtree needs: settled callbacks, gesture starters, and live
/// preview. Type parameter `N` is the host's rendered-node type.
pub struct PaneCallbacks<N> {
    /// Focus one tab.
    pub on_focus_tab: Rc<dyn Fn(&TabId)>,
    /// Focus one pane.
    pub on_focus_pane: Rc<dyn Fn(&PaneId)>,
    /// Split one pane.
    pub on_split_pane: Rc<dyn Fn(&PaneId)>,
    /// Add the seeded tab to one pane.
    pub on_add_tab: Rc<dyn Fn(&PaneId)>,
    /// Close one tab.
    pub on_close_tab: Rc<dyn Fn(&TabId)>,
    /// Begin dragging a tab; the surface owns the gesture from here.
    pub on_tab_pressed: Rc<dyn Fn(&TabId, &PointerEventData)>,
    /// Begin dragging a divider inside `SplitId`, at the boundary after `usize`.
    pub on_divider_pressed: Rc<dyn Fn(&SplitId, usize, &PointerEventData)>,
    /// Why a pane cannot split right now, or `None` while it can.
    pub split_block: Rc<dyn Fn(&PaneId) -> Option<SplitBlock>>,
    /// Hide blocked split controls instead of rendering them disabled.
    pub hide_split_when_blocked: Option<bool>,
    /// Whether a pane's strip draws the add control.
    pub can_add_tab: Rc<dyn Fn(&PaneId) -> bool>,
    /// Whether a tab may close via its close control, menu item, or middle click.
    pub can_close_tab: Rc<dyn Fn(&TabId) -> bool>,
    /// Live drop preview, or `None` while nothing is being dragged.
    pub drop_target: Option<DropTarget>,
    /// Show both horizontal landing regions while a body split is targeted.
    pub horizontal_drops: Option<bool>,
    /// Tab currently being dragged, so its chip can render as lifted.
    pub dragging_tab_id: Option<TabId>,
    /// Localized control copy.
    pub labels: DockLabels,
    /// Tab body renderer.
    pub render_tab: TabRenderer<N>,
    /// Chip/panel title renderer; absent means the record's `title` text.
    pub render_tab_title: Option<TabRenderer<N>>,
    /// Whether the embedder popup is preparing or visible; suppresses tab tooltips.
    pub tab_menu_open: Option<bool>,
    /// Override the kit popup; the embedder owns rendering and dismissal.
    pub get_tab_trigger_props: Option<GetTabTriggerProps>,
    /// Extra rows for the kit popup; ignored when `get_tab_trigger_props` is supplied.
    pub render_tab_menu_items: Option<TabMenuExtras<N>>,
    /// The pane whose strip hosts the embedder's surface-wide controls.
    pub chrome_pane_id: PaneId,
    /// Those controls; absent means the strip ends at the kit's own split control.
    pub chrome: Option<N>,
}
