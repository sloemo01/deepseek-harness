//! PTC dispatch pairing and recursive Tool-call projection
//! (`client/model/tool-call-tree.ts`).

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

use dsh_prelude::serde_json::Value;

use crate::units::u115a::model::{
    ContentBlock, StartedToolCall, ToolArgs, ToolCallBlock, ToolCallHead, ToolCallSummary,
    ToolResultNode,
};
use crate::units::u115c::events::SessionEvent;

/// Fixed wire-safety ceiling for every recursive Tool call consumer.
pub const MAX_TOOL_CALL_TREE_DEPTH: u32 = 256;

fn json_id(value: Option<&Value>) -> String {
    value
        .and_then(Value::as_str)
        .map(str::to_owned)
        .or_else(|| value.map(|value| value.to_string()))
        .unwrap_or_default()
}

fn json_string(value: Option<&Value>) -> String {
    value.unwrap_or(&Value::Null).to_string()
}

fn content_blocks(value: Option<&Value>) -> Vec<ContentBlock> {
    value
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|block| {
            dsh_prelude::serde_json::from_value::<ContentBlock>(block.clone())
                .unwrap_or_else(|_| ContentBlock::Other(block.clone()))
        })
        .collect()
}

fn block_call_id(block: &ToolCallBlock) -> &str {
    match block {
        ToolCallBlock::Preparing(call) => &call.head.call_id,
        ToolCallBlock::Start(call) => &call.head.call_id,
        ToolCallBlock::Result(result) => &result.call_id,
    }
}

fn sub_calls(block: &ToolCallBlock) -> &[ToolCallBlock] {
    match block {
        ToolCallBlock::Preparing(call) => &call.head.sub_calls,
        ToolCallBlock::Start(call) => &call.head.sub_calls,
        ToolCallBlock::Result(result) => &result.sub_calls,
    }
}

fn with_sub_calls(block: &ToolCallBlock, children: Vec<ToolCallBlock>) -> ToolCallBlock {
    let mut next = block.clone();
    match &mut next {
        ToolCallBlock::Preparing(call) => call.head.sub_calls = children,
        ToolCallBlock::Start(call) => call.head.sub_calls = children,
        ToolCallBlock::Result(result) => result.sub_calls = children,
    }
    next
}

fn args_of(block: &ToolCallBlock) -> ToolArgs {
    match block {
        ToolCallBlock::Preparing(call) => call.head.args.clone(),
        ToolCallBlock::Start(call) => call.head.args.clone(),
        ToolCallBlock::Result(result) => result.args.clone(),
    }
}

fn call_time(block: &ToolCallBlock) -> u64 {
    match block {
        ToolCallBlock::Preparing(call) => call.head.time,
        ToolCallBlock::Start(call) => call.head.time,
        ToolCallBlock::Result(result) => result.time,
    }
}

fn started_call(event: &SessionEvent) -> ToolCallBlock {
    let data = &event.data;
    let args_raw = json_string(data.get("arguments"));
    ToolCallBlock::Start(StartedToolCall {
        head: ToolCallHead {
            call_id: json_id(data.get("subCallId")),
            parent_call_id: data
                .get("parentCallId")
                .and_then(Value::as_str)
                .map(str::to_owned),
            name: data
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            turn: 0,
            step: 0,
            time: event.time,
            sub_calls: Vec::new(),
            args: ToolArgs::sealed(args_raw.clone()),
        },
        args_raw,
    })
}

fn settled_call(event: &SessionEvent, started: Option<&ToolCallBlock>) -> ToolCallBlock {
    let data = &event.data;
    let args_raw = json_string(data.get("arguments"));
    let name = data
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let args = match started {
        Some(ToolCallBlock::Preparing(_) | ToolCallBlock::Start(_)) => {
            started.map_or_else(|| ToolArgs::sealed(args_raw.clone()), args_of)
        }
        _ => ToolArgs::sealed(args_raw.clone()),
    };
    ToolCallBlock::Result(ToolResultNode {
        seq: event.seq,
        time: event.time,
        call_id: json_id(data.get("subCallId")),
        parent_call_id: data
            .get("parentCallId")
            .and_then(Value::as_str)
            .map(str::to_owned),
        name: name.clone(),
        args,
        call: Some(ToolCallSummary { name, args_raw }),
        call_time: started.map(call_time),
        content: content_blocks(data.get("content")),
        is_error: data
            .get("isError")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        error: None,
        meta: None,
        sub_calls: Vec::new(),
    })
}

