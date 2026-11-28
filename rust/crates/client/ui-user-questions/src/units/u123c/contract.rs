//! Pending-question domain contract migrated from `client/contract/slots.ts`.
//!
//! The module is platform-neutral: it owns the answer encoding, plan-review
//! narrowing, waterfall settlement, foreground countdown state machine, and
//! card snapshots. GPUI and transport adapters attach at the trait seams
//! rather than duplicating these rules.

use std::collections::HashMap;
use std::error::Error;
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use dsh_prelude::futures::FutureExt;
use dsh_prelude::futures::future::{BoxFuture, Shared};
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::tokio;

/// One selectable answer offered to the user.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuestionOption {
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// Metadata for human recognition on an approval intent. Never an authorization identity.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalSubject {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
}

/// Caller-localized fixed approval copy. The first English entry is mandatory.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalLocalizedText {
    #[serde(flatten)]
    pub values: HashMap<String, String>,
}

/// Fixed approval presentation strings, keyed by locale tag.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalDisplay {
    pub question: ApprovalLocalizedText,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<ApprovalLocalizedText>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approve: Option<ApprovalLocalizedText>,
}

/// Presentation intent declared by the asker. The wire encoding is TypeScript's
/// tagged union: a `kind` discriminator plus the variant's own fields.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum QuestionIntent {
    #[serde(rename = "plan-review")]
    PlanReview {
        approve: String,
        #[serde(rename = "callId", default, skip_serializing_if = "Option::is_none")]
        call_id: Option<String>,
    },
    #[serde(rename = "approval")]
    Approval {
        approve: String,
        reject: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        always: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        subject: Option<ApprovalSubject>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        display: Option<ApprovalDisplay>,
    },
}

/// One question in an `ask_user_question` request.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuestionItem {
    pub id: String,
    pub question: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub header: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<QuestionOption>,
    #[serde(rename = "multiSelect", default)]
    pub multi_select: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub intent: Option<QuestionIntent>,
}

/// Answer to one question.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuestionAnswerItem {
    pub id: String,
    #[serde(default)]
    pub selected: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom: Option<String>,
}

/// One structured answer batch covering every question of the request.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuestionAnswer {
    pub answers: Vec<QuestionAnswerItem>,
}

/// Projection state of one answerable question.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UserQuestionState {
    #[default]
    Open,
    Continued,
}

/// A request narrowed to the plan-review presentation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlanReview {
    pub id: String,
    pub question: String,
    pub plan: String,
    pub call_id: Option<String>,
    pub approve: QuestionOption,
    pub decline: Option<QuestionOption>,
}

/// Narrow a batch to the one renderable plan review. Batches with several
/// questions, multi-select, a missing plan detail, no verbatim approve option,
/// or more than one alternative deliberately remain in the generic flow.
pub fn plan_review_of(questions: &[QuestionItem]) -> Option<PlanReview> {
    let [question] = questions else { return None };
    let Some(QuestionIntent::PlanReview { approve, call_id }) = &question.intent else {
        return None;
    };
    if question.multi_select || question.options.len() > 2 {
        return None;
    }
    let approve_option = question
        .options
        .iter()
        .find(|option| option.label == *approve)?
        .clone();
    let decline = question
        .options
        .iter()
        .find(|option| option.label != *approve)
        .cloned();
    Some(PlanReview {
        id: question.id.clone(),
        question: question.question.clone(),
        plan: question.detail.clone()?,
        call_id: call_id.clone(),
        approve: approve_option,
        decline,
    })
}

/// Rejection codes a Client returns through the waterfall; the wire preserves
/// both the `UserQuestionError` name and this machine-readable code.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum QuestionRejectionCode {
    #[serde(rename = "ASK_ABORTED")]
    AskAborted,
    #[serde(rename = "ASK_CANCELLED")]
    AskCancelled,
    #[serde(rename = "ASK_TIMED_OUT")]
    AskTimedOut,
}

