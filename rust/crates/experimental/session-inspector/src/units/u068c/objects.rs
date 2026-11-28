//! Weak runtime-identity index for materialized Nodes, Groups, locations, and Data readers.

use std::collections::HashMap;
use std::sync::{Arc, Weak};

use super::chat_types::{
    ChatNode, ConversationBindingFacade, ConversationSnapshot, DataObject, GroupSnapshot,
    LocationDataStore, NodeReference, ObjectHandle, StepLocation, TurnLocation,
};
use super::reveal_target::InspectorChatTarget;

/// Latest runtime value returned through a named object reference.
#[derive(Clone, Debug)]
pub enum InspectableValue {
    Node(Arc<ChatNode>),
    Data(DataObject),
    Group(Arc<GroupSnapshot>),
    NodeReference(Arc<NodeReference>),
    Turn(Arc<TurnLocation>),
    Step(Arc<StepLocation>),
    LocationData(Arc<LocationDataStore>),
}

/// A named object whose current value can be inspected independently.
pub struct InspectorObjectReference {
    pub id: String,
    pub kind: &'static str,
    pub identity: String,
    pub target: InspectorChatTarget,
    pub row_key: Option<String>,
    read: Arc<dyn Fn() -> Option<InspectableValue> + Send + Sync>,
}

impl Clone for InspectorObjectReference {
    fn clone(&self) -> Self {
        Self {
            id: self.id.clone(),
            kind: self.kind,
            identity: self.identity.clone(),
            target: self.target.clone(),
            row_key: self.row_key.clone(),
            read: self.read.clone(),
        }
    }
}

impl InspectorObjectReference {
    pub fn read(&self) -> Option<InspectableValue> {
        (self.read)()
    }

    pub fn with_row_key(&self, row_key: Option<String>) -> Self {
        let mut reference = self.clone();
        reference.row_key = row_key;
        reference
    }

    pub fn with_target_and_row_key(&self, target: InspectorChatTarget, row_key: String) -> Self {
        let mut reference = self.clone();
        reference.target = target;
        reference.row_key = Some(row_key);
        reference
    }
}

struct Registration {
    token: Weak<()>,
    reference: InspectorObjectReference,
}

/// Indexes each immutable publication once without retaining its objects or node arrays.
pub struct ChatObjectIndex {
    binding: Arc<dyn ConversationBindingFacade>,
    identities: HashMap<usize, Registration>,
}

impl ChatObjectIndex {
    pub fn new(binding: Arc<dyn ConversationBindingFacade>) -> Self {
        Self {
            binding,
            identities: HashMap::new(),
        }
    }

    /// Resolve an original object without retaining replaced publications.
    pub fn reference(&mut self, value: &ObjectHandle) -> Option<InspectorObjectReference> {
        self.refresh();
        let registration = self.identities.get(&value.id())?;
        if !value.matches_weak(&registration.token) {
            return None;
        }
        Some(registration.reference.clone())
    }

    fn register(&mut self, handle: &ObjectHandle, reference: InspectorObjectReference) {
        self.identities
            .entry(handle.id())
            .or_insert_with(|| Registration {
                token: handle.weak(),
                reference,
            });
    }

    fn snapshot(&self) -> ConversationSnapshot {
        self.binding.snapshot()
    }

