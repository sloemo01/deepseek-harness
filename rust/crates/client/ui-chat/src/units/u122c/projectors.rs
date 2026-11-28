//! Message-decoration projectors: recall reference labels and skill names.
//!
//! Exact port of `ReferenceLabelProjector`, `SkillNameProjector`, and their
//! helpers (`referenceMessageSeq`, `followingRecall`, `withReferenceLabels`,
//! `withSkillNames`, `slashEntryOf`, `sameSlashEntry`) from
//! `chat-snapshot-builder.ts`.

use std::collections::{BTreeMap, BTreeSet};

use dsh_prelude::serde_json::Value;

use super::model::{
    ChatConversationViewNode, data_f64, session_recall_labels, skill_invocation_name,
};
use super::store::NodeLookup;

fn same_strings(left: &[String], right: &[String]) -> bool {
    left == right
}

/// `referenceMessageSeq`: the durable seq of a direct message node.
fn reference_message_seq(node: &ChatConversationViewNode) -> Option<f64> {
    if node.kind == "user" || node.kind == "steering" {
        data_f64(&node.data, "seq")
    } else {
        None
    }
}

/// `followingRecall`: the recall event immediately following a direct message.
fn following_recall(node: &ChatConversationViewNode) -> Option<(f64, Vec<String>)> {
    if node.kind != "context" {
        return None;
    }
    let seq = data_f64(&node.data, "seq")?;
    let labels = session_recall_labels(node.data.get("source").unwrap_or(&Value::Null));
    Some((seq - 1.0, labels))
}