fn same_blocks(left: &[ToolCallBlock], right: &[ToolCallBlock]) -> bool {
    left.len() == right.len() && left.iter().zip(right).all(|(left, right)| left == right)
}

#[derive(Clone)]
struct ProjectedBlock {
    source: ToolCallBlock,
    children: Vec<ToolCallBlock>,
    value: ToolCallBlock,
}

struct ProjectionCache {
    source: Arc<[ToolCallBlock]>,
    revision: u64,
    value: Arc<[ToolCallBlock]>,
}

/// Owns PTC dispatch pairing and projects its private parent index into the
/// recursive Tool-call contract exposed by conversation snapshots.
///
/// Rust callers pass `Arc<[ToolCallBlock]>`; unchanged projections return the
/// same `Arc`, which is the native equivalent of the TypeScript array-identity
/// cache. Integration adapters extract root blocks from legacy conversation nodes.
#[derive(Default)]
pub struct ToolCallTree {
    children_by_parent: HashMap<String, Vec<ToolCallBlock>>,
    depth_by_call: HashMap<String, u32>,
    projected_by_call: HashMap<String, ProjectedBlock>,
    revision: u64,
    nodes_cache: Option<ProjectionCache>,
    running_cache: Option<ProjectionCache>,
}

impl ToolCallTree {
    pub fn new() -> Self {
        Self::default()
    }

    /// Forget all event-derived child calls before replaying a new window.
    pub fn reset(&mut self) {
        self.children_by_parent.clear();
        self.depth_by_call.clear();
        self.projected_by_call.clear();
        self.revision += 1;
    }

    /// Fold one event when it belongs to the PTC dispatch lifecycle.
    /// Returns whether the event was consumed as a child-call lifecycle event.
    pub fn apply(&mut self, event: &SessionEvent) -> bool {
        if event.event_type == "tool/ptc-dispatch-start" {
            let data = &event.data;
            let parent = json_id(data.get("parentCallId"));
            let sub = json_id(data.get("subCallId"));
            if !self.accept_edge(&parent, &sub) {
                return true;
            }
            let running = started_call(event);
            self.children_by_parent
                .entry(parent)
                .or_default()
                .push(running);
            self.revision += 1;
            return true;
        }
        if event.event_type != "tool/ptc-dispatch" {
            return false;
        }
        let data = &event.data;
        let parent = json_id(data.get("parentCallId"));
        let sub = json_id(data.get("subCallId"));
        let siblings = self
            .children_by_parent
            .get(&parent)
            .cloned()
            .unwrap_or_default();
        let at = siblings
            .iter()
            .position(|child| block_call_id(child) == sub);
        if at.is_none() && !self.accept_edge(&parent, &sub) {
            return true;
        }
        let started = at.and_then(|index| siblings.get(index));
        let settled = settled_call(event, started);
        let next = match at {
            None => siblings
                .iter()
                .cloned()
                .chain(std::iter::once(settled))
                .collect(),
            Some(index) => siblings
                .iter()
                .enumerate()
                .map(|(candidate, child)| {
                    if candidate == index {
                        settled.clone()
                    } else {
                        child.clone()
                    }
                })
                .collect(),
        };
        self.children_by_parent.insert(parent, next);
        self.revision += 1;
        true
    }

