//! Per-session input facade and submit transaction choreography.
//!
//! The machine, semantic draft types, and UTF-16 persistence vocabulary are shared
//! with `u117a`; this unit owns the shell behavior from `input/facade.ts`.  The
//! document adapter below is deliberately platform-neutral: it preserves the
//! clipboard/detect projections, span CAS rules, chip ownership, attachment
//! admission, asynchronous settlement ordering, notices, and draft mirroring
//! without embedding a browser editor.

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock, Weak};
use std::time::{SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;

use super::super::u117a::draft::{format_quote_text, snapshot_draft, utf16_len, utf16_slice};
use super::super::u117a::draft_editor::{
    DraftInput, DraftQuote, DraftSnapshot, Occurrence, QuoteSummary, ReferenceInsert, TokenSpan,
};
use super::super::u117a::input_machine::{
    AbortController, AbortSignal, CommandClaim, DraftAttachmentId, InputEffect, InputEvent,
    InputPhase, InputSubmitMode, MessageSubmission, MessageSubmissionState, NoticeLevel,
    PickOutcome, SubmissionSource, SubmitAttempt, SubmitMachine, SubmitOutcome, SubmitOutcomeKind,
};
use super::location_index::SessionEventLikeEntry;

pub type BoxFutureSend<T> = Pin<Box<dyn Future<Output = T> + Send + 'static>>;
type Listener = Arc<dyn Fn() + Send + Sync + 'static>;

fn next_id() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// Writable snapshot store with synchronous publication, matching the client's
/// default `createSnapshotStore` flush mode.
pub struct SnapshotStore<T> {
    value: Arc<RwLock<T>>,
    listeners: Arc<Mutex<HashMap<u64, Listener>>>,
}

impl<T> Clone for SnapshotStore<T> {
    fn clone(&self) -> Self {
        Self {
            value: Arc::clone(&self.value),
            listeners: Arc::clone(&self.listeners),
        }
    }
}

impl<T> SnapshotStore<T> {
    pub fn new(value: T) -> Self {
        Self {
            value: Arc::new(RwLock::new(value)),
            listeners: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn snapshot(&self) -> T
    where
        T: Clone,
    {
        self.value.read().expect("snapshot store poisoned").clone()
    }

    pub fn set(&self, next: T) {
        {
            *self.value.write().expect("snapshot store poisoned") = next;
        }
        let listeners = self
            .listeners
            .lock()
            .expect("snapshot listeners poisoned")
            .values()
            .cloned()
            .collect::<Vec<_>>();
        for listener in listeners {
            if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| listener())).is_err() {
                eprintln!("[client-store] subscriber failed");
            }
        }
    }

    pub fn update(&self, update: impl FnOnce(&mut T))
    where
        T: Clone,
    {
        let next = {
            let mut value = self.value.write().expect("snapshot store poisoned");
            update(&mut value);
            value.clone()
        };
        self.set(next);
    }

    pub fn subscribe(&self, listener: Listener) -> SnapshotSubscription {
        let id = next_id();
        self.listeners
            .lock()
            .expect("snapshot listeners poisoned")
            .insert(id, listener);
        SnapshotSubscription {
            listeners: Arc::downgrade(&self.listeners),
            id,
        }
    }
}

/// Drop guard for a snapshot-store subscription.
pub struct SnapshotSubscription {
    listeners: Weak<Mutex<HashMap<u64, Listener>>>,
    id: u64,
}

impl Drop for SnapshotSubscription {
    fn drop(&mut self) {
        if let Some(listeners) = self.listeners.upgrade()
            && let Ok(mut listeners) = listeners.lock()
        {
            listeners.remove(&self.id);
        }
    }
}

/// Serialized attachment payload passed to a claimed command submission.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum SubmitAttachment {
    Image {
        #[serde(rename = "mediaType")]
        media_type: String,
        data: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    File {
        #[serde(rename = "receiptId")]
        receipt_id: String,
    },
}

/// Command submission closure supplied by the trigger owner.  The closure has
/// already captured the session-scope context; retaining the context as a
/// separate generic parameter would make the machine boundary non-object-safe.
pub type CommandSubmit =
    Arc<dyn Fn(String, Vec<SubmitAttachment>) -> BoxFutureSend<SubmitOutcome> + Send + Sync>;

/// Executable command claim entering the shell.  The pure submit machine sees
/// only the immutable data claim; this shell retains the executor by token.
#[derive(Clone)]
pub struct ExecutableCommandClaim {
    pub data: CommandClaim,
    pub submit: CommandSubmit,
}

impl fmt::Debug for ExecutableCommandClaim {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ExecutableCommandClaim")
            .field("data", &self.data)
            .finish_non_exhaustive()
    }
}

/// Popup face the shell needs (dismissal only).
pub trait PopupDismissFace: Send + Sync {
    fn dismiss(&self);
}

/// Structural per-session trigger provider consumed by the input shell.
#[async_trait]
pub trait InputTriggerController: Send + Sync {
    fn track(&self, draft: &str, caret: usize, tier: GuardTier, draft_rev: u64);
    fn arbitrate(
        &self,
        key: super::super::u117a::draft_editor::ArbitrateKey,
        composing: bool,
    ) -> super::super::u117a::draft_editor::ArbitrateOutcome;
    fn on_space(&self) -> bool;
    async fn serialize_reference(
        &self,
        source: &str,
        reference: &str,
        signal: AbortSignal,
    ) -> Result<String, String>;
    async fn adjudicate(
        &self,
        line: &str,
        signal: AbortSignal,
        attachments: usize,
    ) -> Result<Option<ExecutablePickOutcome>, String>;
    async fn resolve_claim(
        &self,
        token: &str,
        signal: AbortSignal,
    ) -> Result<Option<ExecutableCommandClaim>, String>;
    fn open_reference(&self, source: Option<&str>, reference: &ReferenceInsert) -> bool;
    fn lexicon_snapshot(&self) -> BTreeMap<String, Vec<String>>;
    fn subscribe_lexicon(&self, listener: Listener) -> Option<SnapshotSubscription>;
}

/// Pick outcome with executable command claims at the shell boundary.
#[derive(Clone, Debug)]
pub enum ExecutablePickOutcome {
    Claim(ExecutableCommandClaim),
    Insert(ReferenceInsert),
    Text {
        text: String,
        r#continue: Option<bool>,
    },
    Handled,
}

impl ExecutablePickOutcome {
    fn machine_outcome(&self) -> Option<PickOutcome> {
        match self {
            Self::Claim(claim) => Some(PickOutcome::Claim {
                claim: claim.data.clone(),
            }),
            Self::Insert(insert) => Some(PickOutcome::Insert {
                insert: insert.clone(),
            }),
            Self::Text { text, r#continue } => Some(PickOutcome::Text {
                text: text.clone(),
                r#continue: *r#continue,
            }),
            Self::Handled => Some(PickOutcome::handled()),
        }
    }
}

/// Command attachment plumbing owned by the conversation hub.
#[async_trait]
pub trait CommandAttachments: Send + Sync {
    async fn serialize(&self, ids: &[DraftAttachmentId]) -> Result<Vec<SubmitAttachment>, String>;
    fn release(&self, ids: &[DraftAttachmentId]);
    fn unsupported_notice(&self, token: &str) -> String;
}