    fn register_location(
        &mut self,
        turn: &Arc<TurnLocation>,
        step: Option<&Arc<StepLocation>>,
        chat_turn_keys: Vec<String>,
        chat_step_keys: Vec<String>,
    ) {
        let turn_number = turn.turn;
        let binding = self.binding.clone();
        let (identity, kind, first_node) = if let Some(step) = step {
            (
                format!("{turn_number}/{}", step.step),
                "step",
                chat_step_keys.first().cloned(),
            )
        } else {
            (
                turn_number.to_string(),
                "turn",
                chat_turn_keys.first().cloned(),
            )
        };
        let target = InspectorChatTarget {
            turn: Some(turn_number),
            node_key: first_node,
            ..InspectorChatTarget::default()
        };
        let object = step.map_or_else(|| turn.object.clone(), |step| step.object.clone());
        let read_step_number = step.map(|step| step.step);
        self.register(
            &object,
            InspectorObjectReference {
                id: format!("{kind}:{identity}"),
                kind,
                identity: identity.clone(),
                target: target.clone(),
                row_key: None,
                read: Arc::new(move || {
                    let snapshot = binding.snapshot();
                    let chat = snapshot.chat?;
                    if let Some(step_number) = read_step_number {
                        chat.timeline
                            .turns
                            .get(&turn_number)
                            .and_then(|turn| {
                                turn.steps
                                    .iter()
                                    .find(|candidate| candidate.step == step_number)
                            })
                            .cloned()
                            .map(InspectableValue::Step)
                    } else {
                        chat.timeline
                            .turns
                            .get(&turn_number)
                            .cloned()
                            .map(InspectableValue::Turn)
                    }
                }),
            },
        );

        let store = step.map_or_else(|| turn.data.clone(), |step| step.data.clone());
        let data_object = store.object.clone();
        let data_kind = if step.is_some() {
            "stepData"
        } else {
            "turnData"
        };
        let binding = self.binding.clone();
        let read_step_number = step.map(|step| step.step);
        self.register(
            &data_object,
            InspectorObjectReference {
                id: format!("{data_kind}:{identity}"),
                kind: data_kind,
                identity,
                target,
                row_key: None,
                read: Arc::new(move || {
                    let snapshot = binding.snapshot();
                    let chat = snapshot.chat?;
                    let turn = chat.timeline.turns.get(&turn_number)?;
                    let location_data = if let Some(step_number) = read_step_number {
                        turn.steps
                            .iter()
                            .find(|candidate| candidate.step == step_number)
                            .map(|step| step.data.clone())
                    } else {
                        Some(turn.data.clone())
                    }?;
                    Some(InspectableValue::LocationData(location_data))
                }),
            },
        );
    }

    /// Index the currently loaded publication. Replaced immutable objects already
    /// indexed remain resolvable by their original handles, exactly as a WeakMap.
    pub fn refresh(&mut self) {
        self.identities
            .retain(|_, registration| registration.token.upgrade().is_some());
        let snapshot = self.snapshot();
        let Some(chat) = snapshot.chat.clone() else {
            return;
        };
        for node in chat.nodes.values() {
            let turn = node.location.coordinates().0;
            let target = InspectorChatTarget {
                node_key: Some(node.key.clone()),
                turn,
                ..InspectorChatTarget::default()
            };
            let key = node.key.clone();
            let binding = self.binding.clone();
            self.register(
                &node.object,
                InspectorObjectReference {
                    id: format!("node:{key}"),
                    kind: "node",
                    identity: key.clone(),
                    target: target.clone(),
                    row_key: None,
                    read: Arc::new(move || {
                        binding
                            .snapshot()
                            .chat
                            .and_then(|chat| chat.nodes.get(&key))
                            .map(InspectableValue::Node)
                    }),
                },
            );
            if let Some(data_handle) = &node.data.object {
                let key = node.key.clone();
                let binding = self.binding.clone();
                self.register(
                    data_handle,
                    InspectorObjectReference {
                        id: format!("node-data:{key}"),
                        kind: "nodeData",
                        identity: key.clone(),
                        target,
                        row_key: None,
                        read: Arc::new(move || {
                            binding
                                .snapshot()
                                .chat
                                .and_then(|chat| chat.nodes.get(&key))
                                .map(|node| InspectableValue::Data(node.data.clone()))
                        }),
                    },
                );
            }
        }
        for turn_number in chat.timeline.turn_order.clone() {
            let Some(turn) = chat.timeline.turns.get(&turn_number).cloned() else {
                continue;
            };
            let turn_keys = chat.turn_keys(turn_number);
            self.register_location(&turn, None, turn_keys, Vec::new());
            for step in &turn.steps {
                let step_keys = chat.step_keys(turn_number, step.step);
                self.register_location(&turn, Some(step), Vec::new(), step_keys);
            }
        }
        let Some(grouped) = snapshot.grouped else {
            return;
        };
        for entry in grouped.entries().iter() {
            let super::chat_types::RenderEntry::Group { key } = entry else {
                continue;
            };
            let Some(group) = grouped.group_source(key).get() else {
                continue;
            };
            let target = InspectorChatTarget {
                group_key: Some(key.clone()),
                ..InspectorChatTarget::default()
            };
            let binding = self.binding.clone();
            let group_key = key.clone();
            self.register(
                &group.object,
                InspectorObjectReference {
                    id: format!("group:{key}"),
                    kind: "group",
                    identity: key.clone(),
                    target: target.clone(),
                    row_key: None,
                    read: Arc::new(move || {
                        let snapshot = binding.snapshot();
                        snapshot
                            .grouped
                            .and_then(|grouped| grouped.group_source(&group_key).get())
                            .map(InspectableValue::Group)
                    }),
                },
            );
            if let Some(data_handle) = &group.data.object {
                let binding = self.binding.clone();
                let group_key = key.clone();
                self.register(
                    data_handle,
                    InspectorObjectReference {
                        id: format!("group-data:{key}"),
                        kind: "groupData",
                        identity: key.clone(),
                        target: target.clone(),
                        row_key: None,
                        read: Arc::new(move || {
                            let snapshot = binding.snapshot();
                            snapshot
                                .grouped
                                .and_then(|grouped| grouped.group_source(&group_key).get())
                                .map(|group| InspectableValue::Data(group.data.clone()))
                        }),
                    },
                );
            }
            for member in group.members.iter() {
                let target = InspectorChatTarget {
                    node_key: Some(member.key.clone()),
                    group_part: member.group_part.clone(),
                    ..InspectorChatTarget::default()
                };
                let binding = self.binding.clone();
                let node_key = member.key.clone();
                self.register(
                    &member.object,
                    InspectorObjectReference {
                        id: format!("node:{}", member.key),
                        kind: "node",
                        identity: member.key.clone(),
                        target,
                        row_key: None,
                        read: Arc::new(move || {
                            binding
                                .snapshot()
                                .chat
                                .and_then(|chat| chat.nodes.get(&node_key))
                                .map(InspectableValue::Node)
                        }),
                    },
                );
            }
        }
    }
}

