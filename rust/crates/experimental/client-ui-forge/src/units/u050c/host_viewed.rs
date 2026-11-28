//! Viewed marks a code host keeps for a whole change request. The changes view
//! reads them with the diff and shows each mark the reader sets at once, while
//! the host saves it; a mark the host refuses returns to what the host keeps,
//! and a mark the host may have saved stays.
//!
//! The React oracle holds the reader's choices in hook state and settles writes
//! through promises; this port keeps the same reconciliation in a
//! platform-neutral state machine the native shell drives.

use std::collections::HashMap;

use super::viewed_files::ViewedMarks;
use crate::units::u044::types::{ForgeDiffFile, ForgeViewedFiles, ForgeViewedState};

/// The host's marks on the files of one diff, or why the view could not read them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HostViewed {
    Read {
        files: HashMap<String, ForgeViewedState>,
    },
    Failed {
        message: String,
    },
}

/// A loaded change request diff whose marks the host keeps.
pub struct HostViewedOwner {
    /// Binding URL of the change request.
    pub url: String,
    /// Head commit the diff and its marks were read at.
    pub head_sha: String,
    /// Files of the diff with the digest of each change.
    pub files: Vec<ForgeDiffFile>,
    /// The host's marks.
    pub viewed: HostViewed,
}

/// Why a mark the host did not save returned to its previous state, or why the
/// view cannot tell whether the host saved a mark it keeps showing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HostViewedFailure {
    Stale,
    Failed { message: String },
    Unknown { message: String },
}

/// Digest a dismissed mark records: no file change digests to it, so the file
/// reads as changed since it was viewed.
pub const DISMISSED: &str = "";

/// Identity of the marks a read holds: one change request at one head commit.
pub fn key_of(owner: &HostViewedOwner) -> String {
    format!("{}\n{}", owner.url, owner.head_sha)
}

/// Convert the host's marks of a diff to digests, with the reader's choices
/// taking the place of the host's.
pub fn host_marks_of(
    files: &[ForgeDiffFile],
    host: &HashMap<String, ForgeViewedState>,
    chosen: &HashMap<String, bool>,
) -> ViewedMarks {
    let mut marks = HashMap::new();
    for file in files {
        let state = match chosen.get(&file.path) {
            Some(choice) => Some(if *choice {
                ForgeViewedState::Viewed
            } else {
                ForgeViewedState::Unviewed
            }),
            None => host.get(&file.path).copied(),
        };
        match state {
            Some(ForgeViewedState::Viewed) => {
                marks.insert(file.path.clone(), file.digest.clone());
            }
            Some(ForgeViewedState::Dismissed) => {
                marks.insert(file.path.clone(), DISMISSED.to_string());
            }
            _ => {}
        }
    }
    marks
}

/// Convert a read of the host's marks to the state the view keeps for a diff
/// read at `head_sha`. `None` result models chosen commits, which the host
/// keeps no marks for, and a null value models the browser keeping them instead.
pub fn host_viewed_of(
    result: Option<&Result<Option<ForgeViewedFiles>, String>>,
    head_sha: &str,
) -> Option<HostViewed> {
    match result? {
        Err(message) => Some(HostViewed::Failed {
            message: message.clone(),
        }),
        Ok(None) => None,
        Ok(Some(value)) if value.head_sha == head_sha => Some(HostViewed::Read {
            files: value.files.clone(),
        }),
        // The diff and the marks were read at two heads, so neither matches the other.
        Ok(Some(value)) => Some(HostViewed::Failed {
            message: format!(
                "viewed marks were read at {}, the diff at {head_sha}",
                value.head_sha
            ),
        }),
    }
}

/// The reader's mark of one file over the host's. It applies to every read of
/// its change request and head while its write is in flight, and once settled
/// only to the read shown when it settled, which may not hold it yet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    pub viewed: bool,
    /// Identity (`key_of`) of the read shown when the write started or settled.
    pub read_key: String,
    pub saving: bool,
}

