//! Client question-card registry and forwarding/reconciliation behavior from `client/index.ts`.
//!
//! The Cordis slot and Remote services are integration seams. This module owns
//! the card identity, reveal/hide/remove, tracked-request, review-card, and
//! projection reconciliation semantics in a transport-neutral form.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::sync::{Arc, Mutex, Weak};

use super::contract::{
    AbortSignal, PendingQuestion, QuestionAnswer, QuestionInteractionError, QuestionRpcChannel,
    QuestionSeat, UserQuestionState, create_waterfall_request,
};
use super::reply::QuestionReplyQuestion;

/// Publication face of the Session pending-interaction registry. The returned
/// closure withdraws one publication without ending the request.
pub trait PendingInteractionPublisher {
    fn publish(
        &mut self,
        pending: PendingQuestion,
        delegate: Arc<dyn Fn() + Send + Sync>,
    ) -> Box<dyn FnMut() + Send>;
}

struct MemoryPublication {
    pending: PendingQuestion,
    delegate: Arc<dyn Fn() + Send + Sync>,
}

#[derive(Default)]
struct MemoryPublisherState {
    next_id: u64,
    publications: HashMap<u64, MemoryPublication>,
}

/// In-memory publisher useful for tests and for the native shell adapter. It
/// keeps every publication until its exact unpublish closure runs; ordering of
/// `visible` is publication order, as in the Session registry.
#[derive(Clone, Default)]
pub struct MemoryPendingInteractionPublisher {
    state: Arc<Mutex<MemoryPublisherState>>,
}

impl MemoryPendingInteractionPublisher {
    pub fn visible(&self) -> Vec<PendingQuestion> {
        let state = self.state.lock().expect("memory publisher poisoned");
        let mut entries = state.publications.iter().collect::<Vec<_>>();
        entries.sort_by_key(|(id, _)| **id);
        entries
            .into_iter()
            .map(|(_, publication)| publication.pending.clone())
            .collect()
    }

    pub fn drain_delegate(&mut self) {
        let publications = std::mem::take(
            &mut self
                .state
                .lock()
                .expect("memory publisher poisoned")
                .publications,
        );
        for (_, publication) in publications {
            publication.pending.delegate();
            (publication.delegate)();
        }
    }
}

impl PendingInteractionPublisher for MemoryPendingInteractionPublisher {
    fn publish(
        &mut self,
        pending: PendingQuestion,
        delegate: Arc<dyn Fn() + Send + Sync>,
    ) -> Box<dyn FnMut() + Send> {
        let id = {
            let mut state = self.state.lock().expect("memory publisher poisoned");
            state.next_id += 1;
            let id = state.next_id;
            state
                .publications
                .insert(id, MemoryPublication { pending, delegate });
            id
        };
        let state = self.state.clone();
        Box::new(move || {
            state
                .lock()
                .expect("memory publisher poisoned")
                .publications
                .remove(&id);
        })
    }
}

struct QuestionCardEntry {
    pending: PendingQuestion,
    unpublish: Option<Box<dyn FnMut() + Send>>,
    tracked_requests: HashSet<u64>,
}

struct QuestionCardState {
    cards: HashMap<String, QuestionCardEntry>,
    sibling_keys: HashMap<String, Arc<Mutex<Vec<String>>>>,
    next_request: u64,
}

impl QuestionCardState {
    fn register_sibling(&mut self, session_id: &str, key: &str) -> Arc<Mutex<Vec<String>>> {
        let keys = self
            .sibling_keys
            .entry(session_id.to_owned())
            .or_insert_with(|| Arc::new(Mutex::new(Vec::new())))
            .clone();
        {
            let mut values = keys.lock().expect("question sibling keys poisoned");
            if !values.iter().any(|existing| existing == key) {
                values.push(key.to_owned());
            }
        }
        keys
    }

    fn unregister_sibling(&mut self, session_id: &str, key: &str) {
        if let Some(keys) = self.sibling_keys.get(session_id) {
            keys.lock()
                .expect("question sibling keys poisoned")
                .retain(|existing| existing != key);
        }
    }

    /// Withdraw publication state; invoking the closure happens after the state lock is dropped.
    fn take_unpublish(&mut self, key: &str) -> Option<Box<dyn FnMut() + Send>> {
        self.cards.get_mut(key)?.unpublish.take()
    }