/// Object-identity lookup for one inspected Session.
pub struct InspectorObjects {
    pub session_id: String,
    index: Arc<std::sync::Mutex<ChatObjectIndex>>,
    row_object: Arc<dyn Fn(&str) -> Option<(ObjectHandle, InspectorChatTarget)> + Send + Sync>,
    targets: Arc<dyn Fn() -> Vec<(String, InspectorChatTarget)> + Send + Sync>,
}

impl InspectorObjects {
    pub(crate) fn new(
        session_id: String,
        index: Arc<std::sync::Mutex<ChatObjectIndex>>,
        row_object: Arc<dyn Fn(&str) -> Option<(ObjectHandle, InspectorChatTarget)> + Send + Sync>,
        targets: Arc<dyn Fn() -> Vec<(String, InspectorChatTarget)> + Send + Sync>,
    ) -> Self {
        Self {
            session_id,
            index,
            row_object,
            targets,
        }
    }

    /// Resolve a runtime object and enrich it with the most specific current row.
    pub fn reference(&self, value: &ObjectHandle) -> Option<InspectorObjectReference> {
        let found = self
            .index
            .lock()
            .expect("chat object index poisoned")
            .reference(value)?;
        let row = (self.targets)().into_iter().find(|(_, target)| {
            if found.target.node_key.is_some() {
                target.node_key == found.target.node_key
                    && (found.target.group_part.is_none()
                        || target.group_part == found.target.group_part)
            } else {
                found.target.group_key.is_some() && target.group_key == found.target.group_key
            }
        });
        Some(found.with_row_key(row.map(|(key, _)| key)))
    }

