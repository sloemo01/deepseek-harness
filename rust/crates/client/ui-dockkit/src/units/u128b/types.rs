//! Layout model and operation vocabulary. Types only: no runtime behavior, no
//! GPUI, and no host concepts — a tab's `kind` is an opaque string this kit
//! never interprets, so the embedder owns what content families exist.
//!
//! The model is a normalized recursive split tree. `nodes` holds every split
//! and pane keyed by id; `root_id` names the docked root; `floats` lists
//! floating panes bottom-to-top. A floating panel is not a second concept — it
//! is a pane whose `host` is `Float`, capacity 1 tab, drawn without a tab
//! strip.
//!
//! Ids are branded: a pane, a split, and a tab id never stand in for one
//! another or for a bare string, and only a mint (or a round trip of an id the
//! kit wrote itself) produces one.

use indexmap::IndexMap;

macro_rules! branded_id {
    ($(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        #[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
        pub struct $name(pub String);

        impl $name {
            /// Wrap an id string the kit itself produced (a mint, or a round
            /// trip of one it wrote). Never a parser for untrusted input.
            pub fn new(id: impl Into<String>) -> Self {
                Self(id.into())
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(&self.0)
            }
        }
    };
}

branded_id! {
    /// Identity of a pane node in `LayoutState.nodes`.
    PaneId
}

branded_id! {
    /// Identity of a split node in `LayoutState.nodes`.
    SplitId
}

branded_id! {
    /// Identity of one open tab; distinct copies of one content share
    /// `content_id`, never `TabId`.
    TabId
}

/// Identity of any node in `LayoutState.nodes`.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub enum NodeId {
    /// A pane node.
    Pane(PaneId),
    /// A split node.
    Split(SplitId),
}

impl NodeId {
    /// The raw id string.
    pub fn as_str(&self) -> &str {
        match self {
            NodeId::Pane(id) => &id.0,
            NodeId::Split(id) => &id.0,
        }
    }
}

impl From<PaneId> for NodeId {
    fn from(id: PaneId) -> Self {
        NodeId::Pane(id)
    }
}

impl From<SplitId> for NodeId {
    fn from(id: SplitId) -> Self {
        NodeId::Split(id)
    }
}

impl std::fmt::Display for NodeId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Direction a split lays its children out in.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SplitAxis {
    /// Children side by side.
    Row,
    /// Children stacked vertically.
    Column,
}

/// Which side of the reference pane a new pane takes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SplitDirection {
    /// Before the reference pane.
    Before,
    /// After the reference pane.
    After,
}

/// The five drop regions a pane offers a dragged tab.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DockZone {
    /// The pane body: the tab moves into the pane.
    Center,
    /// The top edge band.
    Top,
    /// The right edge band.
    Right,
    /// The bottom edge band.
    Bottom,
    /// The left edge band.
    Left,
}

/// How the docked area is presented.
///
/// `Push` takes room from its neighbours; `Fullscreen` covers the viewport. The
/// kit records the choice but does not implement either — the embedder reads
/// this and positions the surface. It lives here, beside `expanded`, because
/// switching is a recorded operation the user can step back through.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DockMode {
    /// The docked area pushes its neighbours aside.
    Push,
    /// The docked area covers the viewport.
    Fullscreen,
}

/// Viewport rectangle of a floating pane, in pixels.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct FloatRect {
    /// Left edge.
    pub x: f64,
    /// Top edge.
    pub y: f64,
    /// Width.
    pub width: f64,
    /// Height.
    pub height: f64,
}

/// Interior node: an ordered run of children along one axis with fractional sizes.
#[derive(Clone, PartialEq, Debug)]
pub struct SplitNode {
    /// The node's own id.
    pub id: SplitId,
    /// Layout direction.
    pub axis: SplitAxis,
    /// At least two children; a one-child split collapses into that child.
    pub children: Vec<NodeId>,
    /// Same length as `children`, each above zero, summing to 1.
    pub sizes: Vec<f64>,
}

/// Where a pane is drawn: inside the docked split tree, or as a viewport overlay.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PaneHost {
    /// Inside the docked split tree.
    Dock,
    /// A viewport overlay.
    Float,
}

/// Leaf node: an ordered tab list with at most one active tab.
#[derive(Clone, PartialEq, Debug)]
pub struct PaneNode {
    /// The node's own id.
    pub id: PaneId,
    /// Docked or floating.
    pub host: PaneHost,
    /// The strip, in order.
    pub tabs: Vec<TabId>,
    /// `None` exactly when `tabs` is empty.
    pub active_tab_id: Option<TabId>,
    /// Set exactly when `host` is `Float`.
    pub rect: Option<FloatRect>,
}

