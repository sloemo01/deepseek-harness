//! Card proposals, recorded decisions and user-action results shared by every
//! action kind. Port of `packages/interaction/action-cards/src/types.ts`.

use serde::de::{MapAccess, Visitor};
use serde::ser::SerializeMap;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;

/// Kind-defined JSON fields of a proposal or decision; each kind validates its
/// own fields. Keys keep their insertion order because the wire and status
/// notices are order-sensitive in the TypeScript reference.
pub type ActionCardFields = OrderedMap<serde_json::Value>;

/// Id of one card in its Session: the id of the assistant message whose answer
/// holds the card's block.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ActionCardId(pub String);

impl ActionCardId {
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }
}

impl fmt::Display for ActionCardId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl Serialize for ActionCardId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for ActionCardId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(Self(String::deserialize(deserializer)?))
    }
}

/// Language of the fenced answer block that offers a card. The Host reads
/// cards from these blocks and the Web client hides them.
pub const ACTION_CARD_FENCE_LANGUAGE: &str = "action-card";

/// Insertion-ordered string-keyed map, mirroring JavaScript object key
/// ordering for records built in insertion order. Used wherever the
/// TypeScript reference relies on `Object.values`/`Object.entries` order.
#[derive(Clone, Debug)]
pub struct OrderedMap<V> {
    entries: Vec<(String, V)>,
}

impl<V> Default for OrderedMap<V> {
    fn default() -> Self {
        Self::new()
    }
}

impl<V> OrderedMap<V> {
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Own-entry lookup: JavaScript `Object.hasOwn` semantics.
    pub fn get(&self, key: &str) -> Option<&V> {
        self.entries.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    pub fn contains_key(&self, key: &str) -> bool {
        self.get(key).is_some()
    }

    /// Insert or replace in place; a new key appends at the end.
    pub fn insert(&mut self, key: impl Into<String>, value: V) -> Option<V> {
        let key = key.into();
        for entry in &mut self.entries {
            if entry.0 == key {
                return Some(std::mem::replace(&mut entry.1, value));
            }
        }
        self.entries.push((key, value));
        None
    }

    pub fn remove(&mut self, key: &str) -> Option<V> {
        let position = self.entries.iter().position(|(k, _)| k == key)?;
        Some(self.entries.remove(position).1)
    }

    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.entries.iter().map(|(k, _)| k.as_str())
    }

    pub fn values(&self) -> impl Iterator<Item = &V> {
        self.entries.iter().map(|(_, v)| v)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &V)> {
        self.entries.iter().map(|(k, v)| (k.as_str(), v))
    }

    pub fn retain(&mut self, mut keep: impl FnMut(&str, &V) -> bool) {
        self.entries.retain(|(k, v)| keep(k, v));
    }
}

impl<V: PartialEq> PartialEq for OrderedMap<V> {
    fn eq(&self, other: &Self) -> bool {
        self.entries == other.entries
    }
}

impl<V: Eq> Eq for OrderedMap<V> {}

impl<V: Serialize> Serialize for OrderedMap<V> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(self.entries.len()))?;
        for (key, value) in &self.entries {
            map.serialize_entry(key, value)?;
        }
        map.end()
    }
}

impl<'de, V: Deserialize<'de>> Deserialize<'de> for OrderedMap<V> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct OrderedVisitor<V> {
            marker: std::marker::PhantomData<V>,
        }

        impl<'de, V: Deserialize<'de>> Visitor<'de> for OrderedVisitor<V> {
            type Value = OrderedMap<V>;

            fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
                formatter.write_str("a JSON object")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut access: A) -> Result<Self::Value, A::Error> {
                let mut map = OrderedMap::new();
                while let Some((key, value)) = access.next_entry::<String, V>()? {
                    map.insert(key, value);
                }
                Ok(map)
            }
        }

        deserializer.deserialize_map(OrderedVisitor {
            marker: std::marker::PhantomData,
        })
    }
}

/// One card admitted from an `action-card` block.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionCardProposal {
    pub card_id: ActionCardId,
    /// Turn whose answer the card follows.
    pub turn: u64,
    /// Registered action kind the card names.
    pub action: String,
    pub title: String,
    /// What the action does, in the user's language.
    pub brief: String,
    /// Fields the kind's skill asks for.
    pub details: ActionCardFields,
}

/// Latest recorded decision of one card. Kinds define their own phases
/// alongside the shared `dismissed` phase.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionCardDecision {
    pub card_id: ActionCardId,
    pub action: String,
    pub phase: String,
    /// Kind-defined fields such as a chosen location or a created package.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<ActionCardFields>,
}

/// Open-Session proposals and decisions by card id, excluded from Session
/// summaries.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionCardView {
    pub proposals: OrderedMap<ActionCardProposal>,
    pub decisions: OrderedMap<ActionCardDecision>,
}

/// Result of a user action. `accepted` starts background work that records its
/// own progress; `settled` returns the decision now in effect; `refused`
/// changed nothing; `unconfirmed` lost its outcome to an unloading owner,
/// which the kind reconciles when the Session reopens.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "lowercase")]
pub enum ActionCardResult {
    Accepted,
    Settled { decision: ActionCardDecision },
    Refused { reason: String },
    Unconfirmed { reason: String },
}

impl ActionCardResult {
    pub fn refused(reason: impl Into<String>) -> Self {
        Self::Refused {
            reason: reason.into(),
        }
    }
}

/// Shared checks one user action of a kind requires before the kind handles it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ActionCardVerb {
    /// The connection must hold global Remote access, as for profile changes.
    #[serde(default)]
    pub global: bool,
    /// Refused while the Session sandbox mode is read-only.
    #[serde(default)]
    pub writes: bool,
}

/// The user action every card offers; the shared service records it.
pub const DISMISS: &str = "dismiss";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordered_map_keeps_insertion_order() {
        let mut map = OrderedMap::new();
        map.insert("b".to_string(), 1);
        map.insert("a".to_string(), 2);
        map.insert("b".to_string(), 3);
        assert_eq!(map.keys().collect::<Vec<_>>(), ["b", "a"]);
        assert_eq!(map.get("b"), Some(&3));
        assert_eq!(serde_json::to_string(&map).unwrap(), "{\"b\":3,\"a\":2}");
        let parsed: OrderedMap<i32> = serde_json::from_str("{\"z\":1,\"y\":2}").unwrap();
        assert_eq!(parsed.keys().collect::<Vec<_>>(), ["z", "y"]);
    }

    #[test]
    fn result_serializes_with_status_tag() {
        assert_eq!(
            serde_json::to_string(&ActionCardResult::Accepted).unwrap(),
            "{\"status\":\"accepted\"}"
        );
        let refused = ActionCardResult::refused("unknown");
        assert_eq!(
            serde_json::to_string(&refused).unwrap(),
            "{\"status\":\"refused\",\"reason\":\"unknown\"}"
        );
    }
}