/// Session facts whose removal and subagent mode gate quote/reference insertion.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InsertionSessionFacts {
    pub removed: bool,
    pub non_continuable_subagent: bool,
}

/// Native file-picker face bound by the mounted composer.
pub trait FilePickerFace: Send + Sync {
    fn available(&self) -> bool;
    fn open(&self);
}

/// Construction dependencies of one input model. Optional callback absence has
/// the same meaning as in the TypeScript shell.
pub struct SessionInputDeps {
    pub submission_state: Option<Arc<dyn Fn() -> MessageSubmissionState + Send + Sync>>,
    pub message_submitted: Option<Arc<dyn Fn(MessageSubmission) + Send + Sync>>,
    pub input_triggers:
        Option<Arc<dyn Fn() -> Option<Arc<dyn InputTriggerController>> + Send + Sync>>,
    pub popup: Option<Arc<dyn Fn() -> Option<Arc<dyn PopupDismissFace>> + Send + Sync>>,
    pub inbox: Option<Arc<dyn Fn() -> Vec<Value> + Send + Sync>>,
    pub events: Option<Arc<dyn Fn() -> Vec<SessionEventLikeEntry> + Send + Sync>>,
    pub steer_queue: Option<Arc<dyn Fn() + Send + Sync>>,
    pub default_sink: Arc<
        dyn Fn(
                String,
                Vec<DraftAttachmentId>,
                InputSubmitMode,
                AbortSignal,
                Arc<dyn Fn() + Send + Sync>,
            ) -> BoxFutureSend<SubmitOutcome>
            + Send
            + Sync,
    >,
    pub session: Option<Arc<dyn Fn() -> InsertionSessionFacts + Send + Sync>>,
    pub composer_blocked: Option<Arc<dyn Fn() -> bool + Send + Sync>>,
    pub quote_remove_label: Option<Arc<dyn Fn() -> String + Send + Sync>>,
    pub command_attachments: Arc<dyn CommandAttachments>,
}

/// Guard tier from the machine phase.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GuardTier {
    Plain,
    Claimed,
    Frozen,
}

pub fn guard_of(phase: InputPhase) -> GuardTier {
    match phase {
        InputPhase::Plain => GuardTier::Plain,
        InputPhase::Claimed => GuardTier::Claimed,
        _ => GuardTier::Frozen,
    }
}

/// Whether an attempt owns the draft: editor and attachments are read-only.
pub fn frozen(phase: InputPhase) -> bool {
    matches!(
        phase,
        InputPhase::Adjudicating | InputPhase::Submitting | InputPhase::Sending
    )
}

/// Published input state (InputZone currency + decorations read here).
#[derive(Clone, Debug, PartialEq)]
pub struct InputState {
    pub draft: String,
    pub attachment_ids: Vec<DraftAttachmentId>,
    pub draft_rev: u64,
    pub phase: InputPhase,
    pub claim: Option<CommandClaim>,
    pub occurrences: Vec<Occurrence>,
    pub queue: Vec<Value>,
}

impl Default for InputState {
    fn default() -> Self {
        Self {
            draft: String::new(),
            attachment_ids: Vec::new(),
            draft_rev: 0,
            phase: InputPhase::Plain,
            claim: None,
            occurrences: Vec::new(),
            queue: Vec::new(),
        }
    }
}

/// One surfaced notice. `seq` keys re-render of repeats.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InputNotice {
    pub level: NoticeLevel,
    pub text: String,
    pub seq: u64,
}

/// Editor projection consumed by the shell. Coordinates are UTF-16 units.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EditorProjection {
    pub detect_text: String,
    pub clipboard_text: String,
    pub occurrences: Vec<Occurrence>,
    pub quotes: Vec<DraftQuote>,
    pub selection: Option<(usize, usize)>,
    pub caret: Option<usize>,
    pub command: Option<CommandClaim>,
}

fn same_summary(left: Option<&QuoteSummary>, right: Option<&QuoteSummary>) -> bool {
    match (left, right) {
        (None, None) => true,
        (Some(left), Some(right)) => {
            left.label == right.label
                && left.title == right.title
                && left.detail == right.detail
                && left.body == right.body
        }
        _ => false,
    }
}

/// Whether content, chips, or command state changed (selection/caret excluded).
pub fn projection_content_changed(prev: &EditorProjection, next: &EditorProjection) -> bool {
    prev.clipboard_text != next.clipboard_text
        || prev.detect_text != next.detect_text
        || prev.command != next.command
        || prev.quotes.len() != next.quotes.len()
        || prev.quotes.iter().zip(&next.quotes).any(|(quote, old)| {
            old.text != quote.text
                || old.offset != quote.offset
                || !same_summary(old.summary.as_ref(), quote.summary.as_ref())
        })
        || prev.occurrences.len() != next.occurrences.len()
        || next
            .occurrences
            .iter()
            .zip(&prev.occurrences)
            .any(|(occ, old)| old.occurrence_id != occ.occurrence_id || old.invalid != occ.invalid)
}

/// Platform-neutral editable document used until the GPUI rich-chip adapter is
/// integrated. Its public coordinate semantics match the shell contract.
#[derive(Default)]
struct NativeDraftDocument {
    text: String,
    occurrences: Vec<Occurrence>,
    quotes: Vec<DraftQuote>,
    command: Option<CommandClaim>,
    caret: usize,
    next_occurrence: u64,
}

impl NativeDraftDocument {
    fn projection(&self) -> EditorProjection {
        // The rich Lexical projection collapses every chip to one U+FFFC in
        // detect coordinates. This native adapter stores spans in clipboard
        // coordinates and currently exposes the conservative one-to-one
        // projection; all shell CAS and splice operations are internally
        // consistent in that coordinate system.
        EditorProjection {
            detect_text: self.text.clone(),
            clipboard_text: self.text.clone(),
            occurrences: self.occurrences.clone(),
            quotes: self.quotes.clone(),
            selection: Some((self.caret, self.caret)),
            caret: Some(self.caret),
            command: self.command.clone(),
        }
    }

    fn byte_offset(&self, utf16_offset: usize) -> usize {
        let mut units = 0;
        for (index, ch) in self.text.char_indices() {
            if units >= utf16_offset {
                return index;
            }
            units += ch.len_utf16();
        }
        self.text.len()
    }

    fn splice_utf16(&mut self, start: usize, end: usize, replacement: &str) {
        let start_byte = self.byte_offset(start);
        let end_byte = self.byte_offset(end.max(start));
        self.text.replace_range(start_byte..end_byte, replacement);
        self.caret = start + utf16_len(replacement);
    }

    fn shift_spans(&mut self, start: usize, end: usize, replacement_len: usize) {
        let removed = end.saturating_sub(start);
        let shift = replacement_len as isize - removed as isize;
        let adjust = |offset: usize| -> usize {
            if offset >= end {
                (offset as isize + shift).max(0) as usize
            } else if offset > start {
                start
            } else {
                offset
            }
        };
        for occurrence in &mut self.occurrences {
            occurrence.offset = adjust(occurrence.offset);
        }
        for quote in &mut self.quotes {
            quote.offset = adjust(quote.offset);
        }
    }