    /// Exact removal operation shared by registry methods and review-card seats.
    fn remove_card(
        &mut self,
        key: &str,
    ) -> Option<(PendingQuestion, Option<Box<dyn FnMut() + Send>>)> {
        let entry = self.cards.remove(key)?;
        let session_id = entry.pending.session_id.clone();
        self.unregister_sibling(&session_id, key);
        Some((entry.pending, entry.unpublish))
    }
}

#[derive(Clone, Copy)]
enum SeatMode {
    Hide,
    Remove,
}

/// Seat callback installed before publication. Review cards remove themselves;
/// live tool-call cards merely leave the composer seat and remain reopenable.
struct RegistrySeat {
    state: Weak<Mutex<QuestionCardState>>,
    key: String,
    mode: SeatMode,
}

impl QuestionSeat for RegistrySeat {
    fn hide(&self) -> Result<(), QuestionInteractionError> {
        let Some(state) = self.state.upgrade() else {
            return Ok(());
        };
        let (closed, mut unpublish) = {
            let mut state = state.lock().expect("question cards poisoned");
            match self.mode {
                SeatMode::Hide => (None, state.take_unpublish(&self.key)),
                SeatMode::Remove => match state.remove_card(&self.key) {
                    Some((pending, unpublish)) => (Some(pending), unpublish),
                    None => (None, None),
                },
            }
        };
        if let Some(pending) = closed {
            pending.close();
        }
        if let Some(unpublish) = &mut unpublish {
            unpublish();
        }
        Ok(())
    }
}

/// Cards published to the Session pending-interaction registry, keyed by
/// `PendingQuestion.key`. A card outlives its seat: closing only unpublishes
/// it while its request remains answerable from the tool-call row.
pub struct QuestionCards<P: PendingInteractionPublisher> {
    state: Arc<Mutex<QuestionCardState>>,
    publisher: P,
}

impl<P: PendingInteractionPublisher> QuestionCards<P> {
    pub fn new(publisher: P) -> Self {
        Self {
            state: Arc::new(Mutex::new(QuestionCardState {
                cards: HashMap::new(),
                sibling_keys: HashMap::new(),
                next_request: 0,
            })),
            publisher,
        }
    }

    pub fn by_call_id(&self, session_id: &str, call_id: &str) -> Option<PendingQuestion> {
        self.state
            .lock()
            .expect("question cards poisoned")
            .cards
            .get(&PendingQuestion::key_of(session_id, call_id))
            .map(|entry| entry.pending.clone())
    }

    /// Observable state for one card while the registry owns it.
    pub fn source(&self, key: &str) -> Option<PendingQuestion> {
        self.state
            .lock()
            .expect("question cards poisoned")
            .cards
            .get(key)
            .map(|entry| entry.pending.clone())
    }

    pub fn values(&self) -> Vec<PendingQuestion> {
        self.state
            .lock()
            .expect("question cards poisoned")
            .cards
            .values()
            .map(|entry| entry.pending.clone())
            .collect()
    }

    /// Keys of every card registered for one Session.
    pub fn keys_for(&self, session_id: &str) -> Vec<String> {
        self.state
            .lock()
            .expect("question cards poisoned")
            .cards
            .values()
            .filter(|entry| entry.pending.session_id == session_id)
            .map(|entry| entry.pending.key.clone())
            .collect()
    }

    /// Return the card of a tool call, creating and publishing it when absent.
    /// A request without a call id always gets a fresh card.
    pub fn ensure(
        &mut self,
        session_id: &str,
        questions: Vec<super::contract::QuestionItem>,
        call_id: Option<String>,
    ) -> PendingQuestion {
        if let Some(call_id) = &call_id
            && let Some(existing) = self.by_call_id(session_id, call_id)
        {
            return existing;
        }
        let keys = self
            .state
            .lock()
            .expect("question cards poisoned")
            .sibling_keys
            .entry(session_id.to_owned())
            .or_insert_with(|| Arc::new(Mutex::new(Vec::new())))
            .clone();
        let sibling_keys = keys.clone();
        let pending = PendingQuestion::new(
            session_id,
            questions,
            call_id,
            Some(Arc::new(move || {
                sibling_keys
                    .lock()
                    .expect("question sibling keys poisoned")
                    .clone()
            })),
            None,
        );
        self.state
            .lock()
            .expect("question cards poisoned")
            .register_sibling(session_id, &pending.key);
        let created = pending.clone();
        self.create_card(pending);
        created
    }

