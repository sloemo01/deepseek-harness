use std::{collections::BTreeMap, rc::Rc};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Status {
    #[default]
    Cold,
    Pending,
    Ready,
    Failed,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Pull {
    pub session_id: String,
    epoch: u64,
}

struct Entry<C, E> {
    status: Status,
    epoch: u64,
    commands: Rc<[C]>,
    failure: Option<E>,
}

impl<C, E> Default for Entry<C, E> {
    fn default() -> Self {
        Self {
            status: Status::Cold,
            epoch: 0,
            commands: Rc::from([]),
            failure: None,
        }
    }
}

pub trait Descriptor {
    fn name(&self) -> &str;
    fn definition_id(&self) -> Option<&str>;
}

pub struct Directory<C, E> {
    entries: BTreeMap<String, Entry<C, E>>,
}

impl<C, E> Default for Directory<C, E> {
    fn default() -> Self {
        Self {
            entries: BTreeMap::new(),
        }
    }
}

impl<C, E> Directory<C, E> {
    pub fn status(&self, session: &str) -> Status {
        self.entries
            .get(session)
            .map_or(Status::Cold, |entry| entry.status)
    }

    pub fn snapshot(&self, session: &str) -> Option<Rc<[C]>> {
        let entry = self.entries.get(session)?;
        (entry.status == Status::Ready).then(|| entry.commands.clone())
    }

    pub fn last_error(&self, session: &str) -> Option<&E> {
        self.entries.get(session)?.failure.as_ref()
    }

    pub fn warm(&mut self, session: &str) -> Option<Pull> {
        matches!(self.status(session), Status::Cold | Status::Failed).then(|| self.refresh(session))
    }

    pub fn refresh(&mut self, session: &str) -> Pull {
        self.begin(session, false)
    }

    pub fn reset_session(&mut self, session: &str) -> Pull {
        self.begin(session, true)
    }

    pub fn invalidate_all(&mut self) -> Vec<Pull> {
        self.refresh_all(false)
    }

    pub fn reset_connected(&mut self) -> Vec<Pull> {
        self.refresh_all(true)
    }

    pub fn settle(&mut self, pull: Pull, result: Result<Vec<C>, E>) -> bool {
        let Some(entry) = self.entries.get_mut(&pull.session_id) else {
            return false;
        };
        if pull.epoch != entry.epoch {
            return false;
        }
        match result {
            Ok(commands) => {
                entry.commands = commands.into();
                entry.status = Status::Ready;
                entry.failure = None;
            }
            Err(error) => {
                entry.commands = Rc::from([]);
                entry.status = Status::Failed;
                entry.failure = Some(error);
            }
        }
        true
    }

    fn begin(&mut self, session: &str, hard: bool) -> Pull {
        let entry = self.entries.entry(session.into()).or_default();
        if hard {
            entry.commands = Rc::from([]);
            entry.failure = None;
        }
        if hard || entry.status != Status::Ready {
            entry.status = Status::Pending;
        }
        entry.epoch += 1;
        Pull {
            session_id: session.into(),
            epoch: entry.epoch,
        }
    }

    fn refresh_all(&mut self, hard: bool) -> Vec<Pull> {
        let sessions: Vec<_> = self.entries.keys().cloned().collect();
        sessions
            .iter()
            .map(|session| self.begin(session, hard))
            .collect()
    }
}

impl<C: Descriptor, E> Directory<C, E> {
    pub fn resolve<'a>(
        &'a self,
        session: &str,
        spelling: &str,
        builtin_definition: Option<&str>,
    ) -> Option<&'a C> {
        let entry = self.entries.get(session)?;
        if entry.status != Status::Ready {
            return None;
        }
        entry
            .commands
            .iter()
            .find(|row| row.name() == spelling)
            .or_else(|| {
                let id = builtin_definition?;
                entry
                    .commands
                    .iter()
                    .find(|row| row.definition_id() == Some(id))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn soft_refresh_serves_ready_catalog_but_hard_refresh_fences_old_pulls() {
        let mut dir = Directory::<&str, &str>::default();
        let first = dir.warm("first").unwrap();
        assert!(dir.warm("first").is_none());
        assert!(dir.settle(first, Ok(vec!["initial"])));
        let refresh = dir.invalidate_all().pop().unwrap();
        assert_eq!(&*dir.snapshot("first").unwrap(), ["initial"]);
        let replacement = dir.reset_session("first");
        assert!(dir.snapshot("first").is_none());
        assert!(!dir.settle(refresh, Ok(vec!["stale"])));
        assert!(dir.settle(replacement, Err("offline")));
        assert_eq!(dir.status("first"), Status::Failed);
        assert_eq!(dir.last_error("first"), Some(&"offline"));
        assert_eq!(dir.status("second"), Status::Cold);
    }
}