impl QuestionRejectionCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AskAborted => "ASK_ABORTED",
            Self::AskCancelled => "ASK_CANCELLED",
            Self::AskTimedOut => "ASK_TIMED_OUT",
        }
    }

    pub fn message(self) -> &'static str {
        match self {
            Self::AskAborted => "ask_user_question was aborted before the user answered",
            Self::AskCancelled => "the user cancelled ask_user_question",
            Self::AskTimedOut => "ask_user_question timed out before the user answered",
        }
    }
}

/// Wire-shaped user-question rejection.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserQuestionError {
    pub name: String,
    pub code: QuestionRejectionCode,
    pub message: String,
}

impl UserQuestionError {
    pub fn new(code: QuestionRejectionCode) -> Self {
        Self {
            name: "UserQuestionError".to_owned(),
            code,
            message: code.message().to_owned(),
        }
    }
}

impl fmt::Display for UserQuestionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl Error for UserQuestionError {}

/// A waterfall either rejected with the public wire shape or was delegated to
/// the next listener. Delegation is deliberately distinguishable from every
/// user-visible rejection, just like the TypeScript private symbol.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum QuestionWaterfallRejection {
    UserQuestion(UserQuestionError),
    Delegated,
}

impl fmt::Display for QuestionWaterfallRejection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UserQuestion(error) => error.fmt(f),
            Self::Delegated => f.write_str("pending question delegated"),
        }
    }
}

impl Error for QuestionWaterfallRejection {}

pub type WaterfallOutcome = Result<QuestionAnswer, Arc<QuestionWaterfallRejection>>;
pub type WaterfallResult = Shared<BoxFuture<'static, WaterfallOutcome>>;

#[derive(Default)]
struct AbortState {
    aborted: bool,
    next_id: u64,
    listeners: HashMap<u64, Arc<dyn Fn() + Send + Sync>>,
}

/// Small native equivalent of the delivery-lifetime `AbortSignal` used by the
/// Remote waterfall contract. It supports immediate and exactly-once listeners.
#[derive(Clone, Default)]
pub struct AbortSignal {
    state: Arc<Mutex<AbortState>>,
}

impl AbortSignal {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn aborted() -> Self {
        let signal = Self::new();
        signal.abort();
        signal
    }

    pub fn is_aborted(&self) -> bool {
        self.state.lock().expect("abort signal poisoned").aborted
    }

    pub fn abort(&self) {
        let listeners = {
            let mut state = self.state.lock().expect("abort signal poisoned");
            if state.aborted {
                return;
            }
            state.aborted = true;
            std::mem::take(&mut state.listeners)
        };
        for (_, listener) in listeners {
            listener();
        }
    }

    pub fn on_abort(&self, listener: impl Fn() + Send + Sync + 'static) -> AbortRegistration {
        let listener = Arc::new(listener);
        let (id, already) = {
            let mut state = self.state.lock().expect("abort signal poisoned");
            if state.aborted {
                (0, true)
            } else {
                state.next_id += 1;
                let id = state.next_id;
                state.listeners.insert(id, listener.clone());
                (id, false)
            }
        };
        if already {
            listener();
        }
        AbortRegistration {
            signal: self.clone(),
            id,
        }
    }

    fn unregister(&self, id: u64) {
        if id != 0 {
            self.state
                .lock()
                .expect("abort signal poisoned")
                .listeners
                .remove(&id);
        }
    }
}

pub struct AbortRegistration {
    signal: AbortSignal,
    id: u64,
}

impl Drop for AbortRegistration {
    fn drop(&mut self) {
        self.signal.unregister(self.id);
    }
}

struct WaterfallState {
    sender: Option<dsh_prelude::tokio::sync::oneshot::Sender<WaterfallOutcome>>,
    settled: bool,
    abort_registration: Option<AbortRegistration>,
}

struct WaterfallShared {
    state: Mutex<WaterfallState>,
    on_settle: Arc<dyn Fn(QuestionWaterfallChannel) + Send + Sync>,
}

/// One live Host waterfall attached to a card; it settles once and then detaches.
#[derive(Clone)]
pub struct QuestionWaterfallChannel {
    shared: Arc<WaterfallShared>,
    pub deadline: Option<u64>,
}

