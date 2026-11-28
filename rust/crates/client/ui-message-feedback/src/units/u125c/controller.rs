//! Per-session message feedback controller (`controller.ts`).
//!
//! Operations serialize in call order; every mutation seeds the view first
//! and commits only what the remote acknowledged (or the conflicting current
//! item on `version-conflict`). The remote is a narrow facade over the
//! `messageFeedback` BFF methods owned by the backend lanes.

use std::collections::BTreeMap;

use dsh_ui_prelude::serde_json::Value;

/// `up` / `down` rating.
pub type Rating = String;

#[derive(Clone, Debug, PartialEq)]
pub struct FeedbackItem {
    pub message_id: String,
    pub rating: Rating,
    pub note: Option<String>,
    pub category: Option<String>,
    pub version: u64,
}

/// Optional note and category attached to a rating.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FeedbackRecord {
    pub text: Option<String>,
    pub category: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Cold,
    Loading,
    Ready,
    Error,
}

#[derive(Clone, Debug, PartialEq)]
pub struct View {
    pub status: Status,
    pub items: BTreeMap<String, FeedbackItem>,
    pub error: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ActionError {
    pub code: String,
    pub message: String,
}

pub type ActionResult = Result<(), ActionError>;

/// Domain failure returned inside a successfully carried response.
#[derive(Clone, Debug, PartialEq)]
pub enum RemoteRejection {
    VersionConflict { current: Option<FeedbackItem> },
    Code(String),
}

/// Carrier result: `Err` is a transport failure, `Ok(Err)` a domain rejection.
pub type Carried<T> = Result<Result<T, RemoteRejection>, ActionError>;

/// Narrow facade over `ClientRemote['messageFeedback']`.
pub trait FeedbackRemote {
    fn list(&mut self, session_id: &str) -> Carried<Vec<FeedbackItem>>;
    fn put(
        &mut self,
        session_id: &str,
        message_id: &str,
        rating: &str,
        entry: &FeedbackRecord,
        if_version: Option<u64>,
    ) -> Carried<FeedbackItem>;
    fn delete(&mut self, session_id: &str, message_id: &str, if_version: u64) -> Carried<()>;
}

/// User-facing description of a feedback error code.
pub fn describe(code: &str) -> String {
    match code {
        "session-not-found" => "this session is no longer persisted",
        "target-not-found" => "this message is not a persisted assistant message",
        "version-conflict" => "feedback changed elsewhere",
        "note-blank" => "a note must contain a non-whitespace character",
        "note-too-large" => "the note is too long",
        other => other,
    }
    .to_string()
}

fn fail(code: &str) -> ActionError {
    ActionError {
        code: code.into(),
        message: describe(code),
    }
}

pub struct FeedbackController<R: FeedbackRemote> {
    remote: R,
    session_id: String,
    view: View,
    disposed: bool,
    revision: u64,
}

impl<R: FeedbackRemote> FeedbackController<R> {
    pub fn new(remote: R, session_id: impl Into<String>) -> Self {
        Self {
            remote,
            session_id: session_id.into(),
            view: View {
                status: Status::Cold,
                items: BTreeMap::new(),
                error: None,
            },
            disposed: false,
            revision: 0,
        }
    }

    pub fn snapshot(&self) -> &View {
        &self.view
    }

    /// Increments on every publication (subscription notification point).
    pub fn revision(&self) -> u64 {
        self.revision
    }

    fn publish(&mut self, view: View) {
        self.view = view;
        self.revision += 1;
    }

    pub fn ensure(&mut self) -> ActionResult {
        if self.view.status == Status::Ready {
            return Ok(());
        }
        self.refresh()
    }

    pub fn refresh(&mut self) -> ActionResult {
        let items = self.view.items.clone();
        self.publish(View {
            status: Status::Loading,
            items,
            error: None,
        });
        let carried = self.remote.list(&self.session_id);
        if self.disposed {
            return Ok(());
        }
        let items = self.view.items.clone();
        match carried {
            Err(e) => {
                self.publish(View {
                    status: Status::Error,
                    items,
                    error: Some(e.message.clone()),
                });
                Err(e)
            }
            Ok(Err(rejection)) => {
                let code = match rejection {
                    RemoteRejection::VersionConflict { .. } => "version-conflict".to_string(),
                    RemoteRejection::Code(c) => c,
                };
                self.publish(View {
                    status: Status::Error,
                    items,
                    error: Some(describe(&code)),
                });
                Err(fail(&code))
            }
            Ok(Ok(list)) => {
                let items = list
                    .into_iter()
                    .map(|i| (i.message_id.clone(), i))
                    .collect();
                self.publish(View {
                    status: Status::Ready,
                    items,
                    error: None,
                });
                Ok(())
            }
        }
    }

    /// Reload without seeding first.
    pub fn resync(&mut self) -> ActionResult {
        if self.disposed {
            return Err(Self::disposed_error());
        }
        self.refresh()
    }

