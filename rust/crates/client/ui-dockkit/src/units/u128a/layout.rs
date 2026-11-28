use std::{collections::BTreeMap, rc::Rc};

use super::{Axis, Direction, MAX_DOCK_PANES, Rect, Zone};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Ord, PartialOrd)]
pub struct PaneId(pub u64);
#[derive(Clone, Copy, Debug, PartialEq, Eq, Ord, PartialOrd)]
pub struct SplitId(pub u64);
#[derive(Clone, Copy, Debug, PartialEq, Eq, Ord, PartialOrd)]
pub struct TabId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeId {
    Pane(PaneId),
    Split(SplitId),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Push,
    Fullscreen,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tab {
    pub id: TabId,
    pub kind: String,
    pub content_id: String,
    pub title: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pane {
    pub tabs: Vec<TabId>,
    pub active: Option<TabId>,
    pub floating: Option<Rect>,
}

impl Pane {
    fn insert(&mut self, index: usize, tab: TabId) {
        self.tabs.insert(index.min(self.tabs.len()), tab);
        self.active = Some(tab);
    }

    fn remove(&mut self, tab: TabId) -> usize {
        let index = self
            .tabs
            .iter()
            .position(|&id| id == tab)
            .expect("tab belongs to pane");
        self.tabs.remove(index);
        if self.active == Some(tab) {
            self.active = self.tabs.get(index.saturating_sub(1)).copied();
        }
        index
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Split {
    pub axis: Axis,
    pub children: Vec<NodeId>,
    pub shares: Vec<f64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Dock {
    root: NodeId,
    panes: BTreeMap<PaneId, Rc<Pane>>,
    splits: BTreeMap<SplitId, Rc<Split>>,
    tabs: BTreeMap<TabId, Rc<Tab>>,
    floating: Vec<PaneId>,
    focused: PaneId,
    expanded: bool,
    mode: Mode,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Operation {
    Split {
        pane: PaneId,
        new_pane: PaneId,
        new_split: SplitId,
        axis: Axis,
        direction: Direction,
    },
    Merge(PaneId),
    Open {
        pane: PaneId,
        tab: Tab,
        index: usize,
    },
    Close(TabId),
    Move {
        tab: TabId,
        to: PaneId,
        index: usize,
    },
    Reorder {
        tab: TabId,
        index: usize,
    },
    FocusTab(TabId),
    FocusPane(PaneId),
    Resize {
        split: SplitId,
        shares: Vec<f64>,
    },
    Float {
        tab: TabId,
        new_pane: PaneId,
        rect: Rect,
    },
    Unfloat {
        pane: PaneId,
        to: PaneId,
        index: usize,
    },
    MoveFloat {
        pane: PaneId,
        x: f64,
        y: f64,
    },
    ResizeFloat {
        pane: PaneId,
        rect: Rect,
    },
    Expanded(bool),
    Mode(Mode),
}

impl Operation {
    fn focus_only(&self) -> bool {
        matches!(self, Self::FocusTab(_) | Self::FocusPane(_))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    MissingPane(PaneId),
    MissingSplit(SplitId),
    MissingTab(TabId),
    PaneExists(PaneId),
    SplitExists(SplitId),
    TabExists(TabId),
    FloatingPane(PaneId),
    DockedPane(PaneId),
    PaneNotEmpty,
    CannotMergeRoot,
    MoveWithinPane,
    InvalidShares,
    InvalidRect,
}

impl Dock {
    pub fn new(pane: PaneId, seed: Option<Tab>, mode: Mode) -> Self {
        let mut root = Pane::default();
        let mut tabs = BTreeMap::new();
        if let Some(tab) = seed {
            root.insert(0, tab.id);
            tabs.insert(tab.id, Rc::new(tab));
        }
        Self {
            root: NodeId::Pane(pane),
            panes: BTreeMap::from([(pane, Rc::new(root))]),
            splits: BTreeMap::new(),
            tabs,
            floating: Vec::new(),
            focused: pane,
            expanded: false,
            mode,
        }
    }

    pub fn root(&self) -> NodeId {
        self.root
    }
    pub fn pane(&self, id: PaneId) -> Option<&Pane> {
        self.panes.get(&id).map(Rc::as_ref)
    }
    pub fn split(&self, id: SplitId) -> Option<&Split> {
        self.splits.get(&id).map(Rc::as_ref)
    }
    pub fn tab(&self, id: TabId) -> Option<&Tab> {
        self.tabs.get(&id).map(Rc::as_ref)
    }
    pub fn floating(&self) -> &[PaneId] {
        &self.floating
    }
    pub fn focused(&self) -> PaneId {
        self.focused
    }
    pub fn mode(&self) -> Mode {
        self.mode
    }
    pub fn expanded(&self) -> bool {
        self.expanded
    }

    pub fn dock_panes(&self) -> Vec<PaneId> {
        let mut pending = vec![self.root];
        let mut panes = Vec::new();
        while let Some(next) = pending.pop() {
            match next {
                NodeId::Pane(pane) => panes.push(pane),
                NodeId::Split(split) => pending.extend(self.splits[&split].children.iter().rev()),
            }
        }
        panes
    }

    pub fn content_tab(&self, content_id: &str, kind: Option<&str>) -> Option<TabId> {
        self.dock_panes()
            .into_iter()
            .chain(self.floating.iter().copied())
            .flat_map(|pane| &self.panes[&pane].tabs)
            .copied()
            .find(|id| {
                let tab = &self.tabs[id];
                tab.content_id == content_id && kind.is_none_or(|kind| tab.kind == kind)
            })
    }

    pub fn place(&self, tab: TabId, to: PaneId, index: usize) -> Result<Option<Operation>, Error> {
        let from = self.tab_pane(tab)?;
        if self.require(to)?.floating.is_some() {
            return Ok(None);
        }
        if from == to {
            let current = self.panes[&from]
                .tabs
                .iter()
                .position(|&id| id == tab)
                .unwrap();
            let index = if index > current { index - 1 } else { index };
            return Ok((index != current).then_some(Operation::Reorder { tab, index }));
        }
        Ok(Some(self.into_pane(tab, from, to, index)))
    }

    pub fn drop_tab(
        &self,
        tab: TabId,
        target: PaneId,
        zone: Zone,
        new_pane: PaneId,
        new_split: SplitId,
        backfill: Option<Tab>,
    ) -> Result<Vec<Operation>, Error> {
        let from = self.tab_pane(tab)?;
        let target_pane = self.require(target)?;
        if target_pane.floating.is_some() {
            return Ok(vec![]);
        }
        let Some((axis, direction)) = zone.split() else {
            return Ok(if from == target {
                vec![]
            } else {
                vec![self.into_pane(tab, from, target, target_pane.tabs.len())]
            });
        };
        let vacates = from == target && target_pane.tabs.len() == 1;
        if self.panes.len() - self.floating.len() >= MAX_DOCK_PANES || vacates && backfill.is_none()
        {
            return Ok(vec![]);
        }
        let mut ops = vec![Operation::Split {
            pane: target,
            axis,
            direction,
            new_pane,
            new_split,
        }];
        if vacates && let Some(tab) = backfill {
            ops.push(Operation::Open {
                pane: target,
                tab,
                index: target_pane.tabs.len(),
            });
        }
        ops.push(self.into_pane(tab, from, new_pane, 0));
        Ok(ops)
    }

    pub fn settle(&self, seed: impl FnOnce() -> Option<Tab>) -> Vec<Operation> {
        let mut dock = self.clone();
        let mut ops = Vec::new();
        while let Some(empty) = dock
            .dock_panes()
            .into_iter()
            .find(|pane| NodeId::Pane(*pane) != dock.root && dock.panes[pane].tabs.is_empty())
        {
            let op = Operation::Merge(empty);
            dock.apply(&op)
                .expect("empty non-root dock pane is mergeable");
            ops.push(op);
        }
        if let NodeId::Pane(pane) = dock.root
            && dock.panes[&pane].tabs.is_empty()
            && let Some(tab) = seed()
        {
            ops.push(Operation::Open {
                pane,
                tab,
                index: 0,
            });
        }
        ops
    }

    fn into_pane(&self, tab: TabId, from: PaneId, to: PaneId, index: usize) -> Operation {
        if self.panes[&from].floating.is_some() {
            Operation::Unfloat {
                pane: from,
                to,
                index,
            }
        } else {
            Operation::Move { tab, to, index }
        }
    }

    fn require(&self, id: PaneId) -> Result<&Pane, Error> {
        self.pane(id).ok_or(Error::MissingPane(id))
    }

    fn docked(&self, id: PaneId) -> Result<(), Error> {
        if self.require(id)?.floating.is_some() {
            return Err(Error::FloatingPane(id));
        }
        Ok(())
    }

    fn float_rect(&self, id: PaneId) -> Result<Rect, Error> {
        self.require(id)?.floating.ok_or(Error::DockedPane(id))
    }

    fn pane_mut(&mut self, id: PaneId) -> &mut Pane {
        Rc::make_mut(self.panes.get_mut(&id).expect("pane exists"))
    }

    fn split_mut(&mut self, id: SplitId) -> &mut Split {
        Rc::make_mut(self.splits.get_mut(&id).expect("split exists"))
    }

    fn parent(&self, id: NodeId) -> Option<(SplitId, usize)> {
        self.splits.iter().find_map(|(&split, node)| {
            node.children
                .iter()
                .position(|&child| child == id)
                .map(|index| (split, index))
        })
    }

    fn replace(&mut self, old: NodeId, new: NodeId) {
        if let Some((parent, index)) = self.parent(old) {
            self.split_mut(parent).children[index] = new;
        } else {
            self.root = new;
        }
    }

    fn tab_pane(&self, tab: TabId) -> Result<PaneId, Error> {
        self.panes
            .iter()
            .find_map(|(&id, pane)| pane.tabs.contains(&tab).then_some(id))
            .ok_or(Error::MissingTab(tab))
    }

    fn focus(&mut self, pane: PaneId) {
        self.focused = pane;
        if self.panes[&pane].floating.is_some() {
            self.floating.retain(|id| *id != pane);
            self.floating.push(pane);
        }
    }

    fn remove_pane(&mut self, id: PaneId) {
        self.panes.remove(&id);
        self.floating.retain(|pane| *pane != id);
        if self.focused == id {
            self.focused = self.dock_panes()[0];
        }
    }

    fn split_pane(
        &mut self,
        pane: PaneId,
        sibling: PaneId,
        new_split: SplitId,
        axis: Axis,
        direction: Direction,
    ) -> Result<(), Error> {
        self.docked(pane)?;
        if self.panes.contains_key(&sibling) {
            return Err(Error::PaneExists(sibling));
        }
        let target = NodeId::Pane(pane);
        let sibling_id = NodeId::Pane(sibling);
        if let Some((parent, index)) = self.parent(target)
            && self.splits[&parent].axis == axis
        {
            let parent = self.split_mut(parent);
            parent.children.insert(
                index + usize::from(direction == Direction::After),
                sibling_id,
            );
            parent.shares[index] /= 2.;
            parent.shares.insert(index + 1, parent.shares[index]);
        } else {
            if self.splits.contains_key(&new_split) {
                return Err(Error::SplitExists(new_split));
            }
            self.replace(target, NodeId::Split(new_split));
            let children = if direction == Direction::After {
                vec![target, sibling_id]
            } else {
                vec![sibling_id, target]
            };
            self.splits.insert(
                new_split,
                Rc::new(Split {
                    axis,
                    children,
                    shares: vec![0.5; 2],
                }),
            );
        }
        self.panes.insert(sibling, Rc::new(Pane::default()));
        Ok(())
    }

    fn merge(&mut self, pane: PaneId) -> Result<(), Error> {
        let node = self.require(pane)?;
        if !node.tabs.is_empty() {
            return Err(Error::PaneNotEmpty);
        }
        if node.floating.is_none() {
            let (split, index) = self
                .parent(NodeId::Pane(pane))
                .ok_or(Error::CannotMergeRoot)?;
            if self.splits[&split].children.len() == 2 {
                let survivor = self.splits[&split].children[1 - index];
                self.replace(NodeId::Split(split), survivor);
                self.splits.remove(&split);
            } else {
                let split = self.split_mut(split);
                split.children.remove(index);
                split.shares.remove(index);
                normalize(&mut split.shares);
            }
        }
        self.remove_pane(pane);
        Ok(())
    }

    fn reshape(&mut self, pane: PaneId, rect: Rect) {
        self.pane_mut(pane).floating = Some(rect);
        self.focus(pane);
    }

    fn apply(&mut self, op: &Operation) -> Result<(), Error> {
        match *op {
            Operation::Split {
                pane,
                new_pane,
                new_split,
                axis,
                direction,
            } => self.split_pane(pane, new_pane, new_split, axis, direction)?,
            Operation::Merge(pane) => self.merge(pane)?,
            Operation::Open {
                pane,
                ref tab,
                index,
            } => {
                self.docked(pane)?;
                if self.tabs.contains_key(&tab.id) {
                    return Err(Error::TabExists(tab.id));
                }
                self.tabs.insert(tab.id, Rc::new(tab.clone()));
                self.pane_mut(pane).insert(index, tab.id);
                self.focus(pane);
            }
            Operation::Close(tab) => {
                let pane = self.tab_pane(tab)?;
                if self.panes[&pane].floating.is_some() {
                    self.remove_pane(pane);
                } else {
                    self.pane_mut(pane).remove(tab);
                }
                self.tabs.remove(&tab);
            }
            Operation::Move { tab, to, index } => {
                let from = self.tab_pane(tab)?;
                self.docked(from)?;
                self.docked(to)?;
                if from == to {
                    return Err(Error::MoveWithinPane);
                }
                self.pane_mut(from).remove(tab);
                self.pane_mut(to).insert(index, tab);
                self.focus(to);
            }
            Operation::Reorder { tab, index } => {
                let pane = self.tab_pane(tab)?;
                let node = self.pane_mut(pane);
                let active = node.active;
                node.remove(tab);
                node.insert(index, tab);
                node.active = active;
            }
            Operation::FocusTab(tab) => {
                let pane = self.tab_pane(tab)?;
                self.pane_mut(pane).active = Some(tab);
                self.focus(pane);
            }
            Operation::FocusPane(pane) => {
                self.require(pane)?;
                self.focus(pane);
            }
            Operation::Resize { split, ref shares } => {
                let count = self
                    .split(split)
                    .ok_or(Error::MissingSplit(split))?
                    .children
                    .len();
                if shares.len() != count
                    || shares
                        .iter()
                        .any(|&share| !share.is_finite() || share <= 0.)
                    || !shares.iter().sum::<f64>().is_finite()
                {
                    return Err(Error::InvalidShares);
                }
                let next = &mut self.split_mut(split).shares;
                next.clone_from(shares);
                normalize(next);
            }
            Operation::Float {
                tab,
                new_pane,
                rect,
            } => {
                let from = self.tab_pane(tab)?;
                self.docked(from)?;
                if self.panes.contains_key(&new_pane) {
                    return Err(Error::PaneExists(new_pane));
                }
                self.pane_mut(from).remove(tab);
                self.panes.insert(
                    new_pane,
                    Rc::new(Pane {
                        tabs: vec![tab],
                        active: Some(tab),
                        floating: Some(rect),
                    }),
                );
                self.focus(new_pane);
            }
            Operation::Unfloat { pane, to, index } => {
                self.float_rect(pane)?;
                self.docked(to)?;
                let tab = self.panes[&pane].tabs[0];
                self.remove_pane(pane);
                self.pane_mut(to).insert(index, tab);
                self.focus(to);
            }
            Operation::MoveFloat { pane, x, y } => {
                let rect = self.float_rect(pane)?;
                self.reshape(pane, Rect { x, y, ..rect });
            }
            Operation::ResizeFloat { pane, rect } => {
                self.float_rect(pane)?;
                if !(rect.size.width > 0. && rect.size.height > 0.) {
                    return Err(Error::InvalidRect);
                }
                self.reshape(pane, rect);
            }
            Operation::Expanded(expanded) => self.expanded = expanded,
            Operation::Mode(mode) => self.mode = mode,
        }
        Ok(())
    }
}

fn normalize(shares: &mut [f64]) {
    let sum = shares.iter().sum::<f64>();
    for share in shares {
        *share /= sum;
    }
}

struct Intent {
    after: Rc<Dock>,
    operations: Vec<Operation>,
}

pub struct Sequencer {
    initial: Rc<Dock>,
    intents: Vec<Intent>,
    cursor: usize,
}

impl Sequencer {
    pub fn new(initial: Dock) -> Self {
        Self {
            initial: Rc::new(initial),
            intents: Vec::new(),
            cursor: 0,
        }
    }

    pub fn state(&self) -> Rc<Dock> {
        self.intents
            .get(..self.cursor)
            .and_then(|intents| intents.last())
            .map_or_else(|| self.initial.clone(), |intent| intent.after.clone())
    }

    pub fn record(&mut self, operations: Vec<Operation>) -> Result<Rc<Dock>, Error> {
        let state = self.state();
        if operations.is_empty() {
            return Ok(state);
        }
        let mut next = (*state).clone();
        for operation in &operations {
            next.apply(operation)?;
        }
        let after = Rc::new(next);
        self.intents.truncate(self.cursor);
        self.intents.push(Intent {
            after: after.clone(),
            operations,
        });
        self.cursor += 1;
        Ok(after)
    }

    pub fn recorded(&self) -> impl Iterator<Item = &Operation> {
        self.intents[..self.cursor]
            .iter()
            .flat_map(|intent| &intent.operations)
    }

    pub fn undo(&mut self) -> bool {
        if self.cursor == 0 {
            return false;
        }
        self.cursor -= 1;
        if self.focus_intent(self.cursor) {
            while self.cursor > 0 && self.focus_intent(self.cursor - 1) {
                self.cursor -= 1;
            }
        }
        true
    }

    pub fn redo(&mut self) -> bool {
        if self.cursor == self.intents.len() {
            return false;
        }
        let group = self.focus_intent(self.cursor);
        self.cursor += 1;
        if group {
            while self.focus_intent(self.cursor) {
                self.cursor += 1;
            }
        }
        true
    }

    fn focus_intent(&self, index: usize) -> bool {
        self.intents
            .get(index)
            .is_some_and(|intent| intent.operations.iter().all(Operation::focus_only))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u128a::FLOAT_DEFAULT_SIZE;

    fn tab(id: u64) -> Tab {
        Tab {
            id: TabId(id),
            kind: "editor".into(),
            content_id: format!("document:{id}"),
            title: format!("Document {id}"),
        }
    }

    #[test]
    fn edge_drop_backfills_the_only_tab_and_undo_restores_every_structural_fact() {
        let pane = PaneId(1);
        let new = PaneId(2);
        let split = SplitId(1);
        let mut history = Sequencer::new(Dock::new(pane, Some(tab(1)), Mode::Push));
        let initial = history.state();
        assert!(
            initial
                .drop_tab(TabId(1), pane, Zone::Left, new, split, None)
                .unwrap()
                .is_empty()
        );
        let ops = initial
            .drop_tab(TabId(1), pane, Zone::Left, new, split, Some(tab(2)))
            .unwrap();
        let after = history.record(ops).unwrap();
        assert_eq!(after.dock_panes(), [new, pane]);
        assert_eq!(after.pane(new).unwrap().active, Some(TabId(1)));
        assert_eq!(after.pane(pane).unwrap().active, Some(TabId(2)));
        assert_eq!(after.focused(), new);
        assert!(history.undo());
        assert!(Rc::ptr_eq(&history.state(), &initial));
        assert!(history.redo());
        assert_eq!(history.state(), after);
    }

    #[test]
    fn focus_runs_are_one_intent_and_invalid_transactions_never_publish() {
        let root = PaneId(1);
        let float = PaneId(2);
        let mut history = Sequencer::new(Dock::new(root, Some(tab(1)), Mode::Push));
        let initial = history.state();
        assert_eq!(
            history.record(vec![Operation::Expanded(true), Operation::Close(TabId(99))]),
            Err(Error::MissingTab(TabId(99)))
        );
        assert!(Rc::ptr_eq(&history.state(), &initial));
        let floated = history
            .record(vec![Operation::Float {
                tab: TabId(1),
                new_pane: float,
                rect: Rect {
                    x: 16.,
                    y: 18.,
                    size: FLOAT_DEFAULT_SIZE,
                },
            }])
            .unwrap();
        assert_eq!(floated.place(TabId(1), float, 0), Ok(None));
        history.record(vec![Operation::FocusPane(root)]).unwrap();
        history.record(vec![Operation::FocusPane(float)]).unwrap();
        assert!(history.undo());
        assert!(Rc::ptr_eq(&history.state(), &floated));
        let changed = history
            .record(vec![Operation::Unfloat {
                pane: float,
                to: root,
                index: 0,
            }])
            .unwrap();
        assert!(changed.floating().is_empty());
        assert!(!history.redo());
        assert_eq!(history.recorded().count(), 2);
    }
}