fn read_labels(data: &Value, key: &str) -> (Vec<String>, bool) {
    let present = data
        .as_object()
        .is_some_and(|object| object.contains_key(key));
    let labels = data
        .get(key)
        .and_then(Value::as_array)
        .map(|array| {
            array
                .iter()
                .filter_map(|value| value.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    (labels, present)
}

/// `withReferenceLabels`: attach or detach `referenceLabels` on direct messages.
fn with_reference_labels(
    node: &ChatConversationViewNode,
    labels: &[String],
) -> ChatConversationViewNode {
    if node.kind != "user" && node.kind != "steering" {
        return node.clone();
    }
    let (current, has_labels) = read_labels(&node.data, "referenceLabels");
    if same_strings(&current, labels) && has_labels == !labels.is_empty() {
        return node.clone();
    }
    let mut data = node.data.clone();
    if let Some(object) = data.as_object_mut() {
        if labels.is_empty() {
            object.remove("referenceLabels");
        } else {
            object.insert(
                "referenceLabels".to_string(),
                Value::Array(
                    labels
                        .iter()
                        .map(|label| Value::String(label.clone()))
                        .collect(),
                ),
            );
        }
    }
    let mut next = node.clone();
    next.data = data;
    next
}

/// `withSkillNames`: attach or detach `skillNames` on direct messages.
fn with_skill_names(node: &ChatConversationViewNode, names: &[String]) -> ChatConversationViewNode {
    if node.kind != "user" && node.kind != "steering" {
        return node.clone();
    }
    let (current, has_names) = read_labels(&node.data, "skillNames");
    if same_strings(&current, names) && has_names == !names.is_empty() {
        return node.clone();
    }
    let mut data = node.data.clone();
    if let Some(object) = data.as_object_mut() {
        if names.is_empty() {
            object.remove("skillNames");
        } else {
            object.insert(
                "skillNames".to_string(),
                Value::Array(
                    names
                        .iter()
                        .map(|name| Value::String(name.clone()))
                        .collect(),
                ),
            );
        }
    }
    let mut next = node.clone();
    next.data = data;
    next
}

/// Associates a direct message with the sourced recall event that immediately
/// follows it (`ReferenceLabelProjector`).
#[derive(Default)]
pub struct ReferenceLabelProjector {
    messages_by_seq: BTreeMap<ordered_float::OrdF64, String>,
    labels_by_message_seq: BTreeMap<ordered_float::OrdF64, Vec<String>>,
}

mod ordered_float {
    /// f64 map key with total ordering; seqs are finite in practice.
    #[derive(Clone, Copy, PartialEq, PartialOrd)]
    pub struct OrdF64(pub f64);
    impl Eq for OrdF64 {}
    impl Ord for OrdF64 {
        fn cmp(&self, other: &Self) -> std::cmp::Ordering {
            self.0
                .partial_cmp(&other.0)
                .unwrap_or(std::cmp::Ordering::Equal)
        }
    }
}

use ordered_float::OrdF64;

impl ReferenceLabelProjector {
    pub fn new() -> Self {
        Self::default()
    }

    /// Rebuild the association from a whole Node set (`replace`).
    pub fn replace(&mut self, nodes: &[ChatConversationViewNode]) -> Vec<ChatConversationViewNode> {
        self.messages_by_seq.clear();
        self.labels_by_message_seq.clear();
        for node in nodes {
            if let Some(message_seq) = reference_message_seq(node) {
                self.messages_by_seq
                    .insert(OrdF64(message_seq), node.key.clone());
            }
            if let Some((message_seq, labels)) = following_recall(node) {
                if !labels.is_empty() {
                    self.labels_by_message_seq
                        .insert(OrdF64(message_seq), labels);
                }
            }
        }
        nodes
            .iter()
            .map(|node| match reference_message_seq(node) {
                None => node.clone(),
                Some(message_seq) => {
                    let labels = self
                        .labels_by_message_seq
                        .get(&OrdF64(message_seq))
                        .cloned()
                        .unwrap_or_default();
                    with_reference_labels(node, &labels)
                }
            })
            .collect()
    }

    /// Fold one incremental upsert set (`apply`).
    pub fn apply(
        &mut self,
        upserts: &[ChatConversationViewNode],
        store: &impl NodeLookup,
    ) -> Vec<ChatConversationViewNode> {
        let mut by_key: BTreeMap<String, ChatConversationViewNode> = upserts
            .iter()
            .map(|node| (node.key.clone(), node.clone()))
            .collect();
        let mut affected: BTreeSet<OrdF64> = BTreeSet::new();
        for node in upserts {
            if let Some(message_seq) = reference_message_seq(node) {
                self.messages_by_seq
                    .insert(OrdF64(message_seq), node.key.clone());
                affected.insert(OrdF64(message_seq));
            }
            let Some((message_seq, labels)) = following_recall(node) else {
                continue;
            };
            if labels.is_empty() {
                self.labels_by_message_seq.remove(&OrdF64(message_seq));
            } else {
                let current = self.labels_by_message_seq.get(&OrdF64(message_seq));
                let keep = current.is_some_and(|current| same_strings(current, &labels));
                if !keep {
                    self.labels_by_message_seq
                        .insert(OrdF64(message_seq), labels);
                }
            }
            affected.insert(OrdF64(message_seq));
        }
        for message_seq in affected {
            let Some(key) = self.messages_by_seq.get(&message_seq).cloned() else {
                continue;
            };
            let node = by_key
                .get(&key)
                .cloned()
                .or_else(|| store.get(&key).cloned());
            let Some(node) = node else { continue };
            let labels = self
                .labels_by_message_seq
                .get(&message_seq)
                .cloned()
                .unwrap_or_default();
            by_key.insert(key, with_reference_labels(&node, &labels));
        }
        by_key.into_values().collect()
    }
}

/// What skill-name batches are made of; every other Node is transparent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlashEntryKind {
    Message,
    Skill,
    Boundary,
}

/// One indexed entry in `anchorSeq` order (`SlashEntry`).
#[derive(Clone, Debug, PartialEq)]
pub struct SlashEntry {
    pub key: String,
    pub seq: f64,
    pub kind: SlashEntryKind,
    /// The injected skill name of a `skill` entry.
    pub name: Option<String>,
}

/// Classify one Node for batching (`slashEntryOf`): a direct message, a
/// `skill-invocation` context, or a boundary of any other kind. A context that
/// injects no skill is transparent and yields None.
pub fn slash_entry_of(node: &ChatConversationViewNode) -> Option<SlashEntry> {
    if node.kind == "user" || node.kind == "steering" {
        return Some(SlashEntry {
            key: node.key.clone(),
            seq: node.anchor_seq,
            kind: SlashEntryKind::Message,
            name: None,
        });
    }
    if node.kind == "context" {
        let name = skill_invocation_name(node.data.get("source").unwrap_or(&Value::Null));
        return name.map(|name| SlashEntry {
            key: node.key.clone(),
            seq: node.anchor_seq,
            kind: SlashEntryKind::Skill,
            name: Some(name),
        });
    }
    Some(SlashEntry {
        key: node.key.clone(),
        seq: node.anchor_seq,
        kind: SlashEntryKind::Boundary,
        name: None,
    })
}

fn same_slash_entry(left: &SlashEntry, right: &SlashEntry) -> bool {
    left.seq == right.seq && left.kind == right.kind && left.name == right.name
}

/// Attaches each direct message's step-loaded skill names to its Node
/// (`SkillNameProjector`). See the oracle for the batching invariants.
#[derive(Default)]
pub struct SkillNameProjector {
    entries: BTreeMap<String, SlashEntry>,
    /// Every indexed entry in `anchorSeq` order.
    sorted: Vec<SlashEntry>,
}

impl SkillNameProjector {
    pub fn new() -> Self {
        Self::default()
    }

    /// Rebuild the index from a whole Node set and attach names (`replace`).
    pub fn replace(&mut self, nodes: &[ChatConversationViewNode]) -> Vec<ChatConversationViewNode> {
        self.entries.clear();
        self.sorted.clear();
        for node in nodes {
            let Some(entry) = slash_entry_of(node) else {
                continue;
            };
            self.entries.insert(entry.key.clone(), entry.clone());
            self.sorted.push(entry);
        }
        self.sorted.sort_by(|left, right| {
            left.seq
                .partial_cmp(&right.seq)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        let mut names: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut index = 0;
        while index < self.sorted.len() {
            if self.sorted[index].kind == SlashEntryKind::Boundary {
                index += 1;
                continue;
            }
            let end = self.run_end(index);
            self.assign_run(index, end, &mut names);
            index = end + 1;
        }
        nodes
            .iter()
            .map(|node| {
                let list = names.get(&node.key).cloned().unwrap_or_default();
                with_skill_names(node, &list)
            })
            .collect()
    }

    /// Fold one incremental upsert set: re-read only the batches around the
    /// Nodes whose classification changed (`apply`).
    pub fn apply(
        &mut self,
        upserts: &[ChatConversationViewNode],
        store: &impl NodeLookup,
    ) -> Vec<ChatConversationViewNode> {
        let mut dirty: Vec<f64> = Vec::new();
        for node in upserts {
            let next = slash_entry_of(node);
            if let Some(previous) = self.entries.get(&node.key).cloned() {
                if next
                    .as_ref()
                    .is_some_and(|next| same_slash_entry(&previous, next))
                {
                    // A rebuilt message Node carries Definition state only,
                    // never the names a previous apply attached: re-read its batch.
                    let entry = next.as_ref().expect("checked non-null");
                    if entry.kind == SlashEntryKind::Message {
                        dirty.push(entry.seq);
                    }
                    continue;
                }
                self.remove(&previous);
                dirty.push(previous.seq);
            }
            let Some(next) = next else { continue };
            dirty.push(next.seq);
            self.insert(next);
        }
        if dirty.is_empty() {
            return upserts.to_vec();
        }
        let mut names: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for seq in dirty {
            self.collect_around(seq, &mut names);
        }
        let mut by_key: BTreeMap<String, ChatConversationViewNode> = upserts
            .iter()
            .map(|node| (node.key.clone(), node.clone()))
            .collect();
        for (key, list) in names {
            let node = by_key
                .get(&key)
                .cloned()
                .or_else(|| store.get(&key).cloned());
            let Some(node) = node else { continue };
            let next = with_skill_names(&node, &list);
            if next != node || by_key.contains_key(&key) {
                by_key.insert(key, next);
            }
        }
        by_key.into_values().collect()
    }

    fn insert(&mut self, entry: SlashEntry) {
        let position = self.lower_bound(entry.seq);
        self.sorted.insert(position, entry.clone());
        self.entries.insert(entry.key.clone(), entry);
    }

    fn remove(&mut self, entry: &SlashEntry) {
        if let Some(position) = self.sorted.iter().position(|candidate| candidate == entry) {
            self.sorted.remove(position);
        }
        self.entries.remove(&entry.key);
    }

    /// First index whose seq is at least `seq`.
    fn lower_bound(&self, seq: f64) -> usize {
        let mut low = 0;
        let mut high = self.sorted.len();
        while low < high {
            let middle = (low + high) / 2;
            if self.sorted[middle].seq < seq {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        low
    }

    /// Last index of the boundary-free run containing `index`.
    fn run_end(&self, index: usize) -> usize {
        let mut end = index;
        while end + 1 < self.sorted.len() && self.sorted[end + 1].kind != SlashEntryKind::Boundary {
            end += 1;
        }
        end
    }

    /// First index of the boundary-free run containing `index`.
    fn run_start(&self, index: usize) -> usize {
        let mut start = index;
        while start >= 1 && self.sorted[start - 1].kind != SlashEntryKind::Boundary {
            start -= 1;
        }
        start
    }

    /// Record the names every message of the run `[start, end]` carries.
    fn assign_run(&self, start: usize, end: usize, names: &mut BTreeMap<String, Vec<String>>) {
        let mut list: Vec<String> = Vec::new();
        for entry in &self.sorted[start..=end] {
            if entry.kind == SlashEntryKind::Skill {
                if let Some(name) = &entry.name {
                    if !list.contains(name) {
                        list.push(name.clone());
                    }
                }
            }
        }
        for entry in &self.sorted[start..=end] {
            if entry.kind == SlashEntryKind::Message {
                names.insert(entry.key.clone(), list.clone());
            }
        }
    }

    /// Re-read the run(s) around one changed seq (`collectAround`).
    fn collect_around(&self, seq: f64, names: &mut BTreeMap<String, Vec<String>>) {
        let at = self.lower_bound(seq);
        let here = self.sorted.get(at);
        if here.is_some_and(|here| here.seq == seq && here.kind != SlashEntryKind::Boundary) {
            self.assign_run(self.run_start(at), self.run_end(at), names);
            return;
        }
        if at >= 1 && self.sorted[at - 1].kind != SlashEntryKind::Boundary {
            self.assign_run(self.run_start(at - 1), at - 1, names);
        }
        let right = if here.is_some_and(|here| here.seq == seq) {
            at + 1
        } else {
            at
        };
        if right < self.sorted.len() && self.sorted[right].kind != SlashEntryKind::Boundary {
            self.assign_run(right, self.run_end(right), names);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u122c::model::{ChatLocation, ChatVisibility};
    use dsh_prelude::serde_json::json;

    fn node(key: &str, kind: &str, anchor: f64, data: Value) -> ChatConversationViewNode {
        ChatConversationViewNode {
            key: key.into(),
            kind: kind.into(),
            id: key.into(),
            anchor_seq: anchor,
            location: ChatLocation::Unresolved,
            visibility: ChatVisibility::Visible,
            group_tree: None,
            data,
        }
    }

    #[test]
    fn skill_names_attach_to_batch_messages() {
        let message = node("m1", "user", 1.0, json!({"seq": 1}));
        let skill = node(
            "s1",
            "context",
            2.0,
            json!({"seq": 2, "source": {"kind": "skill-invocation", "name": "review"}}),
        );
        let boundary = node("b1", "assistant-step", 3.0, json!({}));
        let mut projector = SkillNameProjector::new();
        let out = projector.replace(&[boundary.clone(), skill.clone(), message.clone()]);
        let message_out = out.iter().find(|node| node.key == "m1").expect("message");
        assert_eq!(
            message_out
                .data
                .get("skillNames")
                .and_then(Value::as_array)
                .map(Vec::len),
            Some(1)
        );
        assert_eq!(message_out.data["skillNames"][0], json!("review"));
        // The boundary is untouched and the skill entry itself gets no names.
        let boundary_out = out.iter().find(|node| node.key == "b1").expect("boundary");
        assert!(boundary_out.data.get("skillNames").is_none());
    }

    #[test]
    fn reference_labels_follow_messages() {
        let message = node("m1", "user", 1.0, json!({"seq": 5}));
        let recall = node(
            "c1",
            "context",
            2.0,
            json!({"seq": 6, "source": {"kind": "session-reference", "references": [{"label": "old"}]}}),
        );
        let mut projector = ReferenceLabelProjector::new();
        let out = projector.replace(&[recall.clone(), message.clone()]);
        let message_out = out.iter().find(|node| node.key == "m1").expect("message");
        assert_eq!(message_out.data["referenceLabels"][0], json!("old"));
    }
}