    fn set_draft(&mut self, text: &str) {
        self.text = text.replace("\r\n", "\n").replace('\r', "\n");
        self.occurrences.clear();
        self.quotes.clear();
        self.command = None;
        self.caret = utf16_len(&self.text);
    }

    fn restore_draft(&mut self, draft: &DraftSnapshot) {
        self.text = draft.text.clone();
        self.occurrences = draft
            .references
            .iter()
            .map(|reference| {
                self.next_occurrence += 1;
                Occurrence {
                    occurrence_id: self.next_occurrence,
                    source: reference.source.clone(),
                    ref_id: reference.ref_id.clone(),
                    offset: reference.offset,
                    length: reference.length,
                    label: reference.label.clone(),
                    appearance: reference.appearance,
                    clipboard_text: reference.clipboard_text.clone(),
                    invalid: reference.invalid,
                }
            })
            .collect();
        self.quotes = draft.quotes.clone().unwrap_or_default();
        self.command = draft.command.as_ref().map(|command| CommandClaim {
            name: command.token.trim().trim_start_matches('/').to_owned(),
            token: command.token.clone(),
            hint: None,
            attachments: None,
        });
        self.caret = utf16_len(&self.text);
    }

    fn append_draft(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        if !self.text.is_empty() {
            self.text.push('\n');
        }
        self.text.push_str(text);
        self.caret = utf16_len(&self.text);
    }

    fn insert_at_caret(&mut self, text: &str) -> (usize, usize) {
        let start = self.caret;
        let len = utf16_len(text);
        let byte = self.byte_offset(self.caret);
        self.text.insert_str(byte, text);
        self.shift_spans(start, start, len);
        self.caret = start + len;
        (start, len)
    }

    fn insert_quote(&mut self, text: &str, summary: Option<QuoteSummary>) -> bool {
        if text.trim().is_empty() {
            return false;
        }
        let formatted = format_quote_text(text);
        let (offset, length) = self.insert_at_caret(&formatted);
        self.quotes.push(DraftQuote {
            offset,
            length,
            text: text.replace("\r\n", "\n").replace('\r', "\n"),
            summary,
        });
        self.quotes.sort_by_key(|quote| quote.offset);
        true
    }

    fn insert_reference_at(
        &mut self,
        span: TokenSpan,
        reference: &ReferenceInsert,
        tail: &str,
    ) -> bool {
        let separator = if tail.chars().next().is_some_and(char::is_whitespace) {
            ""
        } else {
            " "
        };
        let replacement = format!("{}{separator}", reference.clipboard_text);
        let replacement_len = utf16_len(&replacement);
        self.splice_utf16(span.start, span.end, &replacement);
        self.shift_spans(span.start, span.end, replacement_len);
        self.next_occurrence += 1;
        self.occurrences.push(Occurrence {
            occurrence_id: self.next_occurrence,
            source: reference.source.clone(),
            ref_id: reference.ref_id.clone(),
            offset: span.start,
            length: utf16_len(&reference.clipboard_text),
            label: reference.label.clone(),
            appearance: reference.appearance,
            clipboard_text: reference.clipboard_text.clone(),
            invalid: None,
        });
        self.occurrences.sort_by_key(|occurrence| occurrence.offset);
        true
    }

    fn insert_file_references(&mut self, references: &[ReferenceInsert]) -> bool {
        for reference in references {
            let start = self.caret;
            if !self.insert_reference_at(
                TokenSpan {
                    start,
                    end: start,
                    draft_rev: 0,
                },
                reference,
                "",
            ) {
                return false;
            }
        }
        true
    }

    fn insert_command(&mut self, end: usize, claim: &CommandClaim, tail: &str) -> bool {
        let separator = if tail.chars().next().is_some_and(char::is_whitespace) {
            ""
        } else {
            " "
        };
        let replacement = format!("{}{separator}", claim.token);
        let replacement_len = utf16_len(&replacement);
        self.splice_utf16(0, end, &replacement);
        self.shift_spans(0, end, replacement_len);
        self.command = Some(claim.clone());
        true
    }

    fn replace_text(&mut self, span: TokenSpan, text: &str) -> bool {
        if span.start == span.end && text.is_empty() {
            return false;
        }
        let replacement_len = utf16_len(text);
        self.splice_utf16(span.start, span.end, text);
        self.shift_spans(span.start, span.end, replacement_len);
        if span.start == 0 {
            self.command = None;
        }
        true
    }

    fn clear_committed(&mut self, retain_prefix_len: Option<usize>) {
        if let Some(prefix_len) = retain_prefix_len {
            let end = utf16_len(&self.text);
            self.splice_utf16(0, prefix_len.min(end), "");
            self.shift_spans(0, prefix_len.min(end), 0);
        } else {
            self.set_draft("");
        }
    }

    fn caret_span(&self) -> (usize, usize) {
        (self.caret, self.caret)
    }
}

/// One recallable prompt; consecutive identical prompts fold into one seq span.
#[derive(Clone, Debug, PartialEq)]
pub struct LoadedPrompt {
    pub text: String,
    pub newest: f64,
    pub oldest: f64,
}

/// Recallable human prompts of a loaded event window, newest first.
pub fn loaded_prompts(entries: &[SessionEventLikeEntry]) -> Vec<LoadedPrompt> {
    let mut prompts = Vec::<LoadedPrompt>::new();
    for entry in entries.iter().rev() {
        let SessionEventLikeEntry::Event { event } = entry else {
            continue;
        };
        if !event.is_type("user/message") {
            continue;
        }
        if event.data.pointer("/source/kind").and_then(Value::as_str) != Some("user") {
            continue;
        }
        let text = event
            .data
            .get("content")
            .and_then(Value::as_array)
            .map(|blocks| {
                blocks
                    .iter()
                    .filter_map(|block| {
                        (block.get("type").and_then(Value::as_str) == Some("text"))
                            .then(|| block.get("text").and_then(Value::as_str).unwrap_or(""))
                            .map(str::to_owned)
                    })
                    .collect::<Vec<_>>()
                    .join("")
            })
            .unwrap_or_default();
        if text.trim().is_empty() {
            continue;
        }
        if let Some(last) = prompts.last_mut()
            && last.text == text
        {
            last.oldest = event.seq;
            continue;
        }
        prompts.push(LoadedPrompt {
            text,
            newest: event.seq,
            oldest: event.seq,
        });
    }
    prompts
}

/// Draft initialization request.
#[derive(Clone, Debug, Default)]
pub struct DraftInitializationOptions {
    pub prompt: Option<String>,
    pub clear_previous_draft: bool,
    pub when_draft_exists: Option<DraftInitializationMode>,
}

/// Existing-draft initialization behavior.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DraftInitializationMode {
    Replace,
    Append,
    Keep,
}

/// Initialization outcome: applied, preserved, or blocked by disposal/flight.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DraftInitializationResult {
    Applied,
    Preserved,
    Blocked,
}

/// Scoped consume-token guard.
#[derive(Clone, Debug)]
pub enum ConsumeTokenGuard {
    Span(TokenSpan),
    BareToken(String),
}