/// Either kind of tree node.
#[derive(Clone, PartialEq, Debug)]
pub enum LayoutNode {
    /// An interior split.
    Split(SplitNode),
    /// A leaf pane.
    Pane(PaneNode),
}

impl LayoutNode {
    /// The node's id, either kind.
    pub fn node_id(&self) -> NodeId {
        match self {
            LayoutNode::Split(split) => split.id.clone().into(),
            LayoutNode::Pane(pane) => pane.id.clone().into(),
        }
    }
}

/// One open tab.
///
/// `kind` selects the embedder's content family and is never interpreted here.
/// `content_id` is the identity `open_content` de-duplicates against, so two
/// tabs sharing it are deliberate copies of one thing.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct TabRecord {
    /// The tab's own id.
    pub id: TabId,
    /// The embedder's content family.
    pub kind: String,
    /// The content identity.
    pub content_id: String,
    /// The strip copy.
    pub title: String,
}

/// Id-keyed insertion-ordered record, mirroring the JavaScript object the
/// TypeScript model uses: iteration order is insertion order.
pub type NodeMap = IndexMap<NodeId, LayoutNode>;
/// Id-keyed insertion-ordered tab record map.
pub type TabMap = IndexMap<TabId, TabRecord>;

/// The whole layout of one docking surface. Every field is replaced rather
/// than mutated, and untouched sub-objects keep their identity so consumers
/// can compare by reference.
#[derive(Clone, PartialEq, Debug)]
pub struct LayoutState {
    /// Every split and pane, keyed by id.
    pub nodes: NodeMap,
    /// Every open tab.
    pub tabs: TabMap,
    /// Root of the docked tree; always a split or pane that exists in `nodes`.
    pub root_id: NodeId,
    /// Floating panes, bottom-to-top; the last entry is on top.
    pub floats: Vec<PaneId>,
    /// Focused pane, docked or floating.
    pub active_pane_id: PaneId,
    /// Whether the docked area is expanded; floating panes ignore it.
    pub expanded: bool,
    /// How the docked area is presented; floating panes ignore it.
    pub mode: DockMode,
}

/// Recipe for putting a pane back where it was, used by `LayoutOp::InsertPane`.
#[derive(Clone, PartialEq, Debug)]
pub enum PaneAttachment {
    /// Re-insert as a child of an existing split, restoring that split's sizes
    /// verbatim.
    Child {
        /// The split to rejoin.
        parent_id: SplitId,
        /// The slot in its children.
        index: usize,
        /// The split's sizes with the pane back, verbatim.
        sizes: Vec<f64>,
    },
    /// Re-create a collapsed split in `target_id`'s slot; `split` already
    /// lists both children.
    Wrap {
        /// The node whose slot the split re-takes.
        target_id: NodeId,
        /// The collapsed split, children and sizes included.
        split: SplitNode,
    },
    /// Re-insert a floating pane at its former z index.
    Float {
        /// The position in `floats`, bottom first.
        index: usize,
    },
}