impl QuestionWaterfallChannel {
    fn finish(&self, outcome: WaterfallOutcome) {
        let (sender, registration) = {
            let mut state = self.shared.state.lock().expect("waterfall poisoned");
            if state.settled {
                return;
            }
            state.settled = true;
            (state.sender.take(), state.abort_registration.take())
        };
        drop(registration);
        if let Some(sender) = sender {
            let _ = sender.send(outcome);
        }
        (self.shared.on_settle)(self.clone());
    }

    /// Resolve the Host waterfall with the whole answer batch.
    pub fn resolve(&self, answer: QuestionAnswer) {
        self.finish(Ok(answer));
    }

    /// Reject the Host waterfall with a user-driven wire-preserved code.
    pub fn reject(&self, code: QuestionRejectionCode) {
        debug_assert_ne!(code, QuestionRejectionCode::AskAborted);
        self.finish(Err(Arc::new(QuestionWaterfallRejection::UserQuestion(
            UserQuestionError::new(code),
        ))));
    }

    fn reject_aborted(&self) {
        self.finish(Err(Arc::new(QuestionWaterfallRejection::UserQuestion(
            UserQuestionError::new(QuestionRejectionCode::AskAborted),
        ))));
    }

    /// Hand the request to the next waterfall listener.
    pub fn delegate(&self) {
        self.finish(Err(Arc::new(QuestionWaterfallRejection::Delegated)));
    }

    pub fn is_settled(&self) -> bool {
        self.shared
            .state
            .lock()
            .expect("waterfall poisoned")
            .settled
    }
}

/// One waterfall request as the Remote Event listener awaits it.
pub struct QuestionWaterfallRequest {
    pub channel: QuestionWaterfallChannel,
    /// Outcome returned to the Host: the answer, a wire-preserved rejection, or delegation.
    pub result: WaterfallResult,
}

impl QuestionWaterfallRequest {
    /// Test whether a rejection asks the listener to call `next()`.
    pub fn is_delegation(reason: &QuestionWaterfallRejection) -> bool {
        matches!(reason, QuestionWaterfallRejection::Delegated)
    }
}

/// Create the deferred one Remote Event listener settles through a card. The
/// signal ends the channel with `ASK_ABORTED`; settlement is exactly once and
/// `on_settle` runs after the outcome is published.
pub fn create_waterfall_request(
    deadline: Option<u64>,
    signal: Option<&AbortSignal>,
    on_settle: impl Fn(QuestionWaterfallChannel) + Send + Sync + 'static,
) -> QuestionWaterfallRequest {
    let (sender, receiver) = tokio::sync::oneshot::channel();
    let shared = Arc::new(WaterfallShared {
        state: Mutex::new(WaterfallState {
            sender: Some(sender),
            settled: false,
            abort_registration: None,
        }),
        on_settle: Arc::new(on_settle),
    });
    let channel = QuestionWaterfallChannel {
        shared: shared.clone(),
        deadline,
    };
    if let Some(signal) = signal {
        let abort_channel = channel.clone();
        let registration = signal.on_abort(move || abort_channel.reject_aborted());
        let mut state = shared.state.lock().expect("waterfall poisoned");
        if state.settled {
            drop(registration);
        } else {
            state.abort_registration = Some(registration);
        }
    }
    let result = receiver
        .map(|output| match output {
            Ok(outcome) => outcome,
            Err(_) => Err(Arc::new(QuestionWaterfallRejection::UserQuestion(
                UserQuestionError::new(QuestionRejectionCode::AskAborted),
            ))),
        })
        .boxed()
        .shared();
    QuestionWaterfallRequest { channel, result }
}

/// Countdown/wait presentation read by every mounted presentation of one question.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum QuestionWaitState {
    Counting,
    Focused,
    Editing,
    Waiting,
    Continued,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuestionCountdown {
    #[serde(rename = "remainingMs")]
    pub remaining_ms: u64,
    pub running: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum QuestionAnswerChannel {
    Waterfall,
    Rpc,
    None,
}

/// Reactive card state read by every mounted presentation of one question.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuestionCardSnapshot {
    pub state: UserQuestionState,
    #[serde(rename = "waitState")]
    pub wait_state: QuestionWaitState,
    pub countdown: Option<QuestionCountdown>,
    pub channel: QuestionAnswerChannel,
    pub closed: bool,
}