struct ShellInner {
    core: SubmitMachine,
    document: NativeDraftDocument,
    projection: EditorProjection,
    rev: u64,
    notice_seq: u64,
    state: SnapshotStore<InputState>,
    notices: SnapshotStore<Option<InputNotice>>,
    last_published_draft: Option<DraftSnapshot>,
    draft_snapshot_cache: Option<(u64, DraftSnapshot)>,
    attachment_ids: Vec<DraftAttachmentId>,
    disposed: bool,
    persist_draft: Option<Arc<dyn Fn(DraftSnapshot) + Send + Sync>>,
    pending_command: Option<(String, u64)>,
    command_restore: Option<AbortController>,
    file_picker: Option<Arc<dyn FilePickerFace>>,
    recall_position: Option<(f64, u64)>,
    claim_executors: HashMap<String, CommandSubmit>,
}

impl ShellInner {
    fn compose(&self, deps: &SessionInputDeps) -> InputState {
        let core = self.core.state();
        InputState {
            draft: self.projection.clipboard_text.clone(),
            attachment_ids: self.attachment_ids.clone(),
            draft_rev: self.rev,
            phase: core.phase,
            claim: core.claim,
            occurrences: self.projection.occurrences.clone(),
            queue: deps.inbox.as_ref().map(|inbox| inbox()).unwrap_or_default(),
        }
    }

    fn draft_snapshot(&mut self) -> DraftSnapshot {
        if let Some((revision, value)) = &self.draft_snapshot_cache
            && *revision == self.rev
        {
            return value.clone();
        }
        let value = snapshot_draft(
            self.projection.clipboard_text.clone(),
            &self.projection.occurrences,
            self.projection
                .command
                .as_ref()
                .map(|claim| claim.token.as_str()),
            &self.projection.quotes,
        );
        self.draft_snapshot_cache = Some((self.rev, value.clone()));
        value
    }
}

/// The per-session input facade: scoped-event application verbs, submission
/// orchestration, attachment admission, notices, and draft persistence.
pub struct SessionInputShell {
    inner: Arc<Mutex<ShellInner>>,
    deps: Arc<SessionInputDeps>,
}

impl Clone for SessionInputShell {
    fn clone(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
            deps: Arc::clone(&self.deps),
        }
    }
}

impl SessionInputShell {
    pub fn new(deps: SessionInputDeps) -> Self {
        let inner = Arc::new(Mutex::new(ShellInner {
            core: SubmitMachine::default(),
            document: NativeDraftDocument::default(),
            projection: EditorProjection::default(),
            rev: 0,
            notice_seq: 0,
            state: SnapshotStore::new(InputState::default()),
            notices: SnapshotStore::new(None),
            last_published_draft: None,
            draft_snapshot_cache: None,
            attachment_ids: Vec::new(),
            disposed: false,
            persist_draft: None,
            pending_command: None,
            command_restore: None,
            file_picker: None,
            recall_position: None,
            claim_executors: HashMap::new(),
        }));
        let shell = Self {
            inner,
            deps: Arc::new(deps),
        };
        shell.refresh_projection();
        shell.publish();
        shell
    }

    pub fn state(&self) -> SnapshotStore<InputState> {
        self.inner
            .lock()
            .expect("input shell poisoned")
            .state
            .clone()
    }

    pub fn notices(&self) -> SnapshotStore<Option<InputNotice>> {
        self.inner
            .lock()
            .expect("input shell poisoned")
            .notices
            .clone()
    }