    /// Resolve a table row to its exact object reference and Chat group part.
    pub fn row(&self, key: &str) -> Option<InspectorObjectReference> {
        let (object, target) = (self.row_object)(key)?;
        let found = self
            .index
            .lock()
            .expect("chat object index poisoned")
            .reference(&object)?;
        Some(found.with_target_and_row_key(target, key.to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u068c::chat_types::{
        ChatSnapshot, ChatTimeline, ChatVisibility, ConversationLocation, ConversationSnapshot,
    };
    use std::collections::BTreeMap;
    use std::sync::RwLock;

    struct Binding {
        snapshot: RwLock<ConversationSnapshot>,
    }
    impl ConversationBindingFacade for Binding {
        fn snapshot(&self) -> ConversationSnapshot {
            self.snapshot.read().expect("snapshot").clone()
        }
        fn activate(&self, _target: &str) {}
        fn subscribe_snapshot(
            &self,
            _listener: Box<dyn Fn() + Send + Sync>,
        ) -> Box<dyn Fn() + Send + Sync> {
            Box::new(|| {})
        }
    }

    fn node(key: &str, location: ConversationLocation) -> Arc<ChatNode> {
        Arc::new(ChatNode {
            object: ObjectHandle::new(),
            key: key.into(),
            kind: "test".into(),
            id: key.into(),
            target: "chat".into(),
            anchor_seq: 1,
            location,
            visibility: ChatVisibility::Visible,
            data: DataObject::object(serde_json::json!({"text": key})),
        })
    }

    #[test]
    fn indexes_nodes_locations_and_data_without_retaining_replacements() {
        let mut turn = TurnLocation::new(1);
        let step = StepLocation::new(1, 2);
        Arc::get_mut(&mut turn)
            .expect("unique turn")
            .steps
            .push(step.clone());
        let first = node(
            "first",
            ConversationLocation::Step {
                turn: turn.clone(),
                step: step.clone(),
            },
        );
        let store = crate::units::u068c::chat_types::ChatNodeStore::default();
        store.replace(vec![first.clone()]);
        let timeline = ChatTimeline {
            turn_order: vec![1],
            turns: BTreeMap::from([(1, turn.clone())]),
        };
        let binding = Arc::new(Binding {
            snapshot: RwLock::new(ConversationSnapshot {
                chat: Some(ChatSnapshot::new(
                    vec!["first".into()],
                    store.clone(),
                    timeline.clone(),
                )),
                grouped: None,
            }),
        });
        let mut index = ChatObjectIndex::new(binding.clone());
        let node_reference = index.reference(&first.object).expect("node reference");
        assert_eq!(node_reference.kind, "node");
        let data_reference = index
            .reference(first.data.object.as_ref().expect("data"))
            .expect("data reference");
        assert_eq!(data_reference.kind, "nodeData");
        assert_eq!(index.reference(&turn.object).expect("turn").kind, "turn");
        assert_eq!(index.reference(&step.object).expect("step").kind, "step");
        assert_eq!(
            index.reference(&turn.data.object).expect("turn data").kind,
            "turnData"
        );
        assert_eq!(
            index.reference(&step.data.object).expect("step data").kind,
            "stepData"
        );

        let replacement = node(
            "first",
            ConversationLocation::Step {
                turn: turn.clone(),
                step: step.clone(),
            },
        );
        store.replace(vec![replacement.clone()]);
        assert!(
            matches!(node_reference.read(), Some(InspectableValue::Node(node)) if node.object.same(&replacement.object))
        );
        drop(first);
        drop(replacement);
        assert!(node_reference.read().is_some());
    }

    #[test]
    fn indexes_group_data_and_member_parts_through_latest_sources() {
        let turn = TurnLocation::new(1);
        let first = node("first", ConversationLocation::Turn(turn));
        let store = crate::units::u068c::chat_types::ChatNodeStore::default();
        store.replace(vec![first.clone()]);
        let grouped = crate::units::u068c::chat_types::ConversationGroupedView::new(vec![
            crate::units::u068c::chat_types::RenderEntry::Group {
                key: "group".into(),
            },
        ]);
        let member = Arc::new(NodeReference {
            object: ObjectHandle::new(),
            key: "first".into(),
            group_part: Some("reasoning".into()),
        });
        let group = Arc::new(GroupSnapshot {
            object: ObjectHandle::new(),
            key: "group".into(),
            data: DataObject::object(serde_json::json!({"count": 1})),
            members: Arc::new(vec![member.clone()]),
        });
        grouped.set_group(group.clone());
        let binding = Arc::new(Binding {
            snapshot: RwLock::new(ConversationSnapshot {
                chat: Some(ChatSnapshot::new(
                    vec!["first".into()],
                    store,
                    ChatTimeline::default(),
                )),
                grouped: Some(grouped),
            }),
        });
        let mut index = ChatObjectIndex::new(binding);
        assert_eq!(index.reference(&group.object).expect("group").kind, "group");
        assert_eq!(
            index
                .reference(group.data.object.as_ref().expect("group data"))
                .expect("data")
                .kind,
            "groupData"
        );
        let member_reference = index.reference(&member.object).expect("member");
        assert_eq!(
            member_reference.target.group_part.as_deref(),
            Some("reasoning")
        );
        assert!(
            matches!(member_reference.read(), Some(InspectableValue::Node(node)) if node.key == "first")
        );
    }
}
