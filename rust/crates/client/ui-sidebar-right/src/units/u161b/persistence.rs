//! Validated current-layout snapshots; undo history belongs to the live window.
//!
//! The browser oracle stores whole-session JSON in localStorage. Native hosts
//! supply the same three-method key/value backend; the byte format is identical.

use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use dsh_client_ui_dockkit::units::u128a::{
    self as dock, DockMode, FloatRect, History, IdMinter, LayoutNode, LayoutState, NodeId,
    PaneHost, PaneId, PaneNode, SplitAxis, SplitId, SplitNode, TabId, TabRecord,
};
use dsh_ui_prelude::serde_json::{Map, Value, json};
use indexmap::IndexMap;

use super::contract::is_content_tab;
use super::stores::SurfaceState;

/// Persistence namespace shared by scoped stores and startup discovery.
pub const SIDEBAR_PERSISTENCE: &str = "dsh.sidebar-right.v1";

/// Key/value backing store corresponding to browser localStorage.
pub trait KeyValueStorage {
    fn get(&self, key: &str) -> Option<String>;
    fn set(&self, key: &str, value: &str);
    fn remove(&self, key: &str);
    fn keys(&self) -> Vec<String> {
        Vec::new()
    }
}

/// In-memory storage adapter for tests and nonpersistent compositions.
#[derive(Default)]
pub struct MemoryKeyValueStorage {
    values: Mutex<std::collections::HashMap<String, String>>,
}

impl KeyValueStorage for MemoryKeyValueStorage {
    fn get(&self, key: &str) -> Option<String> {
        self.values.lock().ok()?.get(key).cloned()
    }
    fn set(&self, key: &str, value: &str) {
        if let Ok(mut values) = self.values.lock() {
            values.insert(key.into(), value.into());
        }
    }
    fn remove(&self, key: &str) {
        if let Ok(mut values) = self.values.lock() {
            values.remove(key);
        }
    }
    fn keys(&self) -> Vec<String> {
        self.values
            .lock()
            .map(|values| values.keys().cloned().collect())
            .unwrap_or_default()
    }
}

fn valid_id(raw: &str, prefix: &[&str], minted: u64) -> bool {
    for prefix in prefix {
        if let Some(digits) = raw.strip_prefix(prefix) {
            if digits.is_empty()
                || digits.starts_with('0')
                || !digits.bytes().all(|byte| byte.is_ascii_digit())
            {
                return false;
            }
            return digits
                .parse::<u64>()
                .is_ok_and(|value| value > 0 && value <= minted);
        }
    }
    false
}

fn encode_rect(rect: FloatRect) -> Value {
    json!({"x": rect.x, "y": rect.y, "width": rect.width, "height": rect.height})
}

fn decode_rect(value: &Value) -> Option<FloatRect> {
    let rect = FloatRect {
        x: value.get("x")?.as_f64()?,
        y: value.get("y")?.as_f64()?,
        width: value.get("width")?.as_f64()?,
        height: value.get("height")?.as_f64()?,
    };
    (rect.width > 0.0 && rect.height > 0.0).then_some(rect)
}

fn encode_layout(layout: &LayoutState) -> Value {
    let nodes: Map<String, Value> = layout.nodes.iter().map(|(id, node)| {
        let value = match node {
            LayoutNode::Pane(pane) => {
                let mut object = json!({
                    "kind": "pane", "id": pane.id.0.clone(), "host": if pane.host == PaneHost::Dock { "dock" } else { "float" },
                    "tabs": pane.tabs.iter().map(|id| id.0.clone()).collect::<Vec<_>>(),
                });
                if let Some(active) = &pane.active_tab_id { object["activeTabId"] = json!(active.0.clone()); }
                if let Some(rect) = pane.rect { object["rect"] = encode_rect(rect); }
                object
            }
            LayoutNode::Split(split) => json!({
                "kind": "split", "id": split.id.0.clone(),
                "axis": if split.axis == SplitAxis::Row { "row" } else { "column" },
                "children": split.children.iter().map(|id| id.as_str().to_owned()).collect::<Vec<_>>(),
                "sizes": split.sizes,
            }),
        };
        (id.as_str().to_owned(), value)
    }).collect();
    let tabs: Map<String, Value> = layout.tabs.iter().map(|(id, tab)| {
        (id.0.clone(), json!({"id": tab.id.0.clone(), "kind": tab.kind.clone(), "contentId": tab.content_id.clone(), "title": tab.title.clone()}))
    }).collect();
    json!({
        "nodes": nodes,
        "tabs": tabs,
        "rootId": layout.root_id.as_str(),
        "floats": layout.floats.iter().map(|id| id.0.clone()).collect::<Vec<_>>(),
        "activePaneId": layout.active_pane_id.0.clone(),
        "expanded": layout.expanded,
        "mode": if layout.mode == DockMode::Push { "push" } else { "fullscreen" },
    })
}