/// The reader's marks of one change request at one head, by path.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HostViewedChoices {
    pub key: Option<String>,
    pub files: HashMap<String, Choice>,
}

/// What a settled write does with the choice.
pub enum Settlement {
    /// The host confirmed or may have saved the mark; the choice stays for the read shown now.
    Confirmed { viewed: bool },
    /// The host refused the mark; the choice returns to its previous state, or drops without one.
    Refused { previous: Option<bool> },
}

impl HostViewedChoices {
    /// Choices applying to a read: in-flight writes of this key, and settled
    /// ones whose read is still shown.
    pub fn applying<'a>(&'a self, key: &str, owner_key: &str) -> HashMap<String, &'a Choice> {
        let mut applying = HashMap::new();
        if self.key.as_deref() != Some(key) {
            return applying;
        }
        for (path, choice) in &self.files {
            if choice.saving || choice.read_key == owner_key {
                applying.insert(path.clone(), choice);
            }
        }
        applying
    }

    /// Start a write: records the reader's mark at once. Returns false, changing
    /// nothing, while the file's previous write is in flight.
    pub fn begin_mark(&mut self, key: &str, owner_key: &str, path: &str, viewed: bool) -> bool {
        if self
            .applying(key, owner_key)
            .get(path)
            .is_some_and(|choice| choice.saving)
        {
            return false;
        }
        if self.key.as_deref() != Some(key) {
            self.key = Some(key.to_string());
            self.files.clear();
        }
        self.files.insert(
            path.to_string(),
            Choice {
                viewed,
                read_key: owner_key.to_string(),
                saving: true,
            },
        );
        true
    }

    /// The mark a file had before its write, for the refusal rollback.
    pub fn previous_of(&self, key: &str, owner_key: &str, path: &str) -> Option<bool> {
        self.applying(key, owner_key)
            .get(path)
            .map(|choice| choice.viewed)
    }

    /// Settle the write of `path` at `key`: keep the confirmed or previous mark
    /// for the read shown now, or drop the choice. `shown_key` is the key of
    /// the read the view shows as the write settles.
    pub fn settle(&mut self, key: &str, path: &str, outcome: &Settlement, shown_key: &str) {
        if self.key.as_deref() != Some(key) {
            return;
        }
        match outcome {
            Settlement::Confirmed { viewed } => {
                self.files.insert(
                    path.to_string(),
                    Choice {
                        viewed: *viewed,
                        read_key: shown_key.to_string(),
                        saving: false,
                    },
                );
            }
            Settlement::Refused { previous } => match previous {
                Some(viewed) => {
                    self.files.insert(
                        path.to_string(),
                        Choice {
                            viewed: *viewed,
                            read_key: shown_key.to_string(),
                            saving: false,
                        },
                    );
                }
                None => {
                    self.files.remove(path);
                }
            },
        }
    }
}