    /// Attach recursively projected children to all settled roots in a node list.
    pub fn project_nodes(&mut self, nodes: &Arc<[ToolCallBlock]>) -> Arc<[ToolCallBlock]> {
        if self.nodes_cache.as_ref().is_some_and(|cache| {
            Arc::ptr_eq(&cache.source, nodes) && cache.revision == self.revision
        }) {
            return Arc::clone(&self.nodes_cache.as_ref().expect("cache checked").value);
        }
        let projected: Vec<ToolCallBlock> =
            nodes.iter().map(|node| self.project_block(node)).collect();
        let value = if same_blocks(nodes, &projected) {
            Arc::clone(nodes)
        } else {
            Arc::from(projected)
        };
        self.nodes_cache = Some(ProjectionCache {
            source: Arc::clone(nodes),
            revision: self.revision,
            value: Arc::clone(&value),
        });
        value
    }

    /// Attach recursively projected children to all running root calls.
    pub fn project_running_calls(&mut self, calls: &Arc<[ToolCallBlock]>) -> Arc<[ToolCallBlock]> {
        if self.running_cache.as_ref().is_some_and(|cache| {
            Arc::ptr_eq(&cache.source, calls) && cache.revision == self.revision
        }) {
            return Arc::clone(&self.running_cache.as_ref().expect("cache checked").value);
        }
        let projected: Vec<ToolCallBlock> =
            calls.iter().map(|call| self.project_block(call)).collect();
        let value = if same_blocks(calls, &projected) {
            Arc::clone(calls)
        } else {
            Arc::from(projected)
        };
        self.running_cache = Some(ProjectionCache {
            source: Arc::clone(calls),
            revision: self.revision,
            value: Arc::clone(&value),
        });
        value
    }

    fn project_block(&mut self, block: &ToolCallBlock) -> ToolCallBlock {
        let id = block_call_id(block).to_owned();
        let children = self
            .children_by_parent
            .get(&id)
            .cloned()
            .unwrap_or_else(|| sub_calls(block).to_vec());
        let projected_children: Vec<ToolCallBlock> = children
            .iter()
            .map(|child| self.project_block(child))
            .collect();
        let child_value = if same_blocks(&children, &projected_children) {
            children
        } else {
            projected_children
        };
        if let Some(cached) = self.projected_by_call.get(&id)
            && cached.source == *block
            && same_blocks(&cached.children, &child_value)
        {
            return cached.value.clone();
        }
        let value = if same_blocks(sub_calls(block), &child_value) {
            block.clone()
        } else {
            with_sub_calls(block, child_value.clone())
        };
        self.projected_by_call.insert(
            id,
            ProjectedBlock {
                source: block.clone(),
                children: child_value,
                value: value.clone(),
            },
        );
        value
    }

    /// Accept an edge only when recursive consumers can traverse it safely.
    fn accept_edge(&mut self, parent_call_id: &str, sub_call_id: &str) -> bool {
        if self.would_create_cycle(parent_call_id, sub_call_id) {
            return false;
        }
        let mut pending = VecDeque::from([(
            sub_call_id.to_owned(),
            self.depth_by_call.get(parent_call_id).copied().unwrap_or(1) + 1,
        )]);
        let mut updates = HashMap::<String, u32>::new();
        while let Some((candidate, depth)) = pending.pop_front() {
            let known_depth = updates
                .get(&candidate)
                .copied()
                .or_else(|| self.depth_by_call.get(&candidate).copied())
                .unwrap_or(1);
            if depth <= known_depth {
                continue;
            }
            if depth > MAX_TOOL_CALL_TREE_DEPTH {
                return false;
            }
            updates.insert(candidate.clone(), depth);
            for child in self
                .children_by_parent
                .get(&candidate)
                .into_iter()
                .flatten()
            {
                pending.push_back((block_call_id(child).to_owned(), depth + 1));
            }
        }
        for (call_id, depth) in updates {
            self.depth_by_call.insert(call_id, depth);
        }
        true
    }

