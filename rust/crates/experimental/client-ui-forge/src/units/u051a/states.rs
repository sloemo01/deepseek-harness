//! Session-list change-request state derivation, coalescing, and run state.
//!
//! The async service boundary is deliberately narrow: the host integration
//! supplies session listings, binding notifications, URL recognition, brief
//! polling, and durable storage. `StateRun` below is the exact ownership and
//! visibility state machine those callbacks drive.

use std::collections::{HashMap, HashSet};

use sha2::{Digest, Sha256};

use crate::units::u044::types::{
    ChangeRequestBrief, ChangeRequestRef, ChangeRequestState, ChecksRollup,
    ForgeChangeRequestListState, Mergeability,
};

pub use crate::units::u044::states::StateCoalescer;

/// Storage key of a change request URL: lowercase hex SHA-256.
pub fn stored_key(url: &str) -> String {
    hex::encode(Sha256::digest(url.as_bytes()))
}

/// Convert one provider brief into the compact row state persisted for session lists.
pub fn list_state_of(brief: &ChangeRequestBrief, url: &str) -> ForgeChangeRequestListState {
    ForgeChangeRequestListState {
        url: url.to_string(),
        number: brief.r#ref.number,
        title: brief.title.clone(),
        state: brief.state,
        draft: brief.draft,
        checks_rollup: brief.checks_rollup,
        review_decision: brief.review_decision,
        mergeability: brief.mergeability,
    }
}

/// Equality of the user-visible persisted fields, exactly the source updater's comparison.
pub fn same_state(
    left: Option<&ForgeChangeRequestListState>,
    right: &ForgeChangeRequestListState,
) -> bool {
    left.is_some_and(|left| {
        left.title == right.title
            && left.state == right.state
            && left.draft == right.draft
            && left.checks_rollup == right.checks_rollup
            && left.review_decision == right.review_decision
            && left.mergeability == right.mergeability
            && left.number == right.number
    })
}

/// The known-state hint passed to a brief poller.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChangeRequestKnownState {
    pub state: ChangeRequestState,
    pub mergeability: Mergeability,
    pub checks_rollup: ChecksRollup,
    pub fetched_at: u64,
}

/// One listed Session and the URLs of its visible bindings; `None` means they
/// are not known without loading the Session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListedSession {
    pub id: String,
    pub urls: Option<Vec<String>>,
}

/// Side effect the host binding layer must perform after a state-machine step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StateEffect {
    StartPoll {
        url: String,
        reference: ChangeRequestRef,
        known: Option<ChangeRequestKnownState>,
    },
    StopPoll {
        url: String,
    },
    StorePut {
        key: String,
        state: ForgeChangeRequestListState,
    },
    StoreDelete {
        key: String,
    },
    Publish {
        state: ForgeChangeRequestListState,
        sessions: Vec<String>,
    },
}

/// State of one run: stored and polled states, which Sessions bind what, and
/// which URLs currently have a poll. This mirrors `Run` in `states.ts`, with
/// service invocation represented as explicit effects.
#[derive(Clone, Debug, Default)]
pub struct StateRun {
    pub states: HashMap<String, ForgeChangeRequestListState>,
    pub sessions_of: HashMap<String, HashSet<String>>,
    pub urls_of: HashMap<String, HashSet<String>>,
    pub polls: HashSet<String>,
    pub read_at: HashMap<String, u64>,
    stopped: bool,
}

impl StateRun {
    /// Load every stored state by URL before subscriptions are bound.
    pub fn from_storage(states: impl IntoIterator<Item = ForgeChangeRequestListState>) -> Self {
        Self {
            states: states.into_iter().map(|s| (s.url.clone(), s)).collect(),
            ..Self::default()
        }
    }

    /// Apply the initial session listing and any binding updates received
    /// while it was read. Updates supersede the snapshot exactly as in the source.
    pub fn start(
        &mut self,
        listed: &[ListedSession],
        startup_updates: &HashMap<String, Vec<String>>,
        mut ref_of: impl FnMut(&str) -> Option<ChangeRequestRef>,
    ) -> Vec<StateEffect> {
        let mut effects = Vec::new();
        for session in listed {
            let urls = startup_updates
                .get(&session.id)
                .cloned()
                .or_else(|| session.urls.clone());
            if let Some(urls) = urls {
                effects.extend(self.bind(&session.id, &urls, &mut ref_of));
            }
        }
        for (id, urls) in startup_updates {
            if !listed.iter().any(|session| &session.id == id) {
                effects.extend(self.bind(id, urls, &mut ref_of));
            }
        }
        if listed.iter().any(|session| session.urls.is_none()) {
            return effects;
        }
        let urls: Vec<String> = self.states.keys().cloned().collect();
        for url in urls {
            if self.sessions_of.contains_key(&url) {
                continue;
            }
            self.states.remove(&url);
            self.read_at.remove(&url);
            effects.push(StateEffect::StoreDelete {
                key: stored_key(&url),
            });
        }
        effects
    }