fn parse_node_id(raw: &str, minted: u64) -> Option<NodeId> {
    if valid_id(raw, &["pane", "float"], minted) {
        return Some(NodeId::Pane(PaneId::new(raw)));
    }
    if valid_id(raw, &["split"], minted) {
        return Some(NodeId::Split(SplitId::new(raw)));
    }
    None
}

fn decode_layout(value: &Value, minted: u64) -> Option<LayoutState> {
    let mut nodes = IndexMap::new();
    for (id, node) in value.get("nodes")?.as_object()? {
        let kind = node.get("kind")?.as_str()?;
        if node.get("id")?.as_str()? != id.as_str() {
            return None;
        }
        let decoded = match kind {
            "pane" => {
                if !valid_id(id, &["pane", "float"], minted) {
                    return None;
                }
                let host = match node.get("host")?.as_str()? {
                    "dock" => PaneHost::Dock,
                    "float" => PaneHost::Float,
                    _ => return None,
                };
                let tabs = node
                    .get("tabs")?
                    .as_array()?
                    .iter()
                    .map(|id| {
                        let raw = id.as_str()?;
                        valid_id(raw, &["tab"], minted).then(|| TabId::new(raw))
                    })
                    .collect::<Option<Vec<_>>>()?;
                let active = match node.get("activeTabId") {
                    None | Some(Value::Null) => None,
                    Some(raw) => {
                        let raw = raw.as_str()?;
                        if !valid_id(raw, &["tab"], minted) {
                            return None;
                        }
                        Some(TabId::new(raw))
                    }
                };
                let rect = match node.get("rect") {
                    None | Some(Value::Null) => None,
                    Some(raw) => Some(decode_rect(raw)?),
                };
                LayoutNode::Pane(PaneNode {
                    id: PaneId::new(id.clone()),
                    host,
                    tabs,
                    active_tab_id: active,
                    rect,
                })
            }
            "split" => {
                if !valid_id(id, &["split"], minted) {
                    return None;
                }
                let axis = match node.get("axis")?.as_str()? {
                    "row" => SplitAxis::Row,
                    "column" => SplitAxis::Column,
                    _ => return None,
                };
                let children = node
                    .get("children")?
                    .as_array()?
                    .iter()
                    .map(|id| parse_node_id(id.as_str()?, minted))
                    .collect::<Option<Vec<_>>>()?;
                let sizes = node
                    .get("sizes")?
                    .as_array()?
                    .iter()
                    .map(Value::as_f64)
                    .collect::<Option<Vec<_>>>()?;
                if children.len() < 2 || sizes.len() < 2 || sizes.iter().any(|size| *size <= 0.0) {
                    return None;
                }
                LayoutNode::Split(SplitNode {
                    id: SplitId::new(id.clone()),
                    axis,
                    children,
                    sizes,
                })
            }
            _ => return None,
        };
        nodes.insert(parse_node_id(id, minted)?, decoded);
    }
    let mut tabs = IndexMap::new();
    for (id, tab) in value.get("tabs")?.as_object()? {
        if !valid_id(id, &["tab"], minted) || tab.get("id")?.as_str()? != id.as_str() {
            return None;
        }
        let kind = tab.get("kind")?.as_str()?;
        let content_id = tab.get("contentId")?.as_str()?;
        if kind.is_empty() || content_id.is_empty() {
            return None;
        }
        let record = TabRecord {
            id: TabId::new(id.clone()),
            kind: kind.into(),
            content_id: content_id.into(),
            title: tab.get("title")?.as_str()?.into(),
        };
        tabs.insert(TabId::new(id.clone()), record);
    }
    let root_id = parse_node_id(value.get("rootId")?.as_str()?, minted)?;
    let floats = value
        .get("floats")?
        .as_array()?
        .iter()
        .map(|id| {
            let raw = id.as_str()?;
            valid_id(raw, &["pane", "float"], minted).then(|| PaneId::new(raw))
        })
        .collect::<Option<Vec<_>>>()?;
    let active_raw = value.get("activePaneId")?.as_str()?;
    if !valid_id(active_raw, &["pane", "float"], minted) {
        return None;
    }
    let mode = match value.get("mode")?.as_str()? {
        "push" => DockMode::Push,
        "fullscreen" => DockMode::Fullscreen,
        _ => return None,
    };
    Some(LayoutState {
        nodes,
        tabs,
        root_id,
        floats,
        active_pane_id: PaneId::new(active_raw),
        expanded: value.get("expanded")?.as_bool()?,
        mode,
    })
}