    pub fn snapshot(&self) -> InputState {
        self.inner
            .lock()
            .expect("input shell poisoned")
            .state
            .snapshot()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, ShellInner> {
        self.inner.lock().expect("input shell poisoned")
    }

    fn phase_and_disposed(&self) -> (InputPhase, bool) {
        let inner = self.lock();
        (inner.core.state().phase, inner.disposed)
    }

    fn refresh_projection(&self) {
        let mut inner = self.lock();
        let previous = inner.projection.clone();
        inner.projection = inner.document.projection();
        if projection_content_changed(&previous, &inner.projection) {
            inner.rev += 1;
            inner.draft_snapshot_cache = None;
        }
    }

    fn publish(&self) {
        let (state_store, next, draft, persist) = {
            let mut inner = self.lock();
            let next = inner.compose(&self.deps);
            let state_store = inner.state.clone();
            let draft = inner.draft_snapshot();
            let persist = inner.persist_draft.clone();
            let publish_draft = inner.last_published_draft.as_ref() != Some(&draft);
            if publish_draft {
                inner.last_published_draft = Some(draft.clone());
            }
            (
                state_store,
                next,
                if publish_draft { Some(draft) } else { None },
                persist,
            )
        };
        state_store.set(next);
        if let (Some(draft), Some(persist)) = (draft, persist) {
            persist(draft);
        }
    }

    fn track(&self) {
        let (text, caret, tier, rev) = {
            let inner = self.lock();
            (
                inner.projection.detect_text.clone(),
                inner.projection.caret.unwrap_or(0),
                guard_of(inner.core.state().phase),
                inner.rev,
            )
        };
        if let Some(resolve) = &self.deps.input_triggers
            && let Some(triggers) = resolve()
        {
            triggers.track(&text, caret, tier, rev);
        }
    }

    fn editor_updated(&self) {
        self.refresh_projection();
        let command = self.lock().projection.command.clone();
        self.dispatch_run(InputEvent::DraftChanged { command });
        self.track();
    }

    fn dispatch_run(&self, event: InputEvent) {
        let effects = self.lock().core.dispatch(event);
        self.run(effects);
    }

    fn run(&self, effects: Vec<InputEffect>) {
        for effect in effects {
            self.execute(effect);
        }
        self.publish();
    }

    fn execute(&self, effect: InputEffect) {
        match effect {
            InputEffect::Notice { level, text } => self.notify(level, &text),
            InputEffect::Adjudicate { attempt, draft } => self.adjudicate(attempt, draft),
            InputEffect::BeginSubmit {
                attempt,
                claim,
                args,
            } => self.begin_submit(attempt, claim, args),
            InputEffect::DefaultSink {
                attempt,
                draft,
                mode,
            } => self.sink_serialized(attempt, draft, mode),
            InputEffect::CommitDraft { retain_suffix_of } => self.commit_draft(retain_suffix_of),
        }
    }

    /// Replace the whole draft (persisted seed and programmatic writes).
    pub fn set_draft(&self, input: DraftInput) {
        self.cancel_command_restore();
        let draft = super::super::u117a::draft::resolve_draft_input(&input);
        {
            let mut inner = self.lock();
            if draft.references.is_empty() && draft.quotes.as_deref().unwrap_or(&[]).is_empty() {
                inner.document.set_draft(&draft.text);
            } else {
                inner.document.restore_draft(&draft);
            }
            inner.recall_position = None;
        }
        self.editor_updated();
        if let Some(command) = draft.command {
            let rev = self.lock().rev;
            self.lock().pending_command = Some((command.token, rev));
            self.restore_command();
        }
    }

    /// Insert one nonblank quote if admission is editable.
    pub fn insert_quote(&self, text: &str, summary: Option<QuoteSummary>) -> bool {
        if !self.can_insert_references()
            || self.snapshot().phase != InputPhase::Plain
            || text.trim().is_empty()
        {
            return false;
        }
        let inserted = self
            .lock()
            .document
            .insert_quote(&text.replace("\r\n", "\n").replace('\r', "\n"), summary);
        if inserted {
            self.editor_updated();
        }
        inserted
    }

    /// Reconnect optional catalogs and resume a pending command-chip restore.
    pub fn refresh_lexicon_subscription(&self) {
        if self.lock().disposed {
            return;
        }
        self.restore_command();
    }

    fn restore_command(&self) {
        let pending = self.lock().pending_command.clone();
        let Some((token, rev)) = pending else { return };
        let Some(resolve) = &self.deps.input_triggers else {
            return;
        };
        let Some(triggers) = resolve() else { return };
        if self.lock().disposed {
            return;
        }
        self.lock().pending_command = None;
        let restore = AbortController::default();
        let signal = restore.signal();
        self.lock().command_restore = Some(restore.clone());
        let shell = self.clone();
        let spelling = token.trim_end().to_owned();
        tokio::spawn(async move {
            let result = triggers.resolve_claim(&spelling, signal.clone()).await;
            if signal.aborted() {
                return;
            }
            let current_restore = {
                let mut inner = shell.lock();
                if inner
                    .command_restore
                    .as_ref()
                    .is_some_and(|current| current.signal() == signal)
                {
                    inner.command_restore = None;
                }
                inner.command_restore.is_none()
            };
            let _ = current_restore;
            if let Ok(Some(claim)) = result {
                shell.apply_claim(
                    claim,
                    TokenSpan {
                        start: 0,
                        end: utf16_len(&spelling),
                        draft_rev: rev,
                    },
                    true,
                );
            }
        });
    }

    fn cancel_command_restore(&self) {
        let mut inner = self.lock();
        inner.pending_command = None;
        if let Some(restore) = inner.command_restore.take() {
            restore.abort();
        }
    }

    /// Current semantic document, stable until its content revision changes.
    pub fn draft_snapshot(&self) -> DraftSnapshot {
        self.lock().draft_snapshot()
    }

    /// Persist the latest document without changing the editor or binding a writer.
    pub fn persist_current_draft(&self) {
        let (draft, persist) = {
            let mut inner = self.lock();
            (inner.draft_snapshot(), inner.persist_draft.clone())
        };
        if let Some(persist) = persist {
            persist(draft);
        }
    }

    /// Apply one new-task request to this initialized input model.
    pub fn request_draft_initialization(
        &self,
        options: DraftInitializationOptions,
    ) -> DraftInitializationResult {
        let (phase, disposed) = self.phase_and_disposed();
        if disposed || frozen(phase) {
            return DraftInitializationResult::Blocked;
        }
        let mode = options
            .when_draft_exists
            .unwrap_or(if options.clear_previous_draft {
                DraftInitializationMode::Replace
            } else {
                DraftInitializationMode::Keep
            });
        if mode == DraftInitializationMode::Replace {
            self.set_draft(DraftInput::Text(options.prompt.unwrap_or_default()));
            return DraftInitializationResult::Applied;
        }
        let Some(prompt) = options.prompt else {
            return DraftInitializationResult::Preserved;
        };
        if self.snapshot().draft.is_empty() && self.lock().attachment_ids.is_empty() {
            self.set_draft(DraftInput::Text(prompt));
            return DraftInitializationResult::Applied;
        }
        if mode == DraftInitializationMode::Keep {
            return DraftInitializationResult::Preserved;
        }
        self.lock().document.append_draft(&prompt);
        self.editor_updated();
        DraftInitializationResult::Applied
    }

    fn session_accepts_insertion(&self) -> bool {
        if let Some(session) = &self.deps.session {
            let facts = session();
            if facts.removed || facts.non_continuable_subagent {
                return false;
            }
        }
        self.deps
            .composer_blocked
            .as_ref()
            .is_none_or(|blocked| !blocked())
    }

    /// Append ordered attachment ids unless an admission transaction is locked.
    pub fn add_attachments(&self, ids: &[DraftAttachmentId]) -> bool {
        if frozen(self.snapshot().phase) {
            return false;
        }
        if ids.is_empty() {
            return true;
        }
        self.lock().attachment_ids.extend(ids.iter().cloned());
        self.publish();
        true
    }

    /// Add validated file references and attachment ids while admission is editable.
    pub fn add_files(&self, references: &[ReferenceInsert], ids: &[DraftAttachmentId]) -> bool {
        let (phase, disposed) = self.phase_and_disposed();
        if disposed || frozen(phase) {
            return false;
        }
        if !self.lock().document.insert_file_references(references) {
            return false;
        }
        self.lock().attachment_ids.extend(ids.iter().cloned());
        self.editor_updated();
        true
    }

    pub fn add_references(&self, references: &[ReferenceInsert]) -> bool {
        self.can_insert_references() && self.add_files(references, &[])
    }

    pub fn can_insert_references(&self) -> bool {
        let (phase, disposed) = self.phase_and_disposed();
        !disposed && !frozen(phase) && self.session_accepts_insertion()
    }

    /// Remove one attachment id from this draft.
    pub fn remove_attachment(&self, id: &DraftAttachmentId) -> bool {
        if frozen(self.snapshot().phase) {
            return false;
        }
        let mut inner = self.lock();
        let before = inner.attachment_ids.len();
        inner.attachment_ids.retain(|candidate| candidate != id);
        if inner.attachment_ids.len() == before {
            return false;
        }
        drop(inner);
        self.publish();
        true
    }

    /// Keep only ids that still resolve in the browser attachment registry.
    pub fn prune_attachments(&self, available: &[DraftAttachmentId]) {
        let mut inner = self.lock();
        let before = inner.attachment_ids.len();
        inner.attachment_ids.retain(|id| available.contains(id));
        let changed = inner.attachment_ids.len() != before;
        drop(inner);
        if changed {
            self.publish();
        }
    }

    /// Insert pasted plain text over the current selection.
    pub fn paste(&self, text: &str) {
        let (start, end) = self.lock().document.caret_span();
        let rev = self.lock().rev;
        self.lock().document.replace_text(
            TokenSpan {
                start,
                end,
                draft_rev: rev,
            },
            &text.replace("\r\n", "\n").replace('\r', "\n"),
        );
        self.editor_updated();
    }

    /// Enter adjudication + submit transaction + default sink.
    pub fn submit(
        &self,
        mode: InputSubmitMode,
        source: Option<SubmissionSource>,
        allow_empty: bool,
    ) {
        if self.lock().disposed {
            return;
        }
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_millis() as u64)
            .unwrap_or(0);
        let before = self.snapshot();
        let state = if before.phase == InputPhase::Plain
            && (!before.draft.trim().is_empty() || !before.attachment_ids.is_empty())
        {
            self.deps.submission_state.as_ref().and_then(|read| {
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| read())).ok()
            })
        } else {
            None
        };
        if before.phase == InputPhase::Claimed
            && !before.attachment_ids.is_empty()
            && before.claim.as_ref().and_then(|claim| claim.attachments) != Some(true)
        {
            let token = before
                .claim
                .as_ref()
                .map(|claim| claim.token.clone())
                .unwrap_or_else(|| before.draft.clone());
            let text = self.deps.command_attachments.unsupported_notice(&token);
            self.notify(NoticeLevel::Error, &text);
            return;
        }
        let (draft, occurrences, quotes, attachments) = {
            let inner = self.lock();
            (
                inner.projection.clipboard_text.clone(),
                inner.projection.occurrences.clone(),
                inner.projection.quotes.clone(),
                inner.attachment_ids.clone(),
            )
        };
        self.dispatch_run(InputEvent::Enter {
            allow_empty,
            mode,
            draft,
            occurrences,
            quotes,
            attachment_ids: attachments,
            submission: Some(MessageSubmission {
                timestamp,
                source,
                mode,
                state,
            }),
        });
        if frozen(self.snapshot().phase) {
            if let Some(popup) = &self.deps.popup
                && let Some(popup) = popup()
            {
                popup.dismiss();
            }
            if let Some(resolve) = &self.deps.input_triggers
                && let Some(triggers) = resolve()
            {
                let inner = self.lock();
                triggers.track(
                    &inner.projection.detect_text,
                    0,
                    GuardTier::Frozen,
                    inner.rev,
                );
            }
        }
    }

    pub fn arbitrate(
        &self,
        key: super::super::u117a::draft_editor::ArbitrateKey,
        composing: bool,
    ) -> super::super::u117a::draft_editor::ArbitrateOutcome {
        self.deps
            .input_triggers
            .as_ref()
            .and_then(|resolve| resolve())
            .map(|triggers| triggers.arbitrate(key, composing))
            .unwrap_or(super::super::u117a::draft_editor::ArbitrateOutcome::Pass)
    }

    pub fn steer_queue(&self) {
        if let Some(steer) = &self.deps.steer_queue {
            steer();
        }
    }

    pub fn space(&self) -> bool {
        self.deps
            .input_triggers
            .as_ref()
            .and_then(|resolve| resolve())
            .is_some_and(|triggers| triggers.on_space())
    }

    /// Step through human prompts in loaded Session history as plain text.
    pub fn recall_history(&self, direction: RecallDirection) -> bool {
        let (phase, disposed) = self.phase_and_disposed();
        if disposed || !matches!(phase, InputPhase::Plain | InputPhase::Claimed) {
            return false;
        }
        let entries = self
            .deps
            .events
            .as_ref()
            .map(|events| events())
            .unwrap_or_default();
        let prompts = loaded_prompts(&entries);
        let (rev, position, nonempty) = {
            let inner = self.lock();
            (
                inner.rev,
                inner.recall_position,
                !inner.projection.clipboard_text.is_empty(),
            )
        };
        let mut index = -1isize;
        let position = position.filter(|(_, position_rev)| *position_rev == rev);
        if let Some((seq, _)) = position {
            index = prompts
                .iter()
                .position(|prompt| prompt.oldest <= seq && seq <= prompt.newest)
                .map(|index| index as isize)
                .unwrap_or(-2);
            if index == -2 {
                return false;
            }
        } else if nonempty {
            return false;
        }
        index += match direction {
            RecallDirection::Older => 1,
            RecallDirection::Newer => -1,
        };
        if index < -1 || index >= prompts.len() as isize {
            return false;
        }
        let target = (index >= 0).then(|| prompts[index as usize].clone());
        self.cancel_command_restore();
        {
            let mut inner = self.lock();
            inner.document.set_draft(
                target
                    .as_ref()
                    .map(|prompt| prompt.text.as_str())
                    .unwrap_or(""),
            );
        }
        self.editor_updated();
        let rev = self.lock().rev;
        self.lock().recall_position = target.map(|prompt| (prompt.newest, rev));
        true
    }

    pub fn dismiss_popup(&self) {
        if let Some(popup) = &self.deps.popup
            && let Some(popup) = popup()
        {
            popup.dismiss();
        }
    }

    pub fn caret_span(&self) -> (usize, usize) {
        self.lock().document.caret_span()
    }

    pub fn capture_insertion(&self) -> TokenSpan {
        let inner = self.lock();
        let (start, end) = inner.document.caret_span();
        TokenSpan {
            start,
            end,
            draft_rev: inner.rev,
        }
    }

    /// Apply one command claim after phase, revision, and leading-seat guards.
    pub fn begin_command(&self, claim: ExecutableCommandClaim, span: TokenSpan) -> bool {
        self.apply_claim(claim, span, false)
    }

    fn apply_claim(
        &self,
        claim: ExecutableCommandClaim,
        span: TokenSpan,
        _merge_history: bool,
    ) -> bool {
        {
            let inner = self.lock();
            let phase = inner.core.state().phase;
            if !matches!(phase, InputPhase::Plain | InputPhase::Claimed)
                || span.draft_rev != inner.rev
            {
                return false;
            }
            let prefix =
                utf16_slice(&inner.projection.detect_text, 0, span.start).unwrap_or_default();
            if !prefix.trim().is_empty() {
                return false;
            }
        }
        let tail = {
            let inner = self.lock();
            utf16_slice(&inner.projection.detect_text, span.end, span.end + 1).unwrap_or_default()
        };
        let applied = self
            .lock()
            .document
            .insert_command(span.end, &claim.data, &tail);
        if !applied {
            return false;
        }
        self.lock()
            .claim_executors
            .insert(claim.data.token.clone(), claim.submit.clone());
        self.editor_updated();
        self.dispatch_run(InputEvent::Claim { claim: claim.data });
        true
    }

    /// Replace the trigger span with one reference chip after revision CAS.
    pub fn insert_reference(&self, reference: ReferenceInsert, span: TokenSpan) -> bool {
        {
            let inner = self.lock();
            let phase = inner.core.state().phase;
            if !matches!(phase, InputPhase::Plain | InputPhase::Claimed)
                || span.draft_rev != inner.rev
            {
                return false;
            }
        }
        let tail = utf16_slice(&self.lock().projection.detect_text, span.end, span.end + 1)
            .unwrap_or_default();
        let applied = self
            .lock()
            .document
            .insert_reference_at(span, &reference, &tail);
        if applied {
            self.editor_updated();
        }
        applied
    }

    /// Consume one command token after business success.
    pub fn consume_token(&self, guard: ConsumeTokenGuard) -> bool {
        match guard {
            ConsumeTokenGuard::Span(span) => {
                if span.draft_rev != self.lock().rev || span.start == span.end {
                    return false;
                }
                let applied = self.lock().document.replace_text(span, "");
                if applied {
                    self.editor_updated();
                }
                applied
            }
            ConsumeTokenGuard::BareToken(token) => {
                if token.is_empty() || self.lock().projection.clipboard_text.trim() != token {
                    return false;
                }
                self.set_draft(DraftInput::Text(String::new()));
                true
            }
        }
    }

    /// Insert plain reference text over the pick-time span.
    pub fn insert_text(&self, text: &str, span: TokenSpan) -> bool {
        let (phase, disposed) = self.phase_and_disposed();
        if span.draft_rev != self.lock().rev || frozen(phase) || disposed {
            return false;
        }
        let applied = self.lock().document.replace_text(span, text);
        if applied {
            self.editor_updated();
        }
        applied
    }

    /// Surface a notice from outside the machine.
    pub fn notify(&self, level: NoticeLevel, text: &str) {
        let (store, notice) = {
            let mut inner = self.lock();
            inner.notice_seq += 1;
            let notice = InputNotice {
                level,
                text: text.to_owned(),
                seq: inner.notice_seq,
            };
            (inner.notices.clone(), notice)
        };
        store.set(Some(notice));
    }

    /// Native focus integration is supplied by the GPUI adapter; the facade is
    /// deliberately platform-neutral here.
    pub fn focus(&self) {}

    /// Tear down the shell and return every attachment the draft still holds.
    pub fn dispose(&self) -> Vec<DraftAttachmentId> {
        let retained = {
            let mut inner = self.lock();
            if inner.disposed {
                return Vec::new();
            }
            inner.disposed = true;
            std::mem::take(&mut inner.attachment_ids)
        };
        self.cancel_command_restore();
        self.dispatch_run(InputEvent::Release);
        retained
    }

    /// Bind the Conversation store writer.
    pub fn bind_draft_persistence(
        &self,
        write: Arc<dyn Fn(DraftSnapshot) + Send + Sync>,
    ) -> impl FnOnce() {
        let weak = Arc::downgrade(&self.inner);
        self.lock().persist_draft = Some(write.clone());
        move || {
            if let Some(inner) = weak.upgrade()
                && let Ok(mut inner) = inner.lock()
                && inner
                    .persist_draft
                    .as_ref()
                    .is_some_and(|current| Arc::ptr_eq(current, &write))
            {
                inner.persist_draft = None;
            }
        }
    }

    pub fn bind_file_picker(&self, picker: Arc<dyn FilePickerFace>) -> impl FnOnce() {
        let weak = Arc::downgrade(&self.inner);
        self.lock().file_picker = Some(picker.clone());
        move || {
            if let Some(inner) = weak.upgrade()
                && let Ok(mut inner) = inner.lock()
                && inner
                    .file_picker
                    .as_ref()
                    .is_some_and(|current| Arc::ptr_eq(current, &picker))
            {
                inner.file_picker = None;
            }
        }
    }

    pub fn can_pick_files(&self) -> bool {
        self.lock()
            .file_picker
            .as_ref()
            .is_some_and(|picker| picker.available())
    }

    pub fn pick_files(&self) -> bool {
        let picker = self.lock().file_picker.clone();
        let Some(picker) = picker else { return false };
        if !picker.available() {
            return false;
        }
        picker.open();
        true
    }

    fn commit_draft(&self, retain_suffix_of: Option<String>) {
        {
            let mut inner = self.lock();
            let retain_prefix_len = retain_suffix_of.and_then(|snapshot| {
                let clip = inner.projection.clipboard_text.clone();
                (clip != snapshot && clip.starts_with(&snapshot)).then(|| utf16_len(&snapshot))
            });
            inner.document.clear_committed(retain_prefix_len);
        }
        self.editor_updated();
    }

    fn notify_submission(&self, submission: Option<MessageSubmission>) {
        if let (Some(submission), Some(notify)) = (submission, &self.deps.message_submitted)
            && std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| notify(submission)))
                .is_err()
        {
            eprintln!("input submission observer failed");
        }
    }

    fn sink_serialized(&self, attempt: SubmitAttempt, draft: String, mode: InputSubmitMode) {
        self.notify_submission(attempt.submission.clone());
        let shell = self.clone();
        tokio::spawn(async move {
            let snapshot =
                snapshot_draft(draft.clone(), &attempt.occurrences, None, &attempt.quotes);
            let serialized = shell.serialize_prompt(snapshot, &attempt.signal).await;
            match serialized {
                Ok(text) => {
                    if shell.dead(&attempt) {
                        return;
                    }
                    if text.is_empty() && !draft.is_empty() && attempt.attachment_ids.is_empty() {
                        shell.apply_sink_outcome(
                            attempt,
                            SubmitOutcome {
                                kind: SubmitOutcomeKind::Success,
                                text: None,
                            },
                        );
                        return;
                    }
                    let accept_shell = shell.clone();
                    let accept_attempt = attempt.clone();
                    let accept: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
                        accept_shell.accept_sink(accept_attempt.clone());
                    });
                    let pending = (shell.deps.default_sink)(
                        text,
                        attempt.attachment_ids.clone(),
                        mode,
                        attempt.signal.clone(),
                        accept,
                    );
                    let outcome = pending.await;
                    if !shell.dead(&attempt) {
                        shell.apply_sink_outcome(attempt, outcome);
                    }
                }
                Err(error) => shell.fail_sink(attempt, error),
            }
        });
    }

    async fn serialize_prompt(
        &self,
        draft: DraftSnapshot,
        signal: &AbortSignal,
    ) -> Result<String, String> {
        serialize_draft_prompt(draft, |source, reference| {
            let signal = signal.clone();
            let triggers = self
                .deps
                .input_triggers
                .as_ref()
                .and_then(|resolve| resolve());
            async move {
                let Some(triggers) = triggers else {
                    return Err(format!("no serializer for reference source \"{source}\""));
                };
                if signal.aborted() {
                    return Err("aborted".into());
                }
                triggers
                    .serialize_reference(&source, &reference, signal)
                    .await
            }
        })
        .await
    }

    fn accept_sink(&self, attempt: SubmitAttempt) {
        if self.dead(&attempt)
            || self
                .lock()
                .core
                .sending_attempt()
                .is_none_or(|current| current.seq != attempt.seq)
        {
            return;
        }
        self.apply_sink_outcome(
            attempt,
            SubmitOutcome {
                kind: SubmitOutcomeKind::Success,
                text: None,
            },
        );
    }

    fn apply_sink_outcome(&self, attempt: SubmitAttempt, outcome: SubmitOutcome) {
        let accepted = outcome.kind == SubmitOutcomeKind::Success;
        if accepted && !attempt.attachment_ids.is_empty() {
            let mut inner = self.lock();
            inner
                .attachment_ids
                .retain(|id| !attempt.attachment_ids.contains(id));
        }
        self.dispatch_run(InputEvent::SinkSettled {
            attempt,
            ok: accepted,
            outcome: Some(outcome),
            message: None,
        });
    }

    fn fail_sink(&self, attempt: SubmitAttempt, error: String) {
        if self.dead(&attempt) {
            return;
        }
        self.dispatch_run(InputEvent::SinkSettled {
            attempt,
            ok: false,
            outcome: None,
            message: Some(error),
        });
    }

    fn adjudicate(&self, attempt: SubmitAttempt, draft: String) {
        let Some(resolve) = &self.deps.input_triggers else {
            self.dispatch_run(InputEvent::Adjudicated {
                attempt,
                outcome: None,
            });
            return;
        };
        let Some(triggers) = resolve() else {
            self.dispatch_run(InputEvent::Adjudicated {
                attempt,
                outcome: None,
            });
            return;
        };
        let shell = self.clone();
        let attachments = self.lock().attachment_ids.len();
        tokio::spawn(async move {
            match triggers
                .adjudicate(draft.trim(), attempt.signal.clone(), attachments)
                .await
            {
                Ok(outcome) => {
                    if shell.dead(&attempt) {
                        return;
                    }
                    if let Some(ExecutablePickOutcome::Claim(claim)) = &outcome {
                        shell
                            .lock()
                            .claim_executors
                            .insert(claim.data.token.clone(), claim.submit.clone());
                    }
                    let machine_outcome = outcome
                        .as_ref()
                        .and_then(|outcome| outcome.machine_outcome());
                    shell.dispatch_run(InputEvent::Adjudicated {
                        attempt,
                        outcome: machine_outcome,
                    });
                }
                Err(message) => {
                    if !shell.dead(&attempt) {
                        shell.dispatch_run(InputEvent::AdjudicationFailed { attempt, message });
                    }
                }
            }
        });
    }

    fn begin_submit(&self, attempt: SubmitAttempt, claim: CommandClaim, args: String) {
        let attachment_ids = if claim.attachments == Some(true) {
            attempt.attachment_ids.clone()
        } else {
            Vec::new()
        };
        let submit = self.lock().claim_executors.get(&claim.token).cloned();
        let shell = self.clone();
        tokio::spawn(async move {
            let result: Result<SubmitOutcome, String> = async {
                let attachments = if attachment_ids.is_empty() {
                    Vec::new()
                } else {
                    shell
                        .deps
                        .command_attachments
                        .serialize(&attachment_ids)
                        .await?
                };
                if shell.dead(&attempt) {
                    return Err("aborted".into());
                }
                let Some(submit) = submit else {
                    return Err("command failed".into());
                };
                Ok(submit(args, attachments).await)
            }
            .await;
            if shell.dead(&attempt) {
                return;
            }
            match result {
                Ok(outcome) => {
                    if outcome.kind == SubmitOutcomeKind::Success && !attachment_ids.is_empty() {
                        shell
                            .lock()
                            .attachment_ids
                            .retain(|id| !attachment_ids.contains(id));
                        shell.deps.command_attachments.release(&attachment_ids);
                    }
                    let command = shell.lock().projection.command.clone();
                    shell.dispatch_run(InputEvent::SubmitSettled {
                        attempt,
                        ok: outcome.kind == SubmitOutcomeKind::Success,
                        command,
                        outcome: Some(outcome),
                        message: None,
                    });
                }
                Err(message) => {
                    if message == "aborted" {
                        return;
                    }
                    let command = shell.lock().projection.command.clone();
                    shell.dispatch_run(InputEvent::SubmitSettled {
                        attempt,
                        ok: false,
                        command,
                        outcome: None,
                        message: Some(message),
                    });
                }
            }
        });
    }

    fn dead(&self, attempt: &SubmitAttempt) -> bool {
        self.lock().disposed || attempt.signal.aborted()
    }
}