    /// Bind one Session's currently visible URLs, starting/stopping polls at
    /// exactly the first/last binder. Newly visible stored states are publish effects.
    pub fn bind(
        &mut self,
        id: &str,
        urls: &[String],
        mut ref_of: impl FnMut(&str) -> Option<ChangeRequestRef>,
    ) -> Vec<StateEffect> {
        let mut effects = Vec::new();
        let next: HashSet<String> = urls.iter().cloned().collect();
        let previous = self.urls_of.get(id).cloned().unwrap_or_default();
        self.urls_of.insert(id.to_string(), next.clone());
        for url in previous.iter() {
            if next.contains(url) {
                continue;
            }
            if let Some(ids) = self.sessions_of.get_mut(url) {
                ids.remove(id);
                if ids.is_empty() {
                    self.sessions_of.remove(url);
                    if self.polls.remove(url) {
                        effects.push(StateEffect::StopPoll { url: url.clone() });
                    }
                }
            }
        }
        for url in next.iter() {
            if previous.contains(url) {
                continue;
            }
            let ids = self.sessions_of.entry(url.clone()).or_default();
            ids.insert(id.to_string());
            if let Some(state) = self.states.get(url) {
                effects.push(StateEffect::Publish {
                    state: state.clone(),
                    sessions: vec![id.to_string()],
                });
            }
            if self.polls.contains(url) {
                continue;
            }
            let Some(reference) = ref_of(url) else {
                continue;
            };
            let known = self.states.get(url).map(|state| ChangeRequestKnownState {
                state: state.state,
                mergeability: state.mergeability,
                checks_rollup: state.checks_rollup,
                fetched_at: self.read_at.get(url).copied().unwrap_or(0),
            });
            self.polls.insert(url.clone());
            effects.push(StateEffect::StartPoll {
                url: url.clone(),
                reference,
                known,
            });
        }
        effects
    }

    /// Settle one successful brief conversion. Duplicate user-visible states
    /// update no store and publish no frame, as in the source.
    pub fn settle(
        &mut self,
        url: &str,
        state: ForgeChangeRequestListState,
        fetched_at: u64,
    ) -> Vec<StateEffect> {
        self.read_at.insert(url.to_string(), fetched_at);
        if self.stopped || same_state(self.states.get(url), &state) {
            return Vec::new();
        }
        self.states.insert(url.to_string(), state.clone());
        let sessions = self
            .sessions_of
            .get(url)
            .map(|ids| {
                let mut ids: Vec<String> = ids.iter().cloned().collect();
                ids.sort();
                ids
            })
            .unwrap_or_default();
        vec![
            StateEffect::StorePut {
                key: stored_key(url),
                state: state.clone(),
            },
            StateEffect::Publish { state, sessions },
        ]
    }

    /// The known states of every change request bound by a Session the reader may read.
    pub fn visible(
        &self,
        mut allowed: impl FnMut(&str) -> bool,
    ) -> Vec<ForgeChangeRequestListState> {
        let mut states = Vec::new();
        for (url, ids) in &self.sessions_of {
            if ids.iter().any(|id| allowed(id))
                && let Some(state) = self.states.get(url)
            {
                states.push(state.clone());
            }
        }
        states.sort_by(|left, right| left.url.cmp(&right.url));
        states
    }

    pub fn stop(&mut self) -> Vec<StateEffect> {
        self.stopped = true;
        let mut urls: Vec<String> = self.polls.iter().cloned().collect();
        urls.sort();
        self.polls.clear();
        urls.into_iter()
            .map(|url| StateEffect::StopPoll { url })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u044::types::{
        ChangeRequestRef, ChecksRollup, ForgeRepository, Mergeability, ReviewDecision,
    };

    fn reference(number: u64) -> ChangeRequestRef {
        ChangeRequestRef {
            repository: ForgeRepository {
                forge: "github".into(),
                host: "github.com".into(),
                owner: "o".into(),
                name: "r".into(),
            },
            number,
        }
    }

    fn brief(number: u64, title: &str) -> ChangeRequestBrief {
        ChangeRequestBrief {
            r#ref: reference(number),
            url: format!("u{number}"),
            title: title.into(),
            state: ChangeRequestState::Open,
            draft: false,
            mergeability: Mergeability::Unknown,
            review_decision: ReviewDecision::None,
            checks_rollup: ChecksRollup::None,
        }
    }

    #[test]
    fn key_is_sha256() {
        assert_eq!(
            stored_key("abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn binding_starts_once_and_stops_at_last_unbind() {
        let mut run = StateRun::default();
        let url = "https://github.com/o/r/pull/1".to_string();
        let effects = run.bind("s1", &[url.clone()], |_| Some(reference(1)));
        assert!(matches!(
            effects.last(),
            Some(StateEffect::StartPoll { .. })
        ));
        assert!(
            run.bind("s2", &[url.clone()], |_| Some(reference(1)))
                .is_empty()
        );
        assert!(run.bind("s1", &[], |_| Some(reference(1))).is_empty());
        let stop = run.bind("s2", &[], |_| Some(reference(1)));
        assert_eq!(stop, vec![StateEffect::StopPoll { url }]);
    }

    #[test]
    fn settle_suppresses_duplicate_visible_state() {
        let mut run = StateRun::default();
        let url = "u1".to_string();
        run.bind("s1", &[url.clone()], |_| Some(reference(1)));
        let state = list_state_of(&brief(1, "title"), &url);
        let first = run.settle(&url, state.clone(), 10);
        assert_eq!(first.len(), 2);
        assert!(run.settle(&url, state, 20).is_empty());
        assert_eq!(run.read_at[&url], 20);
    }

    #[test]
    fn visibility_follows_allowed_sessions() {
        let mut run = StateRun::default();
        let url = "u1".to_string();
        run.bind("s1", &[url.clone()], |_| Some(reference(1)));
        let state = list_state_of(&brief(1, "title"), &url);
        run.settle(&url, state.clone(), 10);
        assert_eq!(run.visible(|id| id == "s1"), vec![state]);
        assert!(run.visible(|id| id == "other").is_empty());
    }
}
