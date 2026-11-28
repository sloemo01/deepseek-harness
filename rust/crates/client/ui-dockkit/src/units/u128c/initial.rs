//! Initial state and the identity mint every operation draws its new ids from.
//! Ids are minted outside `apply_op` so a recorded sequence replays to the
//! exact same tree.
//!
//! What the first tab *is* belongs to the embedder: pass a factory and this
//! module only decides where it sits.

use indexmap::IndexMap;

use crate::units::u128b::types::{
    DockMode, LayoutNode, LayoutState, PaneHost, PaneId, PaneNode, SplitId, TabId, TabRecord,
};

/// Prefix-typed id source every planner accepts. This is the native form of
/// TypeScript's overloaded `Mint` function: one implementation supplies tab,
/// pane, floating-pane, and split ids, each branded by use.
pub trait Mint {
    /// The next tab id.
    fn tab(&mut self) -> TabId;
    /// The next docked pane id.
    fn pane(&mut self) -> PaneId;
    /// The next floating pane id.
    fn float(&mut self) -> PaneId;
    /// The next split id.
    fn split(&mut self) -> SplitId;
}

/// Monotonic id source; one instance belongs to one surface's sequence.
pub struct IdMinter {
    counter: u64,
}

impl Default for IdMinter {
    fn default() -> Self {
        Self::new(0)
    }
}

impl IdMinter {
    /// Create an id source counting from `seed`.
    pub fn new(seed: u64) -> Self {
        Self { counter: seed }
    }

    fn mint(&mut self, prefix: &str) -> String {
        self.counter += 1;
        format!("{prefix}{}", self.counter)
    }

    /// The next tab id.
    pub fn tab(&mut self) -> TabId {
        TabId::new(self.mint("tab"))
    }

    /// The next pane id.
    pub fn pane(&mut self) -> PaneId {
        PaneId::new(self.mint("pane"))
    }

    /// The next floating pane id.
    pub fn float(&mut self) -> PaneId {
        PaneId::new(self.mint("float"))
    }

    /// The next split id.
    pub fn split(&mut self) -> SplitId {
        SplitId::new(self.mint("split"))
    }
}

impl Mint for IdMinter {
    fn tab(&mut self) -> TabId {
        self.tab()
    }

    fn pane(&mut self) -> PaneId {
        self.pane()
    }

    fn float(&mut self) -> PaneId {
        self.float()
    }

    fn split(&mut self) -> SplitId {
        self.split()
    }
}

/// Builds the tab record a newly seeded pane should hold.
pub type TabFactory<'a> = &'a dyn Fn(TabId) -> TabRecord;

/// The state a surface starts in: collapsed, one docked pane, and whatever tab
/// `make_initial_tab` supplies.
///
/// The first tab belongs to the initial state rather than to an operation, so
/// expanding and collapsing never accumulates copies of it.
pub fn create_initial_state(
    minter: &mut IdMinter,
    make_initial_tab: Option<TabFactory<'_>>,
    mode: DockMode,
) -> LayoutState {
    let pane_id = minter.pane();
    let initial = make_initial_tab.map(|factory| factory(minter.tab()));
    let mut nodes = IndexMap::new();
    nodes.insert(
        pane_id.clone().into(),
        LayoutNode::Pane(PaneNode {
            id: pane_id.clone(),
            host: PaneHost::Dock,
            tabs: initial
                .as_ref()
                .map(|tab| vec![tab.id.clone()])
                .unwrap_or_default(),
            active_tab_id: initial.as_ref().map(|tab| tab.id.clone()),
            rect: None,
        }),
    );
    let mut tabs = IndexMap::new();
    if let Some(tab) = initial {
        tabs.insert(tab.id.clone(), tab);
    }
    LayoutState {
        nodes,
        tabs,
        root_id: pane_id.clone().into(),
        floats: Vec::new(),
        active_pane_id: pane_id,
        expanded: false,
        mode,
    }
}