    /// Publish one carrier into the composer seat and register the card that owns it.
    fn create_card(&mut self, pending: PendingQuestion) {
        let key = pending.key.clone();
        pending.attach_seat(Arc::new(RegistrySeat {
            state: Arc::downgrade(&self.state),
            key: key.clone(),
            mode: if pending.review.is_some() {
                SeatMode::Remove
            } else {
                SeatMode::Hide
            },
        }));
        let delegate_pending = pending.clone();
        let unpublish = self.publisher.publish(
            pending.clone(),
            Arc::new(move || delegate_pending.delegate()),
        );
        self.state
            .lock()
            .expect("question cards poisoned")
            .cards
            .insert(
                key,
                QuestionCardEntry {
                    pending,
                    unpublish: Some(unpublish),
                    tracked_requests: HashSet::new(),
                },
            );
    }

    /// Withdraw the panel from the composer seat; the request and countdown stand.
    pub fn hide(&mut self, key: &str) {
        let mut unpublish = self
            .state
            .lock()
            .expect("question cards poisoned")
            .take_unpublish(key);
        if let Some(unpublish) = &mut unpublish {
            unpublish();
        }
    }

    /// Publish the panel last, so it wins the seat against any other pending question.
    pub fn reveal_card(&mut self, key: &str) {
        let (pending, mut old) = {
            let mut state = self.state.lock().expect("question cards poisoned");
            let Some(entry) = state.cards.get_mut(key) else {
                return;
            };
            (entry.pending.clone(), entry.unpublish.take())
        };
        if let Some(old) = &mut old {
            old();
        }
        let delegate_pending = pending.clone();
        let mut republished = self
            .publisher
            .publish(pending, Arc::new(move || delegate_pending.delegate()));
        let mut state = self.state.lock().expect("question cards poisoned");
        if let Some(entry) = state.cards.get_mut(key) {
            entry.unpublish = Some(republished);
        } else {
            republished();
        }
    }

    /// Drop the card for good: the projection no longer lists its call.
    pub fn remove(&mut self, key: &str) {
        let removed = self
            .state
            .lock()
            .expect("question cards poisoned")
            .remove_card(key);
        if let Some((pending, mut unpublish)) = removed {
            pending.close();
            if let Some(unpublish) = &mut unpublish {
                unpublish();
            }
        }
    }

    /// Begin tracking one forwarded request through claim opening and waterfall settlement.
    pub fn track_request(&mut self, key: &str) -> u64 {
        let mut state = self.state.lock().expect("question cards poisoned");
        state.next_request += 1;
        let id = state.next_request;
        if let Some(entry) = state.cards.get_mut(key) {
            entry.tracked_requests.insert(id);
        }
        id
    }

    pub fn finish_request(&mut self, key: &str, request: u64) {
        if let Some(entry) = self
            .state
            .lock()
            .expect("question cards poisoned")
            .cards
            .get_mut(key)
        {
            entry.tracked_requests.remove(&request);
        }
    }

    pub fn has_request(&self, key: &str) -> bool {
        self.state
            .lock()
            .expect("question cards poisoned")
            .cards
            .get(key)
            .is_some_and(|entry| !entry.tracked_requests.is_empty())
    }

    /// Show the panel of one answerable tool call.
    pub fn reveal(&mut self, session_id: &str, call_id: &str) -> bool {
        let key = PendingQuestion::key_of(session_id, call_id);
        if self.source(&key).is_none() {
            return false;
        }
        self.reveal_card(&key);
        true
    }

    /// Show one settled tool call's recorded answers as a read-only card. A
    /// live card is never replaced by a stale copy of itself.
    pub fn review(
        &mut self,
        session_id: &str,
        call_id: &str,
        questions: Vec<super::contract::QuestionItem>,
        answers: Vec<super::contract::QuestionAnswerItem>,
    ) -> bool {
        if self.by_call_id(session_id, call_id).is_none() {
            let keys = self
                .state
                .lock()
                .expect("question cards poisoned")
                .sibling_keys
                .entry(session_id.to_owned())
                .or_insert_with(|| Arc::new(Mutex::new(Vec::new())))
                .clone();
            let sibling_keys = keys.clone();
            let pending = PendingQuestion::new(
                session_id,
                questions,
                Some(call_id.to_owned()),
                Some(Arc::new(move || {
                    sibling_keys
                        .lock()
                        .expect("question sibling keys poisoned")
                        .clone()
                })),
                Some(answers),
            );
            self.state
                .lock()
                .expect("question cards poisoned")
                .register_sibling(session_id, &pending.key);
            self.create_card(pending);
        }
        self.reveal(session_id, call_id)
    }

    /// Hand every live waterfall back at plugin teardown, including hidden cards.
    pub fn dispose(&mut self) {
        for pending in self.values() {
            pending.delegate();
            self.remove(&pending.key);
        }
    }
}