/// Remote answer path of a continued question.
pub trait QuestionRpcChannel: Send + Sync {
    /// Steer the answer into the agent; false means the question is no longer continued.
    fn answer<'a>(
        &'a self,
        answer: QuestionAnswer,
    ) -> Pin<Box<dyn Future<Output = Result<bool, QuestionInteractionError>> + Send + 'a>>;
}

/// Composer seat a card occupies while visible.
pub trait QuestionSeat: Send + Sync {
    fn hide(&self) -> Result<(), QuestionInteractionError>;
}

/// Errors surfaced synchronously by answer/cancel operations.
#[derive(Clone, Debug, PartialEq, Eq, dsh_prelude::thiserror::Error)]
pub enum QuestionInteractionError {
    #[error("no channel accepts an answer yet")]
    NoAnswerChannel,
    #[error("this question is no longer answerable")]
    NotAnswerable,
    #[error("no channel accepts a cancellation yet")]
    NoCancellationChannel,
    #[error("pending question settlement failed")]
    SettlementFailed,
    #[error("pending question hide failed")]
    HideFailed,
    #[error("pending question cancellation failed")]
    CancellationFailed,
    #[error("{0}")]
    Remote(String),
}

/// Presentation discriminator used by Session pending-interaction consumers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PendingQuestionKind {
    Question,
    PlanReview,
}

/// What closing the panel does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum QuestionDismissal {
    Hide,
    Cancel,
}

struct PendingQuestionMutable {
    state: UserQuestionState,
    waterfall: Option<QuestionWaterfallChannel>,
    rpc: Option<Arc<dyn QuestionRpcChannel>>,
    seat: Option<Arc<dyn QuestionSeat>>,
    timed_wait: bool,
    deadline: Option<u64>,
    remaining_ms: Option<u64>,
    focused: bool,
    engaged: bool,
    held: bool,
    closed: bool,
    snapshot: QuestionCardSnapshot,
    listeners: HashMap<u64, Arc<dyn Fn() + Send + Sync>>,
    next_listener: u64,
    timer: Option<tokio::task::JoinHandle<()>>,
}

static UNNAMED_QUESTION_PREFIX: OnceLock<String> = OnceLock::new();
static NEXT_QUESTION_KEY: AtomicU64 = AtomicU64::new(0);

fn epoch_ms_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(u128::from(u64::MAX)) as u64
}

fn unnamed_prefix() -> &'static str {
    UNNAMED_QUESTION_PREFIX.get_or_init(|| dsh_prelude::uuid::Uuid::new_v4().simple().to_string())
}

/// One answerable Client card. Cards keyed by tool call are shared by the
/// forwarded waterfall and the Session projection; dynamic state is interior
/// and snapshots are stable between publishes.
#[derive(Clone)]
pub struct PendingQuestion {
    pub kind: PendingQuestionKind,
    pub key: String,
    pub session_id: String,
    pub questions: Arc<Vec<QuestionItem>>,
    pub call_id: Option<String>,
    pub review: Option<Arc<Vec<QuestionAnswerItem>>>,
    pub dismissal: QuestionDismissal,
    siblings: Option<Arc<dyn Fn() -> Vec<String> + Send + Sync>>,
    inner: Arc<Mutex<PendingQuestionMutable>>,
}