/// Validate the oracle's graph invariants beyond field shape.
fn validate_references(layout: &LayoutState, minted: u64) -> bool {
    let mut visited = HashSet::new();
    let mut used_tabs = HashSet::new();
    let mut pending = vec![(layout.root_id.clone(), PaneHost::Dock)];
    pending.extend(
        layout
            .floats
            .iter()
            .map(|id| (NodeId::Pane(id.clone()), PaneHost::Float)),
    );
    for (id, host) in pending {
        let Some(entry) = layout.nodes.get(&id) else {
            return false;
        };
        if !visited.insert(id.clone()) {
            return false;
        }
        match entry {
            LayoutNode::Split(split) => {
                if host != PaneHost::Dock
                    || id != layout.root_id
                    || split.axis != SplitAxis::Row
                    || split.children.len() != 2
                    || split.children.len() != split.sizes.len()
                    || (split.sizes.iter().sum::<f64>() - 1.0).abs() > 1e-9
                {
                    return false;
                }
                // The product's two-column shape is closed; valid saved layouts cannot nest splits.
                if split
                    .children
                    .iter()
                    .any(|child| matches!(child, NodeId::Split(_)))
                {
                    return false;
                }
                for child in &split.children {
                    let Some(node) = layout.nodes.get(child) else {
                        return false;
                    };
                    if let LayoutNode::Pane(pane) = node {
                        if pane.host != PaneHost::Dock || pane.rect.is_some() {
                            return false;
                        }
                        if pane.tabs.is_empty() {
                            if pane.active_tab_id.is_some() {
                                return false;
                            }
                        } else if !pane
                            .active_tab_id
                            .as_ref()
                            .is_some_and(|active| pane.tabs.contains(active))
                        {
                            return false;
                        }
                        for tab in &pane.tabs {
                            if !used_tabs.insert(tab.clone()) || !layout.tabs.contains_key(tab) {
                                return false;
                            }
                        }
                        if !visited.insert(child.clone()) {
                            return false;
                        }
                    } else {
                        return false;
                    }
                }
            }
            LayoutNode::Pane(pane) => {
                if pane.host != host
                    || (host == PaneHost::Float && (pane.rect.is_none() || pane.tabs.len() != 1))
                    || (host == PaneHost::Dock && pane.rect.is_some())
                {
                    return false;
                }
                if pane.tabs.is_empty() {
                    if pane.active_tab_id.is_some() {
                        return false;
                    }
                } else if !pane
                    .active_tab_id
                    .as_ref()
                    .is_some_and(|active| pane.tabs.contains(active))
                {
                    return false;
                }
                for tab in &pane.tabs {
                    if !used_tabs.insert(tab.clone()) || !layout.tabs.contains_key(tab) {
                        return false;
                    }
                }
            }
        }
    }
    if visited.len() != layout.nodes.len() {
        return false;
    }
    if layout.tabs.len() != used_tabs.len() {
        return false;
    }
    matches!(
        layout
            .nodes
            .get(&NodeId::Pane(layout.active_pane_id.clone())),
        Some(LayoutNode::Pane(_))
    ) && layout.nodes.values().all(|node| match node {
        LayoutNode::Pane(pane) => valid_id(&pane.id.0, &["pane", "float"], minted),
        LayoutNode::Split(split) => valid_id(&split.id.0, &["split"], minted),
    })
}

