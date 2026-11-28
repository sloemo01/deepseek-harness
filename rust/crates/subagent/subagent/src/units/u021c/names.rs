//! Model-facing agent names and sibling reservation admission.

use std::collections::{HashMap, HashSet};
use std::hash::Hash;
use std::marker::PhantomData;
use std::sync::{Arc, Mutex};

use dsh_prelude::serde_json;

use crate::units::u021d::types::{SubagentError, SubagentErrorCode, SubagentResult};

/// The root agent's fixed name; no child may take it.
pub const ROOT_AGENT_NAME: &str = "lead";

/// Whether a string is a valid child name: 1–32 lower-case letters, digits,
/// or hyphens starting with a letter, other than `lead`.
pub fn is_agent_name(value: &str) -> bool {
    let len = value.chars().count();
    if len == 0 || len > 32 || value == ROOT_AGENT_NAME {
        return false;
    }
    let mut chars = value.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    first.is_ascii_lowercase()
        && chars.all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-')
}

/// Append a child's name to its creator's path. The root's path is the empty string.
pub fn join_agent_path(parent_path: Option<&str>, name: Option<&str>) -> Option<String> {
    let (parent_path, name) = (parent_path?, name?);
    Some(if parent_path.is_empty() {
        name.to_owned()
    } else {
        format!("{parent_path}/{name}")
    })
}

/// Select the model-facing name of one tree member.
pub fn agent_address(path: Option<&str>, id: &str) -> String {
    match path {
        Some("") => ROOT_AGENT_NAME.to_owned(),
        Some(path) => path.to_owned(),
        None => id.to_owned(),
    }
}

/// Remove the last name from a descendant path.
pub fn parent_agent_path(path: &str) -> String {
    match path.rfind('/') {
        Some(separator) => path[..separator].to_owned(),
        None => String::new(),
    }
}

#[derive(Debug, Default)]
struct PendingSet {
    names: Mutex<HashSet<String>>,
}

/// A sibling name held from admission until the creator's catalog commits or startup fails.
pub struct SiblingNameReservation {
    name: String,
    parent_key: String,
    set: Arc<PendingSet>,
    owner: Arc<Mutex<HashMap<String, Arc<PendingSet>>>>,
    released: Mutex<bool>,
}

impl std::fmt::Debug for SiblingNameReservation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SiblingNameReservation")
            .field("name", &self.name)
            .finish()
    }
}

impl SiblingNameReservation {
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Return the name to the pool; repeated calls are harmless.
    pub fn release(&self) {
        let mut released = self.released.lock().expect("reservation mutex poisoned");
        if *released {
            return;
        }
        *released = true;
        drop(released);
        self.set
            .names
            .lock()
            .expect("names mutex poisoned")
            .remove(&self.name);
        let mut owner = self.owner.lock().expect("reservation owner mutex poisoned");
        let empty = self
            .set
            .names
            .lock()
            .expect("names mutex poisoned")
            .is_empty();
        if empty
            && owner
                .get(&self.parent_key)
                .is_some_and(|current| Arc::ptr_eq(current, &self.set))
        {
            owner.remove(&self.parent_key);
        }
    }
}

impl Drop for SiblingNameReservation {
    fn drop(&mut self) {
        self.release();
    }
}

/// Names claimed by in-flight creations, keyed by the exact live creator.
///
/// Rust uses the caller-supplied key type. Agent integration uses the exact
/// live agent identity key; tests can use strings without weakening admission.
pub struct SiblingNameReservations<K = String>
where
    K: Eq + Hash + Clone + ToString,
{
    pending: Arc<Mutex<HashMap<String, Arc<PendingSet>>>>,
    _key: std::marker::PhantomData<K>,
}

impl<K> Default for SiblingNameReservations<K>
where
    K: Eq + Hash + Clone + ToString,
{
    fn default() -> Self {
        Self {
            pending: Arc::new(Mutex::new(HashMap::new())),
            _key: std::marker::PhantomData,
        }
    }
}

