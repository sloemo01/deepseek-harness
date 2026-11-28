use dsh_prelude::{anyhow::Result, serde_json, uuid::Uuid};

use super::{CommandId, Definition, Document, Edit, Issue, Profile, ReadError, effective};

pub trait ShortcutStorage {
    fn read(&mut self) -> Result<Option<String>>;
    fn write(&mut self, raw: &str) -> Result<()>;
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Revision(Uuid);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Status {
    Loading,
    Ready,
    Unreadable(Diagnostic),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Diagnostic {
    Read,
    Invalid,
    Future,
}

#[derive(Clone, Debug)]
pub struct Config {
    pub revision: Revision,
    pub sequence: u64,
    pub document: Document,
    pub status: Status,
    pub using_defaults: bool,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum SaveOutcome {
    Saved,
    Stale,
    Unreadable,
    WriteFailed,
    NotReady,
    Conflict {
        issue: Option<Issue>,
        conflicts: Vec<CommandId>,
    },
}

pub struct Preferences<S> {
    storage: S,
    definitions: Option<Vec<Definition>>,
    profile: Profile,
    reread_before_write: bool,
    config: Config,
    last_raw: Option<Option<String>>,
}

impl<S: ShortcutStorage> Preferences<S> {
    pub fn new(storage: S, profile: Profile, reread_before_write: bool) -> Self {
        Self {
            storage,
            definitions: None,
            profile,
            reread_before_write,
            last_raw: None,
            config: Config {
                revision: Revision(Uuid::new_v4()),
                sequence: 0,
                document: Document::default(),
                status: Status::Loading,
                using_defaults: true,
            },
        }
    }

    pub fn config(&self) -> &Config {
        &self.config
    }

    pub fn set_definitions(&mut self, definitions: Option<Vec<Definition>>) {
        self.definitions = definitions;
        self.advance();
    }

    pub fn read(&mut self) -> &Config {
        let raw = match self.storage.read() {
            Ok(raw) => raw,
            Err(_) => {
                if self.config.status != Status::Unreadable(Diagnostic::Read) {
                    self.config.status = Status::Unreadable(Diagnostic::Read);
                    self.advance();
                }
                return &self.config;
            }
        };
        if self.last_raw.as_ref() == Some(&raw)
            && self.config.status != Status::Unreadable(Diagnostic::Read)
        {
            return &self.config;
        }
        match Document::parse(raw.as_deref()) {
            Ok(document) => {
                self.config.document = document;
                self.config.using_defaults = raw.is_none();
                self.config.status = Status::Ready;
            }
            Err(error) => {
                self.config.status = Status::Unreadable(match error {
                    ReadError::Invalid => Diagnostic::Invalid,
                    ReadError::Future => Diagnostic::Future,
                })
            }
        }
        self.last_raw = Some(raw);
        self.advance();
        &self.config
    }

    pub fn edit(&mut self, edit: Edit, revision: Revision) -> SaveOutcome {
        if self.reread_before_write {
            self.read();
        }
        let Some(definitions) = &self.definitions else {
            return SaveOutcome::NotReady;
        };
        if self.config.status == Status::Loading {
            return SaveOutcome::NotReady;
        }
        if revision != self.config.revision {
            return SaveOutcome::Stale;
        }
        if self.config.status != Status::Ready {
            return SaveOutcome::Unreadable;
        }
        let target = match &edit {
            Edit::Set(id, _) | Edit::Reset(id) => Some(id),
            Edit::ResetAll => None,
        };
        if target.is_some_and(|id| !definitions.iter().any(|d| d.id == *id && d.fixed.is_none())) {
            return SaveOutcome::NotReady;
        }
        let document = self.config.document.edit(self.profile, edit.clone());
        let rows = effective(definitions, &document, self.profile);
        let invalid = rows.iter().find(|row| {
            target.is_none_or(|id| row.id == *id)
                && (row.issue.is_some() || !row.conflicts.is_empty())
        });
        let displaced = match &edit {
            Edit::Set(id, _) => rows.iter().find(|row| row.conflicts.contains(id)),
            _ => None,
        };
        if invalid.is_some() || displaced.is_some() {
            return SaveOutcome::Conflict {
                issue: invalid.and_then(|row| row.issue),
                conflicts: invalid.filter(|row| !row.conflicts.is_empty()).map_or_else(
                    || displaced.map(|row| row.id.clone()).into_iter().collect(),
                    |row| row.conflicts.clone(),
                ),
            };
        }
        let Ok(mut raw) = serde_json::to_string_pretty(&document) else {
            return SaveOutcome::WriteFailed;
        };
        raw.push('\n');
        if self.storage.write(&raw).is_err() {
            return SaveOutcome::WriteFailed;
        }
        self.last_raw = Some(Some(raw));
        self.config.document = document;
        self.config.using_defaults = false;
        self.advance();
        SaveOutcome::Saved
    }

    fn advance(&mut self) {
        self.config.sequence += 1;
        self.config.revision = Revision(Uuid::new_v4());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u144a::{Platform, Runtime};
    use std::{cell::RefCell, rc::Rc};

    struct Memory(Rc<RefCell<Option<String>>>);

    impl ShortcutStorage for Memory {
        fn read(&mut self) -> Result<Option<String>> {
            Ok(self.0.borrow().clone())
        }
        fn write(&mut self, raw: &str) -> Result<()> {
            *self.0.borrow_mut() = Some(raw.to_owned());
            Ok(())
        }
    }

    #[test]
    fn external_future_document_invalidates_edits_without_overwriting_it() {
        let raw = Rc::new(RefCell::new(None));
        let profile = Profile {
            runtime: Runtime::Desktop,
            platform: Platform::MacOs,
        };
        let mut prefs = Preferences::new(Memory(raw.clone()), profile, true);
        prefs.set_definitions(Some(Vec::new()));
        let revision = prefs.read().revision;
        assert_eq!(prefs.edit(Edit::ResetAll, revision), SaveOutcome::Saved);
        let revision = prefs.config().revision;
        *raw.borrow_mut() = Some(r#"{"schemaVersion":3}"#.into());
        assert_eq!(prefs.edit(Edit::ResetAll, revision), SaveOutcome::Stale);
        assert_eq!(
            prefs.config().status,
            Status::Unreadable(Diagnostic::Future)
        );
        assert_eq!(
            prefs.edit(Edit::ResetAll, prefs.config().revision),
            SaveOutcome::Unreadable
        );
        assert_eq!(raw.borrow().as_deref(), Some(r#"{"schemaVersion":3}"#));
    }
}