/// Remove transient window-local content and restore the saved shell shape.
fn restored_layout(mut layout: LayoutState, minted: u64) -> LayoutState {
    let transient: Vec<_> = layout
        .tabs
        .values()
        .filter(|tab| is_content_tab(tab))
        .map(|tab| tab.id.clone())
        .collect();
    for tab in transient {
        if let Ok(result) = dock::apply_op(&layout, &dock::LayoutOp::CloseTab { tab_id: tab }) {
            layout = result.state;
        }
    }
    let mut mint = IdMinter::new(minted);
    if let Ok(ops) = dock::plan_settle(&layout, &mut mint, None) {
        if let Ok(restored) = dock::replay(&layout, &ops) {
            layout = restored;
        }
    }
    if matches!(layout.nodes.get(&layout.root_id), Some(LayoutNode::Pane(root)) if root.tabs.is_empty())
    {
        layout.expanded = false;
        layout.mode = DockMode::Push;
    }
    layout
}

fn storage_key(session_id: &str) -> String {
    format!("{SIDEBAR_PERSISTENCE}.{session_id}")
}

/// Restore one validated session layout with a fresh in-window undo history.
pub fn read_sidebar_layout(
    storage: &dyn KeyValueStorage,
    session_id: &str,
) -> Option<SurfaceState> {
    let raw = storage.get(&storage_key(session_id))?;
    let parsed = serde_json::from_str::<Value>(&raw).ok()?;
    let saved = parsed.get("bySession")?.get(session_id)?.clone();
    let minted = saved.get("minted")?.as_u64()?;
    let layout = decode_layout(saved.get("layout")?, minted)?;
    if !validate_references(&layout, minted) {
        clear_sidebar_layout(storage, session_id);
        return None;
    }
    Some(SurfaceState {
        layout: restored_layout(layout, minted),
        minted,
        history: History::default(),
    })
}

/// Persist current layout and identity allocation without retaining undo entries.
pub fn write_sidebar_layout(
    storage: &dyn KeyValueStorage,
    session_id: &str,
    surface: &SurfaceState,
) {
    let saved = json!({"bySession": {session_id: {"layout": encode_layout(&surface.layout), "minted": surface.minted}}});
    storage.set(&storage_key(session_id), &saved.to_string());
}

/// Remove only one session's persisted layout.
pub fn clear_sidebar_layout(storage: &dyn KeyValueStorage, session_id: &str) {
    storage.remove(&storage_key(session_id));
}

/// Discover session keys under the persistence namespace.
pub fn persisted_sessions(storage: &dyn KeyValueStorage) -> Vec<String> {
    let prefix = format!("{SIDEBAR_PERSISTENCE}.");
    storage
        .keys()
        .into_iter()
        .filter_map(|key| key.strip_prefix(&prefix).map(str::to_owned))
        .collect()
}

/// Create a scoped store, restore its one session surface, and persist every
/// later committed replacement. The returned store owns the subscription hook.
pub fn create_scoped_sidebar_right_store(
    seed: std::rc::Rc<dyn Fn() -> super::contract::SidebarRightSeed>,
    session_id: &str,
    storage: std::rc::Rc<dyn KeyValueStorage>,
) -> super::stores::SidebarRightStore {
    let mut store = super::stores::create_sidebar_right_store(seed);
    if let Some(surface) = read_sidebar_layout(storage.as_ref(), session_id) {
        let mut state = store.snapshot().clone();
        state.by_session.insert(session_id.into(), surface);
        store.set_state(state);
    }
    store.attach_persistence(session_id, storage);
    store
}

/// Persist one scoped surface after a committed mutation. Store integrations
/// call this because a subscription cannot borrow the store that is publishing.
pub fn persist_scoped(
    storage: &dyn KeyValueStorage,
    session_id: &str,
    store: &super::stores::SidebarRightStore,
) {
    if let Some(surface) = store.surface(session_id) {
        write_sidebar_layout(storage, session_id, surface);
    }
}

// The Arc keeps one adapter shareable by scoped store facades.
pub type SharedStorage = Arc<dyn KeyValueStorage + Send + Sync>;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u161b::stores::create_surface;

    #[test]
    fn round_trips_current_layout_without_history() {
        let storage = MemoryKeyValueStorage::default();
        let surface = create_surface();
        write_sidebar_layout(&storage, "s-one", &surface);
        let restored = read_sidebar_layout(&storage, "s-one").unwrap();
        assert_eq!(restored.layout, surface.layout);
        assert_eq!(restored.minted, surface.minted);
        assert!(restored.history.entries.is_empty());
    }
}