impl PendingQuestion {
    pub fn new(
        session_id: impl Into<String>,
        questions: Vec<QuestionItem>,
        call_id: Option<String>,
        siblings: Option<Arc<dyn Fn() -> Vec<String> + Send + Sync>>,
        review: Option<Vec<QuestionAnswerItem>>,
    ) -> Self {
        let session_id = session_id.into();
        let kind = if plan_review_of(&questions).is_some() {
            PendingQuestionKind::PlanReview
        } else {
            PendingQuestionKind::Question
        };
        let key = match &call_id {
            Some(call_id) => Self::key_of(&session_id, call_id),
            None => {
                let next = NEXT_QUESTION_KEY.fetch_add(1, Ordering::Relaxed) + 1;
                format!("question:{}:{next}", unnamed_prefix())
            }
        };
        let dismissal = if call_id.is_some() {
            QuestionDismissal::Hide
        } else {
            QuestionDismissal::Cancel
        };
        let inner = Arc::new(Mutex::new(PendingQuestionMutable {
            state: UserQuestionState::Open,
            waterfall: None,
            rpc: None,
            seat: None,
            timed_wait: false,
            deadline: None,
            remaining_ms: None,
            focused: false,
            engaged: false,
            held: false,
            closed: false,
            snapshot: QuestionCardSnapshot {
                state: UserQuestionState::Open,
                wait_state: QuestionWaitState::Counting,
                countdown: None,
                channel: QuestionAnswerChannel::None,
                closed: false,
            },
            listeners: HashMap::new(),
            next_listener: 0,
            timer: None,
        }));
        let card = Self {
            kind,
            key,
            session_id,
            questions: Arc::new(questions),
            call_id,
            review: review.map(Arc::new),
            dismissal,
            siblings,
            inner,
        };
        card.publish();
        card
    }

    /// Card key of a tool call, shared by every source that names one.
    pub fn key_of(session_id: &str, call_id: &str) -> String {
        format!("question:{session_id}:{call_id}")
    }

    /// Draft keys that are still live in this Session, this card included.
    pub fn live_keys(&self) -> Vec<String> {
        self.siblings
            .as_ref()
            .map_or_else(|| vec![self.key.clone()], |keys| keys())
    }