    fn disposed_error() -> ActionError {
        ActionError {
            code: "disposed".into(),
            message: "feedback controller is disposed".into(),
        }
    }

    fn seed(&mut self) -> ActionResult {
        if self.disposed {
            return Err(Self::disposed_error());
        }
        self.ensure()?;
        if self.disposed {
            return Err(Self::disposed_error());
        }
        Ok(())
    }

    pub fn rate(&mut self, message_id: &str, rating: &str, entry: FeedbackRecord) -> ActionResult {
        self.seed()?;
        let observed = self.view.items.get(message_id).map(|i| i.version);
        match self
            .remote
            .put(&self.session_id, message_id, rating, &entry, observed)?
        {
            Ok(item) => {
                self.commit(message_id, Some(item));
                Ok(())
            }
            Err(r) => Err(self.rejected(message_id, r)),
        }
    }

    /// Remove the rating only when the observed item still carries it.
    pub fn retract(&mut self, message_id: &str, rating: &str) -> ActionResult {
        self.seed()?;
        let Some(observed) = self
            .view
            .items
            .get(message_id)
            .filter(|i| i.rating == rating)
            .map(|i| i.version)
        else {
            return Ok(());
        };
        match self.remote.delete(&self.session_id, message_id, observed)? {
            Ok(()) => {
                self.commit(message_id, None);
                Ok(())
            }
            Err(r) => Err(self.rejected(message_id, r)),
        }
    }

    fn rejected(&mut self, message_id: &str, r: RemoteRejection) -> ActionError {
        match r {
            RemoteRejection::VersionConflict { current } => {
                self.commit(message_id, current);
                fail("version-conflict")
            }
            RemoteRejection::Code(c) => fail(&c),
        }
    }

    fn commit(&mut self, message_id: &str, item: Option<FeedbackItem>) {
        let mut items = self.view.items.clone();
        match item {
            Some(i) => {
                items.insert(message_id.to_string(), i);
            }
            None => {
                items.remove(message_id);
            }
        }
        self.publish(View {
            status: Status::Ready,
            items,
            error: None,
        });
    }

    pub fn dispose(&mut self) {
        self.disposed = true;
    }
}

/// Parse a wire `MessageFeedbackItem`.
pub fn item_from_json(v: &Value) -> Option<FeedbackItem> {
    Some(FeedbackItem {
        message_id: v.get("messageId")?.as_str()?.to_string(),
        rating: v.get("rating")?.as_str()?.to_string(),
        note: v.get("note").and_then(Value::as_str).map(str::to_string),
        category: v
            .get("category")
            .and_then(Value::as_str)
            .map(str::to_string),
        version: v.get("version")?.as_u64()?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Fake {
        items: BTreeMap<String, FeedbackItem>,
        lists: usize,
    }
    impl FeedbackRemote for Fake {
        fn list(&mut self, _: &str) -> Carried<Vec<FeedbackItem>> {
            self.lists += 1;
            Ok(Ok(self.items.values().cloned().collect()))
        }
        fn put(
            &mut self,
            _: &str,
            m: &str,
            rating: &str,
            entry: &FeedbackRecord,
            if_version: Option<u64>,
        ) -> Carried<FeedbackItem> {
            let current = self.items.get(m).cloned();
            if current.as_ref().map(|c| c.version) != if_version {
                return Ok(Err(RemoteRejection::VersionConflict { current }));
            }
            let item = FeedbackItem {
                message_id: m.into(),
                rating: rating.into(),
                note: entry.text.clone(),
                category: entry.category.clone(),
                version: if_version.unwrap_or(0) + 1,
            };
            self.items.insert(m.into(), item.clone());
            Ok(Ok(item))
        }
        fn delete(&mut self, _: &str, m: &str, _: u64) -> Carried<()> {
            self.items.remove(m);
            Ok(Ok(()))
        }
    }

    #[test]
    fn rate_seeds_then_commits_and_retract_checks_rating() {
        let mut c = FeedbackController::new(Fake::default(), "s");
        c.rate("m1", "up", FeedbackRecord::default()).unwrap();
        assert_eq!(c.snapshot().items["m1"].version, 1);
        c.retract("m1", "down").unwrap();
        assert!(c.snapshot().items.contains_key("m1"));
        c.retract("m1", "up").unwrap();
        assert!(c.snapshot().items.is_empty());
        assert_eq!(c.remote.lists, 1);
    }

    #[test]
    fn conflict_commits_current_item() {
        let mut fake = Fake::default();
        fake.items.insert(
            "m".into(),
            FeedbackItem {
                message_id: "m".into(),
                rating: "down".into(),
                note: None,
                category: None,
                version: 5,
            },
        );
        let mut c = FeedbackController::new(fake, "s");
        c.ensure().unwrap();
        c.remote.items.get_mut("m").unwrap().version = 6;
        let err = c.rate("m", "up", FeedbackRecord::default()).unwrap_err();
        assert_eq!(err.message, "feedback changed elsewhere");
        assert_eq!(c.snapshot().items["m"].version, 6);
    }
}
