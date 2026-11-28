//! Host-confirmed reading state and visible-session acknowledgements.

use std::{collections::BTreeMap, rc::Rc};

use dsh_prelude::serde::{self, Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(crate = "serde", rename_all = "camelCase")]
pub struct ReadRecord {
    pub session_id: String,
    pub completed_turn: u64,
    pub read_turn: u64,
    pub manual_unread: bool,
    #[serde(default)]
    pub failed: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(
    crate = "serde",
    tag = "type",
    rename_all = "lowercase",
    rename_all_fields = "camelCase"
)]
pub enum Action {
    Unread,
    Read { through_turn: u64 },
    Acknowledge { through_turn: u64 },
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Reading {
    pub ready: bool,
    pub records: Rc<BTreeMap<String, ReadRecord>>,
}

impl Reading {
    pub fn baseline(&mut self, records: impl IntoIterator<Item = ReadRecord>) {
        self.records = Rc::new(
            records
                .into_iter()
                .map(|record| (record.session_id.clone(), record))
                .collect(),
        );
        self.ready = true;
    }

    pub fn accept(&mut self, record: ReadRecord) -> bool {
        if !self.ready || self.records.get(&record.session_id) == Some(&record) {
            return false;
        }
        Rc::make_mut(&mut self.records).insert(record.session_id.clone(), record);
        true
    }

    pub fn disconnected(&mut self) {
        self.ready = false;
    }

    pub fn mark(&self, session_id: &str, unread: bool) -> Option<Action> {
        self.ready.then(|| {
            if unread {
                Action::Unread
            } else {
                Action::Read {
                    through_turn: self
                        .records
                        .get(session_id)
                        .map_or(0, |record| record.completed_turn),
                }
            }
        })
    }

    pub fn completion(&self, session_id: &str, viewed_open: bool) -> Completion {
        let mut result = Completion::default();
        if let Some(record) = self.records.get(session_id) {
            result.unread =
                record.manual_unread || !viewed_open && record.completed_turn > record.read_turn;
            result.failed = result.unread && record.failed;
        }
        result
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Completion {
    pub unread: bool,
    pub failed: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub session_id: String,
    pub action: Action,
}

#[derive(Default)]
pub struct Acknowledgements {
    selected: Option<String>,
    binding: Option<u64>,
    entered: Option<String>,
    attempted_turn: Option<u64>,
    pending: bool,
}

impl Acknowledgements {
    pub fn view(&mut self, session: Option<&str>, binding: Option<u64>, reading: &Reading) {
        if self.selected.as_deref() != session {
            self.selected = session.map(str::to_owned);
            self.entered = self.selected.clone();
            self.binding = binding;
            self.attempted_turn = None;
            self.reading_changed(reading);
        } else if self.binding != binding {
            self.binding = binding;
            self.attempted_turn = None;
        }
    }

    pub fn reading_changed(&mut self, reading: &Reading) {
        if reading.ready
            && self.entered.as_ref().is_some_and(|id| {
                !reading
                    .records
                    .get(id)
                    .is_some_and(|record| record.manual_unread)
            })
        {
            self.entered = None;
        }
    }

    pub fn focus_changed(&mut self) {
        self.attempted_turn = None;
    }

    pub fn after_frame(
        &mut self,
        reading: &Reading,
        visible: bool,
        open: bool,
        has_received_turn: impl FnOnce(u64) -> bool,
    ) -> Option<Request> {
        if !visible || !open || !reading.ready || self.binding.is_none() || self.pending {
            return None;
        }
        let session = self.selected.as_ref()?;
        let record = reading.records.get(session)?;
        let turn = record.completed_turn;
        let clear_manual = self.entered.as_ref() == Some(session);
        if self.attempted_turn == Some(turn)
            || (!clear_manual && turn <= record.read_turn)
            || (turn != 0 && !has_received_turn(turn))
        {
            return None;
        }
        self.attempted_turn = Some(turn);
        self.entered = None;
        self.pending = true;
        Some(Request {
            session_id: session.clone(),
            action: if clear_manual {
                Action::Read { through_turn: turn }
            } else {
                Action::Acknowledge { through_turn: turn }
            },
        })
    }

    pub fn settled(&mut self) {
        self.pending = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unread(manual: bool) -> ReadRecord {
        ReadRecord {
            session_id: "session".into(),
            completed_turn: 4,
            read_turn: 3,
            manual_unread: manual,
            failed: true,
        }
    }

    #[test]
    fn only_visible_loaded_content_clears_a_manual_reminder_on_entry() {
        let mut reading = Reading::default();
        reading.baseline([unread(true)]);
        let mut acknowledgements = Acknowledgements::default();
        acknowledgements.view(Some("session"), Some(1), &reading);
        assert!(
            acknowledgements
                .after_frame(&reading, false, true, |_| true)
                .is_none()
        );
        assert!(
            acknowledgements
                .after_frame(&reading, true, true, |_| false)
                .is_none()
        );
        let request = acknowledgements
            .after_frame(&reading, true, true, |turn| turn == 4)
            .unwrap();
        assert_eq!(request.action, Action::Read { through_turn: 4 });
        assert!(reading.completion("session", true).unread);
        acknowledgements.settled();
        acknowledgements.focus_changed();
        assert_eq!(
            acknowledgements
                .after_frame(&reading, true, true, |_| true)
                .unwrap()
                .action,
            Action::Acknowledge { through_turn: 4 }
        );
    }

    #[test]
    fn disconnection_retains_records_but_disables_writes_until_baseline() {
        let mut reading = Reading::default();
        reading.baseline([unread(false)]);
        let past = reading.records.clone();
        reading.disconnected();
        assert!(Rc::ptr_eq(&reading.records, &past));
        assert!(reading.mark("session", false).is_none());
        assert!(!reading.accept(unread(true)));
        assert_eq!(
            reading.completion("session", false),
            Completion {
                unread: true,
                failed: true
            }
        );
        assert_eq!(reading.completion("session", true), Completion::default());
        reading.baseline([]);
        assert_eq!(
            reading.mark("session", false),
            Some(Action::Read { through_turn: 0 })
        );
    }
}