    /// Subscribe to card state changes. The returned closure unsubscribes.
    pub fn subscribe(
        &self,
        listener: impl Fn() + Send + Sync + 'static,
    ) -> impl FnOnce() + 'static {
        let id = {
            let mut inner = self.inner.lock().expect("pending question poisoned");
            inner.next_listener += 1;
            let id = inner.next_listener;
            inner.listeners.insert(id, Arc::new(listener));
            id
        };
        let inner = self.inner.clone();
        move || {
            inner
                .lock()
                .expect("pending question poisoned")
                .listeners
                .remove(&id);
        }
    }

    /// Read the stable current card state.
    pub fn snapshot(&self) -> QuestionCardSnapshot {
        self.inner
            .lock()
            .expect("pending question poisoned")
            .snapshot
            .clone()
    }

    /// Alias matching the observable-source contract used by keyed hooks.
    pub fn get_snapshot(&self) -> QuestionCardSnapshot {
        self.snapshot()
    }

    fn make_snapshot(inner: &PendingQuestionMutable, now: u64) -> QuestionCardSnapshot {
        let channel = if inner.waterfall.is_some() {
            QuestionAnswerChannel::Waterfall
        } else if inner.state == UserQuestionState::Continued && inner.rpc.is_some() {
            QuestionAnswerChannel::Rpc
        } else {
            QuestionAnswerChannel::None
        };
        let wait_state = if inner.state == UserQuestionState::Continued {
            QuestionWaitState::Continued
        } else if inner.held {
            QuestionWaitState::Waiting
        } else if inner.engaged {
            QuestionWaitState::Editing
        } else if inner.focused {
            QuestionWaitState::Focused
        } else {
            QuestionWaitState::Counting
        };
        QuestionCardSnapshot {
            state: inner.state,
            wait_state,
            countdown: inner.timed_wait.then(|| QuestionCountdown {
                remaining_ms: inner.deadline.map_or_else(
                    || inner.remaining_ms.unwrap_or(0),
                    |deadline| deadline.saturating_sub(now),
                ),
                running: inner.deadline.is_some(),
            }),
            channel,
            closed: inner.closed,
        }
    }

    fn publish(&self) {
        let listeners = {
            let mut inner = self.inner.lock().expect("pending question poisoned");
            inner.snapshot = Self::make_snapshot(&inner, epoch_ms_now());
            inner.listeners.values().cloned().collect::<Vec<_>>()
        };
        self.reschedule();
        for listener in listeners {
            listener();
        }
    }

    /// Own the countdown outside the mounted component: hiding the panel must
    /// not stop the request from timing out. When no tokio runtime is present
    /// the same state machine remains available through `tick`.
    fn reschedule(&self) {
        enum Action {
            None,
            Abort(tokio::task::JoinHandle<()>),
            Spawn,
        }
        let action = {
            let mut inner = self.inner.lock().expect("pending question poisoned");
            let wanted = inner.deadline.is_some() && !inner.closed;
            if wanted == inner.timer.is_some() {
                Action::None
            } else if wanted {
                Action::Spawn
            } else {
                inner.timer.take().map_or(Action::None, Action::Abort)
            }
        };
        match action {
            Action::None => {}
            Action::Abort(timer) => timer.abort(),
            Action::Spawn => {
                let Ok(handle) = tokio::runtime::Handle::try_current() else {
                    return;
                };
                let card = self.clone();
                let timer = handle.spawn(async move {
                    let start = tokio::time::Instant::now() + Duration::from_secs(1);
                    let mut interval = tokio::time::interval_at(start, Duration::from_secs(1));
                    loop {
                        interval.tick().await;
                        if !card.tick_now() {
                            break;
                        }
                    }
                });
                let mut inner = self.inner.lock().expect("pending question poisoned");
                if inner.deadline.is_some() && !inner.closed && inner.timer.is_none() {
                    inner.timer = Some(timer);
                } else {
                    timer.abort();
                }
            }
        }
    }

    /// Advance the countdown explicitly. Returns whether an active deadline remains.
    pub fn tick(&self, now: u64) -> bool {
        let expired = {
            let inner = self.inner.lock().expect("pending question poisoned");
            inner.deadline.is_some_and(|deadline| now >= deadline)
        };
        if expired {
            self.timeout();
        } else {
            self.publish();
        }
        self.inner
            .lock()
            .expect("pending question poisoned")
            .deadline
            .is_some()
    }

    pub fn tick_now(&self) -> bool {
        self.tick(epoch_ms_now())
    }

    /// Attach the live waterfall of a forwarded request.
    pub fn attach_waterfall(&self, channel: QuestionWaterfallChannel) {
        {
            let mut inner = self.inner.lock().expect("pending question poisoned");
            inner.timed_wait = channel.deadline.is_some();
            if !inner.held && !inner.engaged {
                inner.deadline = channel.deadline;
                if inner.focused && channel.deadline.is_some() {
                    inner.remaining_ms = channel
                        .deadline
                        .map(|deadline| deadline.saturating_sub(epoch_ms_now()));
                    inner.deadline = None;
                }
            }
            inner.waterfall = Some(channel);
        }
        self.publish();
    }

    /// Drop a waterfall channel that settled or was cancelled; the card stays.
    pub fn detach_waterfall(&self, channel: &QuestionWaterfallChannel) {
        let detached = {
            let mut inner = self.inner.lock().expect("pending question poisoned");
            let matches = inner
                .waterfall
                .as_ref()
                .is_some_and(|current| Arc::ptr_eq(&current.shared, &channel.shared));
            if matches {
                inner.waterfall = None;
                inner.timed_wait = false;
                inner.deadline = None;
            }
            matches
        };
        if detached {
            self.publish();
        }
    }

    /// Whether a live waterfall is attached.
    pub fn has_waterfall(&self) -> bool {
        self.inner
            .lock()
            .expect("pending question poisoned")
            .waterfall
            .is_some()
    }

    /// Attach the Remote answer path used once the question is continued.
    pub fn attach_rpc(&self, channel: Arc<dyn QuestionRpcChannel>) {
        self.inner.lock().expect("pending question poisoned").rpc = Some(channel);
        self.publish();
    }

    /// Attach the composer seat this card is published into.
    pub fn attach_seat(&self, seat: Arc<dyn QuestionSeat>) {
        self.inner.lock().expect("pending question poisoned").seat = Some(seat);
    }

    /// Copy the projection row state.
    pub fn set_state(&self, state: UserQuestionState) {
        let changed = {
            let mut inner = self.inner.lock().expect("pending question poisoned");
            if inner.state == state {
                false
            } else {
                inner.state = state;
                true
            }
        };
        if changed {
            self.publish();
        }
    }

    /// Stop this Client's countdown indefinitely; the waterfall then waits like a blocking question.
    pub fn take_time(&self) {
        let changed = {
            let mut inner = self.inner.lock().expect("pending question poisoned");
            if inner.held {
                false
            } else {
                inner.held = true;
                inner.focused = false;
                inner.remaining_ms = None;
                inner.deadline = None;
                true
            }
        };
        if changed {
            self.publish();
        }
    }

    /// Record focus even before the request arrives, freezing a pristine countdown once attached.
    pub fn hold_focus(&self, now: Option<u64>) {
        let now = now.unwrap_or_else(epoch_ms_now);
        let changed = {
            let mut inner = self.inner.lock().expect("pending question poisoned");
            if inner.held || inner.engaged || inner.focused {
                false
            } else {
                inner.remaining_ms = inner.deadline.map(|deadline| deadline.saturating_sub(now));
                inner.deadline = None;
                inner.focused = true;
                true
            }
        };
        if changed {
            self.publish();
        }
    }

    /// Resume a pristine countdown after the answer surface loses focus.
    pub fn release_focus(&self, now: Option<u64>) {
        let now = now.unwrap_or_else(epoch_ms_now);
        let changed = {
            let mut inner = self.inner.lock().expect("pending question poisoned");
            if !inner.focused {
                false
            } else {
                inner.focused = false;
                inner.deadline = if inner.timed_wait {
                    inner.remaining_ms.map(|remaining| now + remaining)
                } else {
                    None
                };
                inner.remaining_ms = None;
                true
            }
        };
        if changed {
            self.publish();
        }
    }

    /// Keep the first edited draft answerable without a foreground deadline.
    pub fn engage(&self, now: Option<u64>) {
        let now = now.unwrap_or_else(epoch_ms_now);
        let changed = {
            let mut inner = self.inner.lock().expect("pending question poisoned");
            if inner.held || inner.engaged {
                false
            } else {
                if inner.remaining_ms.is_none() {
                    inner.remaining_ms =
                        inner.deadline.map(|deadline| deadline.saturating_sub(now));
                }
                inner.engaged = true;
                inner.focused = false;
                inner.deadline = None;
                true
            }
        };
        if changed {
            self.publish();
        }
    }

    /// Local countdown reached zero: settle the waterfall with `ASK_TIMED_OUT`, keep the card.
    pub fn timeout(&self) {
        let channel = {
            let mut inner = self.inner.lock().expect("pending question poisoned");
            if inner.held || inner.engaged || inner.focused {
                None
            } else {
                let channel = inner.waterfall.take();
                if channel.is_some() {
                    inner.timed_wait = false;
                    inner.deadline = None;
                }
                channel
            }
        };
        if let Some(channel) = channel {
            channel.reject(QuestionRejectionCode::AskTimedOut);
            self.publish();
        }
    }

    /// Hand a live waterfall to the next listener when this presentation domain unloads.
    pub fn delegate(&self) {
        let channel = self
            .inner
            .lock()
            .expect("pending question poisoned")
            .waterfall
            .clone();
        if let Some(channel) = channel {
            channel.delegate();
        }
    }

    /// Mark the card removed from the registry; the mounted composer clears its draft.
    pub fn close(&self) {
        let changed = {
            let mut inner = self.inner.lock().expect("pending question poisoned");
            if inner.closed {
                false
            } else {
                inner.closed = true;
                true
            }
        };
        if changed {
            self.publish();
        }
    }

    /// Submit the whole answer batch through the live waterfall, or through the
    /// Remote path once the question is continued.
    pub async fn answer(&self, answer: QuestionAnswer) -> Result<(), QuestionInteractionError> {
        let (waterfall, rpc, state) = {
            let inner = self.inner.lock().expect("pending question poisoned");
            (inner.waterfall.clone(), inner.rpc.clone(), inner.state)
        };
        if let Some(waterfall) = waterfall {
            waterfall.resolve(answer);
            return Ok(());
        }
        if state == UserQuestionState::Continued
            && let Some(rpc) = rpc
        {
            return match rpc.answer(answer).await {
                Ok(true) => Ok(()),
                Ok(false) => Err(QuestionInteractionError::NotAnswerable),
                Err(error) => Err(error),
            };
        }
        Err(QuestionInteractionError::NoAnswerChannel)
    }

    /// Close the panel. Tool-call-keyed cards only leave the composer seat;
    /// unnamed cards cancel their waterfall because nothing could reopen them.
    pub async fn dismiss(&self) -> Result<(), QuestionInteractionError> {
        if self.dismissal == QuestionDismissal::Hide {
            let seat = self
                .inner
                .lock()
                .expect("pending question poisoned")
                .seat
                .clone();
            return match seat {
                Some(seat) => seat
                    .hide()
                    .map_err(|_| QuestionInteractionError::HideFailed),
                None => Ok(()),
            };
        }
        let waterfall = self
            .inner
            .lock()
            .expect("pending question poisoned")
            .waterfall
            .clone();
        let Some(waterfall) = waterfall else {
            return Err(QuestionInteractionError::NoCancellationChannel);
        };
        waterfall.reject(QuestionRejectionCode::AskCancelled);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn questions() -> Vec<QuestionItem> {
        vec![QuestionItem {
            id: "mode".into(),
            question: "Choose a mode".into(),
            ..QuestionItem::default()
        }]
    }

    fn answer() -> QuestionAnswer {
        QuestionAnswer {
            answers: vec![QuestionAnswerItem {
                id: "mode".into(),
                selected: vec!["Fast".into()],
                custom: None,
            }],
        }
    }

    #[dsh_prelude::tokio::test]
    async fn waterfall_settles_once() {
        let settles = Arc::new(AtomicU64::new(0));
        let count = settles.clone();
        let request = create_waterfall_request(Some(1_000), None, move |_| {
            count.fetch_add(1, Ordering::Relaxed);
        });
        request.channel.resolve(answer());
        request.channel.reject(QuestionRejectionCode::AskCancelled);
        request.channel.delegate();
        assert_eq!(request.result.await.unwrap(), answer());
        assert_eq!(settles.load(Ordering::Relaxed), 1);
    }

    #[dsh_prelude::tokio::test]
    async fn already_aborted_signal_rejects_immediately() {
        let signal = AbortSignal::aborted();
        let request = create_waterfall_request(None, Some(&signal), |_| {});
        let error = request.result.await.unwrap_err();
        assert!(matches!(
            error.as_ref(),
            QuestionWaterfallRejection::UserQuestion(UserQuestionError {
                code: QuestionRejectionCode::AskAborted,
                ..
            })
        ));
    }

    #[test]
    fn focus_freezes_and_release_resumes_countdown() {
        let card = PendingQuestion::new("s1", questions(), Some("call-1".into()), None, None);
        let now = epoch_ms_now();
        let request = create_waterfall_request(Some(now + 60_000), None, |_| {});
        card.attach_waterfall(request.channel.clone());
        card.hold_focus(Some(now + 10_000));
        assert_eq!(
            card.snapshot().countdown,
            Some(QuestionCountdown {
                remaining_ms: 50_000,
                running: false,
            })
        );
        card.release_focus(Some(now + 20_000));
        let countdown = card.snapshot().countdown.unwrap();
        assert!(countdown.running);
        assert!(countdown.remaining_ms <= 40_000);
    }

    #[test]
    fn held_or_edited_cards_do_not_restart_deadline() {
        let held = PendingQuestion::new("s1", questions(), Some("call-1".into()), None, None);
        held.take_time();
        let request = create_waterfall_request(Some(epoch_ms_now() + 60_000), None, |_| {});
        held.attach_waterfall(request.channel);
        assert_eq!(
            held.snapshot().countdown,
            Some(QuestionCountdown {
                remaining_ms: 0,
                running: false,
            })
        );
    }
}
