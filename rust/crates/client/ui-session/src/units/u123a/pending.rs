//! Session-scoped pending interactions (`ui-session/src/client/index.ts`).
//!
//! Domains (approvals, user questions, …) publish keyed interactions; keys
//! are unique per domain, retraction is idempotent, and releasing a domain
//! returns the delegates that settle every owner.

use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq)]
pub struct PendingInteraction {
    pub key: String,
    pub kind: String,
    pub session_id: String,
    pub call_id: Option<String>,
}

#[derive(Debug, thiserror::Error, PartialEq)]
#[error("ui-session: duplicate pending interaction key '{0}'")]
pub struct DuplicateKey(pub String);

/// Opaque handle returned by [`PendingDomain::publish`]; pass to `retract`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Publication(u64);

struct Entry<D> {
    id: u64,
    order: u64,
    interaction: PendingInteraction,
    delegate: D,
}

/// One publishing domain; `precedence` ranks interactions (lower wins).
pub struct PendingDomain<D> {
    precedence: fn(&PendingInteraction) -> i32,
    values: BTreeMap<String, Entry<D>>,
    next: u64,
    revision: u64,
}

impl<D> PendingDomain<D> {
    pub fn new(precedence: fn(&PendingInteraction) -> i32) -> Self {
        Self {
            precedence,
            values: BTreeMap::new(),
            next: 0,
            revision: 0,
        }
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn publish(
        &mut self,
        interaction: PendingInteraction,
        delegate: D,
    ) -> Result<Publication, DuplicateKey> {
        if self.values.contains_key(&interaction.key) {
            return Err(DuplicateKey(interaction.key));
        }
        self.next += 1;
        let id = self.next;
        self.values.insert(
            interaction.key.clone(),
            Entry {
                id,
                order: id,
                interaction,
                delegate,
            },
        );
        self.revision += 1;
        Ok(Publication(id))
    }

    /// Remove a publication; repeated or stale retractions are no-ops.
    pub fn retract(&mut self, p: Publication) -> bool {
        let Some(key) = self
            .values
            .iter()
            .find(|(_, e)| e.id == p.0)
            .map(|(k, _)| k.clone())
        else {
            return false;
        };
        self.values.remove(&key);
        self.revision += 1;
        true
    }

    /// Interactions for `session` in precedence then publication order.
    pub fn for_session(&self, session: &str) -> Vec<&PendingInteraction> {
        let mut v: Vec<&Entry<D>> = self
            .values
            .values()
            .filter(|e| e.interaction.session_id == session)
            .collect();
        v.sort_by_key(|e| ((self.precedence)(&e.interaction), e.order));
        v.into_iter().map(|e| &e.interaction).collect()
    }

    /// The interaction a session's composer shows.
    pub fn current(&self, session: &str) -> Option<&PendingInteraction> {
        self.for_session(session).into_iter().next()
    }

    /// Remove every value and return the delegates that settle their owners.
    pub fn release(&mut self) -> Vec<D> {
        let mut entries: Vec<Entry<D>> = std::mem::take(&mut self.values).into_values().collect();
        entries.sort_by_key(|e| e.order);
        if !entries.is_empty() {
            self.revision += 1;
        }
        entries.into_iter().map(|e| e.delegate).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn i(key: &str, kind: &str) -> PendingInteraction {
        PendingInteraction {
            key: key.into(),
            kind: kind.into(),
            session_id: "s".into(),
            call_id: None,
        }
    }

    #[test]
    fn publish_retract_release() {
        let mut d = PendingDomain::new(|p| if p.kind == "approval" { 0 } else { 1 });
        let a = d.publish(i("q", "question"), 1).unwrap();
        d.publish(i("a", "approval"), 2).unwrap();
        assert_eq!(
            d.publish(i("a", "approval"), 3),
            Err(DuplicateKey("a".into()))
        );
        assert_eq!(d.current("s").unwrap().key, "a");
        assert!(d.retract(a));
        assert!(!d.retract(a));
        assert_eq!(d.release(), vec![2]);
    }
}
