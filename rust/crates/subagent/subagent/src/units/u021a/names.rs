//! Model-facing agent names and sibling reservations.

use std::collections::{HashMap, HashSet};
use std::hash::Hash;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use crate::units::u021a::error::{SubagentError, SubagentErrorCode};

/// The root agent's fixed name; no child may take it.
pub const ROOT_AGENT_NAME: &str = "lead";

/// Whether a string is a valid child name: 1–32 lower-case letters, digits,
/// or hyphens starting with a letter, other than `lead`.
pub fn is_agent_name(value: &str) -> bool {
    let mut chars = value.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    value.len() <= 32
        && first.is_ascii_lowercase()
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && value != ROOT_AGENT_NAME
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
pub fn parent_agent_path(path: &str) -> &str {
    match path.rfind('/') {
        None => "",
        Some(separator) => &path[..separator],
    }
}

/// A sibling name held from admission until the creator's catalog commits or startup fails.
pub struct SiblingNameReservation<K>
where
    K: Eq + Hash + Clone,
{
    name: String,
    parent: K,
    pending: Arc<Mutex<HashMap<K, HashSet<String>>>>,
    released: AtomicBool,
}

impl<K> std::fmt::Debug for SiblingNameReservation<K>
where
    K: Eq + Hash + Clone,
{
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SiblingNameReservation")
            .field("name", &self.name)
            .field("released", &self.released.load(Ordering::SeqCst))
            .finish_non_exhaustive()
    }
}

impl<K> SiblingNameReservation<K>
where
    K: Eq + Hash + Clone,
{
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Return the name to the pool; repeated calls are harmless.
    pub fn release(&self) {
        if self.released.swap(true, Ordering::SeqCst) {
            return;
        }
        let mut guard = self.pending.lock().expect("name reservations poisoned");
        let mut remove_parent = false;
        if let Some(names) = guard.get_mut(&self.parent) {
            names.remove(&self.name);
            remove_parent = names.is_empty();
        }
        if remove_parent {
            guard.remove(&self.parent);
        }
    }
}

impl<K> Drop for SiblingNameReservation<K>
where
    K: Eq + Hash + Clone,
{
    fn drop(&mut self) {
        self.release();
    }
}

/// Names claimed by in-flight creations, keyed by the exact live creator.
pub struct SiblingNameReservations<K>
where
    K: Eq + Hash + Clone,
{
    pending: Arc<Mutex<HashMap<K, HashSet<String>>>>,
}

impl<K> Default for SiblingNameReservations<K>
where
    K: Eq + Hash + Clone,
{
    fn default() -> Self {
        Self {
            pending: Arc::new(Mutex::new(HashMap::new())),
        }
    }
}

impl<K> Clone for SiblingNameReservations<K>
where
    K: Eq + Hash + Clone,
{
    fn clone(&self) -> Self {
        Self {
            pending: Arc::clone(&self.pending),
        }
    }
}

impl<K> SiblingNameReservations<K>
where
    K: Eq + Hash + Clone,
{
    /// Claim a name synchronously before startup awaits, so concurrent siblings cannot share it.
    pub fn reserve(
        &self,
        parent: K,
        committed: &HashSet<String>,
        requested: Option<&str>,
    ) -> Result<SiblingNameReservation<K>, SubagentError> {
        let mut guard = self.pending.lock().expect("name reservations poisoned");
        let pending = guard.entry(parent.clone()).or_default();
        let taken = |name: &str| committed.contains(name) || pending.contains(name);
        let name = match requested {
            None => {
                let mut ordinal = 1usize;
                while taken(&format!("agent-{ordinal}")) {
                    ordinal += 1;
                }
                format!("agent-{ordinal}")
            }
            Some(requested) => {
                if !is_agent_name(requested) {
                    return Err(SubagentError::new(
                        format!(
                            "agent name {} is invalid; use 1-32 lower-case letters, digits, or hyphens starting with a letter, other than \"{}\"",
                            dsh_prelude::serde_json::to_string(requested)
                                .unwrap_or_else(|_| "\"\"".to_owned()),
                            ROOT_AGENT_NAME
                        ),
                        SubagentErrorCode::InvalidAgentName,
                    ));
                }
                if taken(requested) {
                    return Err(SubagentError::new(
                        format!(
                            "agent name {} is already used by another subagent you created; choose another name",
                            dsh_prelude::serde_json::to_string(requested)
                                .unwrap_or_else(|_| "\"\"".to_owned())
                        ),
                        SubagentErrorCode::DuplicateAgentName,
                    ));
                }
                requested.to_owned()
            }
        };
        pending.insert(name.clone());
        drop(guard);
        Ok(SiblingNameReservation {
            name,
            parent,
            pending: Arc::clone(&self.pending),
            released: AtomicBool::new(false),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_names() {
        assert!(is_agent_name("agent-1"));
        assert!(is_agent_name("a"));
        assert!(!is_agent_name("lead"));
        assert!(!is_agent_name("Agent"));
        assert!(!is_agent_name("1a"));
        assert!(!is_agent_name("a_b"));
        assert!(!is_agent_name(&"a".repeat(33)));
    }

    #[test]
    fn automatic_names_skip_committed_and_pending() {
        let reservations = SiblingNameReservations::<u64>::default();
        let committed = HashSet::from(["agent-1".to_owned()]);
        let first = reservations.reserve(1, &committed, None).unwrap();
        assert_eq!(first.name(), "agent-2");
        let second = reservations.reserve(1, &committed, None).unwrap();
        assert_eq!(second.name(), "agent-3");
        first.release();
        let third = reservations.reserve(1, &committed, None).unwrap();
        assert_eq!(third.name(), "agent-2");
    }
}
