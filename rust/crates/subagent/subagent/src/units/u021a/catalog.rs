//! Child catalog with deterministic ordering and durable-state snapshots.

use std::collections::BTreeMap;

use super::error::{SubagentError, SubagentErrorCode, SubagentResult};
use super::types::{ChildSummary, SubagentId, SubagentState};

#[derive(Default)]
pub struct SubagentCatalog {
    entries: BTreeMap<SubagentId, SubagentState>,
}

impl SubagentCatalog {
    pub fn insert(&mut self, state: SubagentState) -> SubagentResult<()> {
        if self.entries.contains_key(&state.descriptor.id) {
            return Err(SubagentError::new(
                SubagentErrorCode::DuplicateName,
                format!("subagent \"{}\" already exists", state.descriptor.id),
            ));
        }
        self.entries.insert(state.descriptor.id.clone(), state);
        Ok(())
    }
    pub fn get(&self, id: &str) -> Option<&SubagentState> {
        self.entries.get(id)
    }
    pub fn get_mut(&mut self, id: &str) -> Option<&mut SubagentState> {
        self.entries.get_mut(id)
    }
    pub fn remove(&mut self, id: &str) -> Option<SubagentState> {
        self.entries.remove(id)
    }
    pub fn values(&self) -> impl Iterator<Item = &SubagentState> {
        self.entries.values()
    }
    pub fn list_children(&self) -> Vec<ChildSummary> {
        let mut out: Vec<_> = self
            .entries
            .values()
            .map(|state| ChildSummary {
                id: state.descriptor.id.clone(),
                name: state.descriptor.name.clone(),
                depth: state.descriptor.depth,
                lifecycle: state.lifecycle,
                child_session: state.descriptor.child_session.clone(),
            })
            .collect();
        out.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));
        out
    }
    pub fn active_count(&self) -> usize {
        self.entries
            .values()
            .filter(|state| state.lifecycle.active())
            .count()
    }
}