/// Prompt history recall direction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecallDirection {
    Older,
    Newer,
}

fn push_text(tokens: &mut Vec<(bool, String)>, text: &str) {
    if text.is_empty() {
        return;
    }
    if let Some((false, last)) = tokens.last_mut() {
        last.push_str(text);
    } else {
        tokens.push((false, text.to_owned()));
    }
}

fn normalize_quote_boundaries(tokens: Vec<(bool, String)>) -> Vec<(bool, String)> {
    const SEPARATOR: &str = "\n\n";
    let mut normalized = Vec::<(bool, String)>::new();
    for token in tokens {
        if !token.0 {
            push_text(&mut normalized, &token.1);
            continue;
        }
        let mut pop_previous = false;
        if let Some((false, previous)) = normalized.last_mut() {
            *previous = previous.trim_end().to_owned();
            if !previous.is_empty() {
                previous.push_str(SEPARATOR);
            } else {
                pop_previous = true;
            }
        }
        if pop_previous {
            normalized.pop();
        }
        if normalized.last().is_some_and(|(quote, _)| *quote) {
            normalized.push((false, SEPARATOR.to_owned()));
        }
        normalized.push(token);
    }
    for index in 0..normalized.len() {
        if !normalized[index].0 {
            continue;
        }
        let separator_chain = normalized.get(index + 2).is_some_and(|(quote, _)| *quote);
        let Some((false, next)) = normalized.get_mut(index + 1) else {
            continue;
        };
        if next.as_str() == SEPARATOR && separator_chain {
            continue;
        }
        *next = next.trim_start().to_owned();
        if !next.is_empty() {
            *next = format!("{SEPARATOR}{next}");
        }
    }
    normalized
        .into_iter()
        .filter(|(quote, text)| *quote || !text.is_empty())
        .collect()
}