/// One recorded layout mutation. Ids that an operation creates are carried in
/// the operation itself, so replaying a sequence from the same initial state
/// reproduces the same ids without any minting during apply.
///
/// `InsertPane`, `InsertTab`, and `RestoreFocus` exist to express inverses
/// exactly; they are applied like any other operation.
#[derive(Clone, PartialEq, Debug)]
pub enum LayoutOp {
    /// Give `pane_id` a new empty sibling pane along `axis`.
    Split {
        /// The reference pane.
        pane_id: PaneId,
        /// The new split's axis.
        axis: SplitAxis,
        /// Which side the new pane takes.
        direction: SplitDirection,
        /// The pane this operation creates.
        new_pane_id: PaneId,
        /// Used only when the reference pane's parent cannot host `axis` directly.
        new_split_id: SplitId,
    },
    /// Drop an empty docked pane and collapse the split it leaves behind.
    Merge {
        /// The empty pane to drop.
        pane_id: PaneId,
    },
    /// Add a new tab to a docked pane and focus it.
    OpenTab {
        /// The receiving pane.
        pane_id: PaneId,
        /// The tab record.
        tab: TabRecord,
        /// The strip slot.
        index: usize,
    },
    /// Destroy a tab and its content state; a floating host pane goes with it.
    CloseTab {
        /// The tab to destroy.
        tab_id: TabId,
    },
    /// Move a tab to a different docked pane.
    MoveTab {
        /// The moving tab.
        tab_id: TabId,
        /// The destination pane.
        to_pane_id: PaneId,
        /// The strip slot in it.
        index: usize,
    },
    /// Move a tab within its own pane.
    ReorderTab {
        /// The moving tab.
        tab_id: TabId,
        /// Its slot in the strip without it.
        index: usize,
    },
    /// Focus a tab, its owning pane, and raise that pane when floating.
    FocusTab {
        /// The tab to focus.
        tab_id: TabId,
    },
    /// Focus a pane and raise it when floating.
    FocusPane {
        /// The pane to focus.
        pane_id: PaneId,
    },
    /// Net result of a divider drag.
    Resize {
        /// The split whose divider moved.
        split_id: SplitId,
        /// The fractions the drag reached.
        sizes: Vec<f64>,
    },
    /// Take a tab out of the docked tree into a new floating pane.
    Float {
        /// The tab leaving the docked tree.
        tab_id: TabId,
        /// The floating pane this operation creates.
        new_pane_id: PaneId,
        /// Its viewport rectangle.
        rect: FloatRect,
    },
    /// Return a floating pane's only tab to a docked pane and destroy the
    /// floating pane.
    Unfloat {
        /// The floating pane.
        pane_id: PaneId,
        /// The destination docked pane.
        to_pane_id: PaneId,
        /// The strip slot in it.
        index: usize,
    },
    /// Net result of dragging a floating pane; the pane is focused and raised
    /// with it.
    MoveFloat {
        /// The floating pane.
        pane_id: PaneId,
        /// Its new left edge.
        x: f64,
        /// Its new top edge.
        y: f64,
    },
    /// Net result of resizing a floating pane; the pane is focused and raised
    /// with it.
    ResizeFloat {
        /// The floating pane.
        pane_id: PaneId,
        /// Its new rectangle.
        rect: FloatRect,
    },
    /// Expand or collapse the docked area.
    SetExpanded {
        /// Whether the docked area is shown.
        expanded: bool,
    },
    /// Switch how the docked area is presented.
    SetMode {
        /// The presentation.
        mode: DockMode,
    },
    /// Put a pane back, with the tab records it owned.
    InsertPane {
        /// The pane returning.
        pane: PaneNode,
        /// Its tab records.
        tabs: Vec<TabRecord>,
        /// Where it returns.
        attach: PaneAttachment,
    },
    /// Put one tab record back into a docked pane.
    InsertTab {
        /// The receiving pane.
        pane_id: PaneId,
        /// The tab record.
        tab: TabRecord,
        /// The strip slot.
        index: usize,
    },
    /// Restore focus facts an operation displaced.
    RestoreFocus {
        /// The focused pane.
        active_pane_id: PaneId,
        /// The floating z order.
        floats: Vec<PaneId>,
        /// Active tab per pane, for the panes the inverted operation touched.
        pane_active_tabs: IndexMap<PaneId, Option<TabId>>,
    },
}

impl LayoutOp {
    /// The operation's discriminant, in the TypeScript vocabulary.
    pub fn op_type(&self) -> &'static str {
        match self {
            LayoutOp::Split { .. } => "split",
            LayoutOp::Merge { .. } => "merge",
            LayoutOp::OpenTab { .. } => "openTab",
            LayoutOp::CloseTab { .. } => "closeTab",
            LayoutOp::MoveTab { .. } => "moveTab",
            LayoutOp::ReorderTab { .. } => "reorderTab",
            LayoutOp::FocusTab { .. } => "focusTab",
            LayoutOp::FocusPane { .. } => "focusPane",
            LayoutOp::Resize { .. } => "resize",
            LayoutOp::Float { .. } => "float",
            LayoutOp::Unfloat { .. } => "unfloat",
            LayoutOp::MoveFloat { .. } => "moveFloat",
            LayoutOp::ResizeFloat { .. } => "resizeFloat",
            LayoutOp::SetExpanded { .. } => "setExpanded",
            LayoutOp::SetMode { .. } => "setMode",
            LayoutOp::InsertPane { .. } => "insertPane",
            LayoutOp::InsertTab { .. } => "insertTab",
            LayoutOp::RestoreFocus { .. } => "restoreFocus",
        }
    }

    /// Whether the operation only moves focus; the sequencer collapses runs of
    /// these into one undo step.
    pub fn is_focus_op(&self) -> bool {
        matches!(
            self,
            LayoutOp::FocusTab { .. } | LayoutOp::FocusPane { .. } | LayoutOp::RestoreFocus { .. }
        )
    }
}

/// Result of applying one operation: the next state plus the operations that
/// undo it, in order.
pub struct ApplyResult {
    /// The next state.
    pub state: LayoutState,
    /// The undoing operations, in application order.
    pub inverse: Vec<LayoutOp>,
}