impl<K> SiblingNameReservations<K>
where
    K: Eq + Hash + Clone + ToString,
{
    pub fn new() -> Self {
        Self::default()
    }

    /// Claim a name synchronously before startup awaits, so concurrent siblings cannot share it.
    pub fn reserve(
        &self,
        parent: &K,
        committed: &HashSet<String>,
        requested: Option<&str>,
    ) -> SubagentResult<SiblingNameReservation> {
        let parent_key = parent.to_string();
        let mut pending_owner = self
            .pending
            .lock()
            .expect("reservation owner mutex poisoned");
        let pending = pending_owner.entry(parent_key.clone()).or_default().clone();
        let taken = |name: &str| {
            committed.contains(name)
                || pending
                    .names
                    .lock()
                    .expect("names mutex poisoned")
                    .contains(name)
        };
        let name = if let Some(requested) = requested {
            if !is_agent_name(requested) {
                return Err(SubagentError::new(
                    format!(
                        "agent name {} is invalid; use 1-32 lower-case letters, digits, or hyphens starting with a letter, other than \"{}\"",
                        serde_json::to_string(requested).unwrap_or_else(|_| requested.to_owned()),
                        ROOT_AGENT_NAME
                    ),
                    SubagentErrorCode::InvalidAgentName,
                ));
            }
            if taken(requested) {
                return Err(SubagentError::new(
                    format!(
                        "agent name {} is already used by another subagent you created; choose another name",
                        serde_json::to_string(requested).unwrap_or_else(|_| requested.to_owned())
                    ),
                    SubagentErrorCode::DuplicateAgentName,
                ));
            }
            requested.to_owned()
        } else {
            let mut ordinal = 1usize;
            while taken(&format!("agent-{ordinal}")) {
                ordinal += 1;
            }
            format!("agent-{ordinal}")
        };
        pending
            .names
            .lock()
            .expect("names mutex poisoned")
            .insert(name.clone());
        Ok(SiblingNameReservation {
            name,
            parent_key,
            set: pending,
            owner: self.pending.clone(),
            released: Mutex::new(false),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn name_rule_is_exact() {
        assert!(is_agent_name("a"));
        assert!(is_agent_name("agent-1"));
        assert!(!is_agent_name("lead"));
        assert!(!is_agent_name("1agent"));
        assert!(!is_agent_name("Agent"));
        assert!(!is_agent_name("a_b"));
        assert!(!is_agent_name(&"a".repeat(33)));
    }

    #[test]
    fn paths_and_addresses_match_the_oracle() {
        assert_eq!(join_agent_path(Some(""), Some("a")), Some("a".into()));
        assert_eq!(join_agent_path(Some("a"), Some("b")), Some("a/b".into()));
        assert_eq!(join_agent_path(None, Some("b")), None);
        assert_eq!(agent_address(Some(""), "root"), "lead");
        assert_eq!(agent_address(Some("a/b"), "id"), "a/b");
        assert_eq!(agent_address(None, "id"), "id");
        assert_eq!(parent_agent_path("a/b"), "a");
        assert_eq!(parent_agent_path("a"), "");
    }

    #[test]
    fn automatic_names_skip_committed_and_pending() {
        let reservations = SiblingNameReservations::<String>::new();
        let committed = HashSet::from(["agent-1".to_owned()]);
        let first = reservations
            .reserve(&"root".to_owned(), &committed, None)
            .unwrap();
        assert_eq!(first.name(), "agent-2");
        let second = reservations
            .reserve(&"root".to_owned(), &committed, None)
            .unwrap();
        assert_eq!(second.name(), "agent-3");
        first.release();
        let third = reservations
            .reserve(&"root".to_owned(), &committed, None)
            .unwrap();
        assert_eq!(third.name(), "agent-2");
    }

    #[test]
    fn duplicate_and_invalid_errors_are_typed() {
        let reservations = SiblingNameReservations::<String>::new();
        let committed = HashSet::new();
        assert_eq!(
            reservations
                .reserve(&"root".to_owned(), &committed, Some("lead"))
                .unwrap_err()
                .code,
            "INVALID_AGENT_NAME"
        );
        let first = reservations
            .reserve(&"root".to_owned(), &committed, Some("worker"))
            .unwrap();
        assert_eq!(
            reservations
                .reserve(&"root".to_owned(), &committed, Some("worker"))
                .unwrap_err()
                .code,
            "DUPLICATE_AGENT_NAME"
        );
        first.release();
    }
}