/// Classify the failure of a write by the host's error, mirroring the oracle's
/// settlement: an unknown action keeps the mark and tells the reader to check,
/// a stale head rolls back without a message, and any other failure rolls back
/// with the host's message.
pub fn failure_of(code: &str, message: &str) -> (bool, HostViewedFailure) {
    if code == "forgePanel/action-unknown" {
        (
            true,
            HostViewedFailure::Unknown {
                message: message.to_string(),
            },
        )
    } else if code == "forgePanel/stale-head" {
        (false, HostViewedFailure::Stale)
    } else {
        (
            false,
            HostViewedFailure::Failed {
                message: message.to_string(),
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u044::types::{ForgeDiffStatus, ForgeFileLayer};

    fn file(path: &str) -> ForgeDiffFile {
        ForgeDiffFile {
            path: path.into(),
            previous_path: None,
            status: ForgeDiffStatus::Modified,
            binary: false,
            oversized: false,
            untracked: false,
            additions: 1,
            deletions: 0,
            hunks: vec![],
            layer: ForgeFileLayer::Implementation,
            digest: format!("digest-{path}"),
        }
    }

    #[test]
    fn host_marks_read_states_and_choices() {
        let files = vec![file("a"), file("b"), file("c")];
        let mut host = HashMap::new();
        host.insert("a".to_string(), ForgeViewedState::Viewed);
        host.insert("b".to_string(), ForgeViewedState::Dismissed);
        host.insert("c".to_string(), ForgeViewedState::Unviewed);
        let marks = host_marks_of(&files, &host, &HashMap::new());
        assert_eq!(marks.get("a").map(String::as_str), Some("digest-a"));
        assert_eq!(marks.get("b").map(String::as_str), Some(DISMISSED));
        assert!(!marks.contains_key("c"));
        let chosen: HashMap<String, bool> = [("c".to_string(), true), ("a".to_string(), false)]
            .into_iter()
            .collect();
        let marks = host_marks_of(&files, &host, &chosen);
        assert_eq!(marks.get("c").map(String::as_str), Some("digest-c"));
        assert!(!marks.contains_key("a"));
    }

    #[test]
    fn read_at_wrong_head_fails() {
        let value = ForgeViewedFiles {
            head_sha: "h1".into(),
            files: HashMap::new(),
            truncated: false,
        };
        let read = Ok(Some(value));
        assert!(matches!(
            host_viewed_of(Some(&read), "h1"),
            Some(HostViewed::Read { .. })
        ));
        match host_viewed_of(Some(&read), "h2") {
            Some(HostViewed::Failed { message }) => {
                assert_eq!(message, "viewed marks were read at h1, the diff at h2")
            }
            other => panic!("expected failure, got {other:?}"),
        }
        assert!(host_viewed_of(None, "h1").is_none());
        assert!(host_viewed_of(Some(&Ok(None)), "h1").is_none());
        assert!(matches!(
            host_viewed_of(Some(&Err("down".to_string())), "h1"),
            Some(HostViewed::Failed { .. })
        ));
    }

    #[test]
    fn in_flight_write_locks_and_settles() {
        let mut choices = HostViewedChoices::default();
        assert!(choices.begin_mark("k", "k", "a", true));
        assert!(!choices.begin_mark("k", "k", "a", false));
        choices.settle("k", "a", &Settlement::Confirmed { viewed: true }, "k");
        assert!(choices.begin_mark("k", "k", "a", false));
    }

    #[test]
    fn new_key_drops_choices_of_other_read() {
        let mut choices = HostViewedChoices::default();
        choices.begin_mark("k1", "k1", "a", true);
        choices.begin_mark("k2", "k2", "b", false);
        assert!(!choices.files.contains_key("a"));
        assert!(choices.files.contains_key("b"));
    }

    #[test]
    fn settled_choice_applies_only_to_its_read() {
        let mut choices = HostViewedChoices::default();
        choices.begin_mark("k", "read1", "a", true);
        choices.settle("k", "a", &Settlement::Confirmed { viewed: true }, "read1");
        assert!(choices.applying("k", "read1").contains_key("a"));
        assert!(!choices.applying("k", "read2").contains_key("a"));
    }

    #[test]
    fn refusal_restores_previous_or_drops() {
        let mut choices = HostViewedChoices::default();
        choices.begin_mark("k", "k", "a", true);
        choices.settle("k", "a", &Settlement::Refused { previous: None }, "k");
        assert!(!choices.files.contains_key("a"));
        choices.begin_mark("k", "k", "b", true);
        choices.settle(
            "k",
            "b",
            &Settlement::Refused {
                previous: Some(false),
            },
            "k",
        );
        assert_eq!(choices.files["b"].viewed, false);
        assert!(!choices.files["b"].saving);
    }

    #[test]
    fn failure_classification() {
        assert_eq!(
            failure_of("forgePanel/stale-head", "m").1,
            HostViewedFailure::Stale
        );
        assert_eq!(
            failure_of("forgePanel/action-unknown", "check").1,
            HostViewedFailure::Unknown {
                message: "check".into()
            }
        );
        assert_eq!(
            failure_of("other", "down").1,
            HostViewedFailure::Failed {
                message: "down".into()
            }
        );
    }
}