/// One active row of the Session `userQuestions` projection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActiveQuestionRow {
    pub session_id: String,
    pub call_id: String,
    pub questions: Vec<super::contract::QuestionItem>,
    pub state: UserQuestionState,
}

/// Mirror answerable projection rows onto cards. A submitted reply in the
/// durable Inbox removes the editable card until the reply is admitted or discarded.
pub fn reconcile_continued_questions<P, R>(
    cards: &mut QuestionCards<P>,
    rows: &[ActiveQuestionRow],
    queued_reply_call_ids: &HashSet<(String, String)>,
    rpc_for: R,
) where
    P: PendingInteractionPublisher,
    R: Fn(&str, &str) -> Arc<dyn QuestionRpcChannel>,
{
    let mut live = HashSet::new();
    for row in rows {
        if row.state == UserQuestionState::Continued
            && queued_reply_call_ids.contains(&(row.session_id.clone(), row.call_id.clone()))
        {
            continue;
        }
        let key = PendingQuestion::key_of(&row.session_id, &row.call_id);
        live.insert(key.clone());
        if row.state == UserQuestionState::Continued {
            let card = cards.ensure(
                &row.session_id,
                row.questions.clone(),
                Some(row.call_id.clone()),
            );
            card.attach_rpc(rpc_for(&row.session_id, &row.call_id));
            card.set_state(UserQuestionState::Continued);
        } else if let Some(card) = cards.by_call_id(&row.session_id, &row.call_id) {
            card.set_state(UserQuestionState::Open);
        }
    }
    let removable = cards
        .values()
        .into_iter()
        .filter(|pending| {
            pending.call_id.is_some()
                && pending.review.is_none()
                && !live.contains(&pending.key)
                && !cards.has_request(&pending.key)
                && !pending.has_waterfall()
        })
        .map(|pending| pending.key.clone())
        .collect::<Vec<_>>();
    for key in removable {
        cards.remove(&key);
    }
}

/// Present one forwarded request through its card until the waterfall settles.
/// This transport-neutral form covers the card/waterfall/delegation lifecycle;
/// the timed foreground-claim stream is supplied by the Remote adapter as the
/// already-computed `deadline` and delivery `signal`.
pub async fn answer_question_with_waterfall<P, N, F>(
    cards: &mut QuestionCards<P>,
    session_id: Option<String>,
    questions: Vec<super::contract::QuestionItem>,
    call_id: Option<String>,
    deadline: Option<u64>,
    signal: Option<&AbortSignal>,
    next: N,
) -> Result<QuestionAnswer, Arc<super::contract::QuestionWaterfallRejection>>
where
    P: PendingInteractionPublisher,
    N: FnOnce() -> F,
    F: Future<Output = QuestionAnswer>,
{
    let Some(session_id) = session_id else {
        return Ok(next().await);
    };
    let card = cards.ensure(&session_id, questions, call_id.clone());
    let key = card.key.clone();
    let tracked = cards.track_request(&key);
    let detach_card = card.clone();
    let request = create_waterfall_request(deadline, signal, move |channel| {
        detach_card.detach_waterfall(&channel);
    });
    // Cancellation may win while the channel is being created. As in the
    // oracle, an already-settled channel must never reach the card.
    if signal.is_none_or(|signal| !signal.is_aborted()) {
        card.attach_waterfall(request.channel.clone());
    }
    let outcome = request.result.await;
    let result = match outcome {
        Ok(answer) => Ok(answer),
        Err(reason) if super::contract::QuestionWaterfallRequest::is_delegation(&reason) => {
            Ok(next().await)
        }
        Err(reason) => Err(reason),
    };
    cards.finish_request(&key, tracked);
    // A blocking request without a call id is not in the projection; its card ends with its waterfall.
    if call_id.is_none() {
        cards.remove(&key);
    }
    result
}

/// Parsed transcript record used by tool-call rows to reopen a read-only panel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserQuestionRecord {
    pub questions: Vec<super::contract::QuestionItem>,
    pub answers: Vec<super::contract::QuestionAnswerItem>,
}

/// Re-export of the projection question type used by record construction adapters.
pub type RecordQuestion = QuestionReplyQuestion;

/// Error face used by Host-call adapters that unwrap Remote results.
pub fn unwrap_remote_result<T>(result: Result<T, String>) -> Result<T, QuestionInteractionError> {
    result.map_err(QuestionInteractionError::Remote)
}
