//! Scroll-surface facade abstracting the DOM operations of
//! `use-chat-viewport.ts` for native GPUI adapters.
//!
//! The TypeScript oracle reads and writes DOM geometry directly
//! (`scrollTop`/`scrollHeight`/`clientHeight`, `getBoundingClientRect`,
//! visibility and data attributes, the turn spacer). A native adapter — GPUI
//! scroll handle plus a row-geometry index maintained by the chat flow view —
//! implements this trait; every piece of viewport policy in
//! [`super::viewport`] is an exact port operating on these primitives.
//!
//! Geometry is CSS-pixel geometry in viewport coordinates, exactly as the
//! oracle measures it: the scroller's content box top is the scrollport's
//! painted top edge.

/// Viewport-coordinate rectangle (CSS pixels).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub top: f64,
    pub bottom: f64,
    pub left: f64,
    pub right: f64,
}

impl Rect {
    pub fn height(&self) -> f64 {
        self.bottom - self.top
    }
}

/// One measured top-level row: the adapter flattens the slot anchor's
/// `display:contents` children exactly as the oracle's row queries do.
pub trait ChatSurface {
    /// Adapter-defined row handle, stable within one measurement epoch.
    type Row: Copy + Eq + std::fmt::Debug;

    // -- scrollport geometry -------------------------------------------------

    /// Current clamped scroll offset (`scroller.scrollTop`).
    fn scroll_top(&self) -> f64;
    /// Write an instant scroll offset and report the clamped result, matching
    /// the DOM write-then-read-back clamping the oracle relies on.
    fn write_scroll_top(&mut self, top: f64) -> f64;
    /// `scroller.scrollHeight`, including any fold room.
    fn scroll_height(&self) -> f64;
    /// `scroller.clientHeight`.
    fn client_height(&self) -> f64;
    /// `scroller.getBoundingClientRect()`.
    fn scroller_rect(&self) -> Rect;
    /// Composer seat rect top when mounted (`composer.getBoundingClientRect().top`).
    fn composer_top(&self) -> Option<f64>;
    /// Content height of the ordered column (`column.offsetHeight`).
    fn column_height(&self) -> f64;

    // -- fold room spacer ------------------------------------------------------

    /// Current reserved room below closing rows, in pixels (0 when unset).
    fn spacer_height(&self) -> f64;
    /// Install fold room; `setSpacer` writes empty for non-positive heights.
    fn write_spacer(&mut self, height: f64);

    // -- top-level rows ---------------------------------------------------------

    /// Ordered top-level rows of the flow column, slot anchors flattened.
    fn flow_rows(&self) -> Vec<Self::Row>;
    /// `row.getBoundingClientRect()`.
    fn row_rect(&self, row: Self::Row) -> Rect;
    /// Whether the row carries the hidden attribute itself.
    fn row_hidden(&self, row: Self::Row) -> bool;
    /// `row.closest('[hidden]') !== null`: hidden or under a hidden ancestor.
    fn row_under_hidden(&self, row: Self::Row) -> bool;
    /// Whether the row is still connected to the document.
    fn row_connected(&self, row: Self::Row) -> bool;
    /// `:empty` equivalence for paging eligibility.
    fn row_empty(&self, row: Self::Row) -> bool;
    /// `outer.contains(inner)`.
    fn row_contains(&self, outer: Self::Row, inner: Self::Row) -> bool;
    /// `compareDocumentPosition` preceding test: whether `before` precedes
    /// `after` in document order.
    fn row_precedes(&self, before: Self::Row, after: Self::Row) -> bool;
    /// Whether the row or a descendant carries `data-chat-motion`.
    fn row_has_motion(&self, row: Self::Row) -> bool;
    /// `data-chat-turn` as an integer, when present and safe.
    fn row_turn(&self, row: Self::Row) -> Option<i64>;
    /// `data-chat-anchor-key`.
    fn row_anchor_key(&self, row: Self::Row) -> Option<String>;
    /// `data-chat-node-key` (turn navigation names the original Node).
    fn row_node_key(&self, row: Self::Row) -> Option<String>;
    /// `data-chat-group-key` presence: group member rows relocate with their body.
    fn row_group_key(&self, row: Self::Row) -> Option<String>;
    /// `data-chat-flow-kind` (turn controls excluded from reading positions).
    fn row_flow_kind(&self, row: Self::Row) -> Option<String>;

    /// Apply or clear the fold batch's sibling-spacing marker
    /// (`column.dataset.inputFold`): while active, the adapter's row spacing
    /// uses the fold transition overrides. Default no-op for adapters that
    /// fold spacing into their row writes directly.
    fn set_input_fold_marker(&mut self, _active: bool) {}

    // -- anchor queries ---------------------------------------------------------

    /// Rows carrying `data-chat-anchor-key`, excluding hidden rows and rows
    /// under hidden ancestors, in document order.
    fn anchor_rows(&self) -> Vec<Self::Row>;
    /// Rows eligible for capture fallback:
    /// `[data-chat-flow-key]:not([data-chat-group-key]):not(turn-process)`,
    /// non-empty, not hidden.
    fn capture_rows(&self) -> Vec<Self::Row>;
    /// First eligible paging seat in document order
    /// (`[data-chat-paging-anchor]:not(:empty):not([hidden])`).
    fn paging_anchor(&self) -> Option<Self::Row>;
    /// Rows carrying `data-chat-turn`, not hidden, in document order.
    fn turn_rows(&self) -> Vec<Self::Row>;
    /// Point hit-test for the capture anchor (`document.elementsFromPoint`):
    /// rows hit at the viewport-centered reading line, innermost first.
    fn rows_at_point(&self, x: f64, y: f64) -> Vec<Self::Row>;
    /// Inner step-process content anchor of an open group's header row:
    /// `[data-step-process-content] > [data-chat-anchor-key]:not(:empty)`.
    fn group_content_anchor(&self, row: Self::Row) -> Option<Self::Row>;

    // -- step-process inner scrolling --------------------------------------------

    /// The `data-step-process-body` ancestor of a row, when grouped.
    fn group_body_of(&self, row: Self::Row) -> Option<Self::Row>;
    /// The `data-step-process-content` child of a group body.
    fn group_content_of(&self, body: Self::Row) -> Option<Self::Row>;
    /// Inner-scrollport metrics of a group body (`scrollMetrics`).
    fn group_body_metrics(&self, body: Self::Row) -> Option<(f64, f64, f64)>;
    /// Write one group body's scroll offset, returning the clamped result.
    fn write_group_body_scroll(&mut self, body: Self::Row, top: f64) -> f64;

    // -- browser-anchoring capability ----------------------------------------------

    /// Whether the platform performs native scroll anchoring
    /// (`CSS.supports('overflow-anchor', 'auto')`). GPUI performs no implicit
    /// anchoring, so the native adapter reports `false`.
    fn supports_scroll_anchoring(&self) -> bool {
        false
    }
}

/// Scroll position, floor, and viewport height (`ViewportMetrics`).
///
/// Reuses the merged `u115a` geometry type: the same port of
/// `use-scroll-follow.ts`'s `ViewportMetrics`.
pub use crate::units::u115a::scroll::ViewportMetrics;

/// `scrollMetrics`: current position and range of a scrollport.
pub fn scroll_metrics<S: ChatSurface + ?Sized>(surface: &S) -> ViewportMetrics {
    ViewportMetrics {
        top: surface.scroll_top(),
        height: surface.client_height(),
        floor: (surface.scroll_height() - surface.client_height()).max(0.0),
    }
}