    fn would_create_cycle(&self, parent_call_id: &str, sub_call_id: &str) -> bool {
        if parent_call_id == sub_call_id {
            return true;
        }
        let mut pending = VecDeque::from([sub_call_id.to_owned()]);
        let mut visited = HashSet::from([sub_call_id.to_owned()]);
        while let Some(call_id) = pending.pop_front() {
            for child in self.children_by_parent.get(&call_id).into_iter().flatten() {
                let child_id = block_call_id(child);
                if child_id == parent_call_id {
                    return true;
                }
                if visited.insert(child_id.to_owned()) {
                    pending.push_back(child_id.to_owned());
                }
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    fn at(seq: u64, kind: &str, data: Value) -> SessionEvent {
        SessionEvent::new(kind, seq, 1_700_000_000_000 + seq, data)
    }

    fn start(seq: u64, parent: &str, sub: &str) -> SessionEvent {
        at(
            seq,
            "tool/ptc-dispatch-start",
            json!({"parentCallId":parent,"subCallId":sub,"name":"run_code","arguments":{}}),
        )
    }

    fn settle(seq: u64, parent: &str, sub: &str) -> SessionEvent {
        at(
            seq,
            "tool/ptc-dispatch",
            json!({"parentCallId":parent,"subCallId":sub,"name":"run_code","arguments":{},"isError":false,"content":[]}),
        )
    }

    fn root(call_id: &str) -> ToolCallBlock {
        ToolCallBlock::Start(StartedToolCall {
            head: ToolCallHead {
                call_id: call_id.into(),
                parent_call_id: None,
                name: "run_code".into(),
                turn: 1,
                step: 1,
                time: 1_700_000_000_000,
                sub_calls: vec![],
                args: ToolArgs::sealed("{}"),
            },
            args_raw: "{}".into(),
        })
    }

    #[test]
    fn rejects_self_parenting_edges() {
        let mut tree = ToolCallTree::new();
        let roots: Arc<[ToolCallBlock]> = Arc::from(vec![root("root")]);
        assert!(tree.apply(&start(0, "root", "root")));
        let projected = tree.project_running_calls(&roots);
        assert!(Arc::ptr_eq(&projected, &roots));
        assert!(sub_calls(&projected[0]).is_empty());
    }

    #[test]
    fn rejects_edges_that_would_close_cycles() {
        let mut tree = ToolCallTree::new();
        tree.apply(&start(0, "a", "b"));
        tree.apply(&start(1, "b", "c"));
        assert!(tree.apply(&settle(2, "c", "a")));
        let roots: Arc<[ToolCallBlock]> = Arc::from(vec![root("a")]);
        let projected = tree.project_running_calls(&roots);
        assert_eq!(block_call_id(&sub_calls(&projected[0])[0]), "b");
        assert_eq!(
            block_call_id(&sub_calls(&sub_calls(&projected[0])[0])[0]),
            "c"
        );
    }

    #[test]
    fn rejects_edges_beyond_depth_limit() {
        let mut tree = ToolCallTree::new();
        for depth in 1..MAX_TOOL_CALL_TREE_DEPTH as u64 {
            tree.apply(&start(
                depth,
                &format!("call-{}", depth - 1),
                &format!("call-{depth}"),
            ));
        }
        assert!(tree.apply(&start(
            MAX_TOOL_CALL_TREE_DEPTH as u64,
            &format!("call-{}", MAX_TOOL_CALL_TREE_DEPTH - 1),
            &format!("call-{}", MAX_TOOL_CALL_TREE_DEPTH),
        )));
        let roots: Arc<[ToolCallBlock]> = Arc::from(vec![root("call-0")]);
        let projected = tree.project_running_calls(&roots);
        let mut current = &projected[0];
        let mut depth = 1_u32;
        while !sub_calls(current).is_empty() {
            current = &sub_calls(current)[0];
            depth += 1;
        }
        assert_eq!(depth, MAX_TOOL_CALL_TREE_DEPTH);
        assert_eq!(
            block_call_id(current),
            format!("call-{}", MAX_TOOL_CALL_TREE_DEPTH - 1)
        );
    }
}