/// Serialize the captured draft through reference codecs, formatting quotes as Markdown.
pub async fn serialize_draft_prompt<FutureT>(
    draft: DraftSnapshot,
    mut serialize_reference: impl FnMut(String, String) -> FutureT,
) -> Result<String, String>
where
    FutureT: Future<Output = Result<String, String>>,
{
    let mut references = Vec::new();
    for reference in &draft.references {
        references.push((
            reference.offset,
            reference.length,
            false,
            serialize_reference(reference.source.clone(), reference.ref_id.clone()).await?,
        ));
    }
    let mut spans = references;
    for quote in draft.quotes.as_deref().unwrap_or(&[]) {
        spans.push((quote.offset, quote.length, true, quote.text.clone()));
    }
    spans.sort_by_key(|(offset, ..)| *offset);
    let mut tokens = Vec::<(bool, String)>::new();
    let mut cursor = 0usize;
    for (offset, length, quote, replacement) in spans {
        if let Some(text) = utf16_slice(&draft.text, cursor, offset) {
            push_text(&mut tokens, &text);
        }
        if quote {
            tokens.push((true, replacement));
        } else {
            push_text(&mut tokens, &replacement);
        }
        cursor = offset + length;
    }
    if let Some(text) = utf16_slice(&draft.text, cursor, utf16_len(&draft.text)) {
        push_text(&mut tokens, &text);
    }
    if let Some((false, first)) = tokens.first_mut() {
        *first = first.trim_start().to_owned();
    }
    if let Some((false, last)) = tokens.last_mut() {
        *last = last.trim_end().to_owned();
    }
    Ok(normalize_quote_boundaries(tokens)
        .into_iter()
        .map(|(quote, text)| {
            if quote {
                format_quote_text(&text)
            } else {
                text
            }
        })
        .collect::<Vec<_>>()
        .join(""))
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn loaded_prompts_fold_consecutive_repeats_newest_first() {
        let entries = vec![
            SessionEventLikeEntry::event(super::super::location_index::SessionEvent::new(
                1.0,
                "user/message",
                json!({"source":{"kind":"user"},"content":[{"type":"text","text":"same"}]}),
            )),
            SessionEventLikeEntry::event(super::super::location_index::SessionEvent::new(
                2.0,
                "user/message",
                json!({"source":{"kind":"user"},"content":[{"type":"text","text":"same"}]}),
            )),
            SessionEventLikeEntry::event(super::super::location_index::SessionEvent::new(
                3.0,
                "user/message",
                json!({"source":{"kind":"user"},"content":[{"type":"text","text":"new"}]}),
            )),
        ];
        let prompts = loaded_prompts(&entries);
        assert_eq!(prompts.len(), 2);
        assert_eq!(prompts[0].text, "new");
        assert_eq!(prompts[1].oldest, 1.0);
        assert_eq!(prompts[1].newest, 2.0);
    }

    #[test]
    fn guard_tiers_match_machine_phases() {
        assert_eq!(guard_of(InputPhase::Plain), GuardTier::Plain);
        assert_eq!(guard_of(InputPhase::Claimed), GuardTier::Claimed);
        assert_eq!(guard_of(InputPhase::Sending), GuardTier::Frozen);
        assert!(frozen(InputPhase::Adjudicating));
    }
}
