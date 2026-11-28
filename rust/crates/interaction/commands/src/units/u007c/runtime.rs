//! Plugin-owned human-command registry shared by interactive UI adapters.
//! Mirrors `packages/interaction/commands/src/index.ts`.
//!
//! Cross-lane facades documented for the integration pass:
//! - [`CommandAgent`] / [`CommandSessionLog`] stand in for the `dsh-agent` /
//!   `dsh-session` lanes: the executor needs the receiving agent's scoped-layer
//!   key and a log-only session event sink, nothing more.
//! - [`CommandAttachmentStore`] stands in for `dsh-attachment`'s
//!   `AttachmentStore.saveImages` batch admission.
//! - [`AttachmentError`] mirrors `dsh-attachment`'s coded error so protocol
//!   error routing keeps the exact stable codes.
//! - [`AbortSignal`] / [`AbortController`] mirror the DOM cancellation pair
//!   the wire protocol exposes per request.

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock, Weak};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use dsh_prelude::async_trait;
use serde::{Deserialize, Serialize};
use tokio::sync::Notify;

use super::brand::{CommandDefinitionId, CommandId};
use super::types::CommandExecution;
use super::types::{
    CommandAttachmentBlock, CommandDescriptor, CommandDoneEvent, CommandDoneKind,
    CommandInputDescriptor, CommandResult, CommandRunEvent, CommandSource, CommandSubmitAttachment,
    EncodedImageAttachment, FileAttachmentRef, ImageAttachmentRef, ImageMediaType, ParsedCommand,
};

/// TypeScript's maximum safe integer; `sourceEventSeq` validation bound.
pub const MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;

/// The exact `String(COMMAND_NAME)` rendering of the registration regex.
const COMMAND_NAME_PATTERN_RENDER: &str = "/^[a-z][a-z0-9_-]*$/u";

/// Opaque key isolating one agent's scoped command registrations.
///
/// Cross-lane facade for the `dsh-scope` lane's `ScopeKey`; identity is the
/// agent's stable scope identity string.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ScopeKey(String);

impl ScopeKey {
    pub fn new(key: impl Into<String>) -> Self {
        Self(key.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

// ---------------------------------------------------------------------------
// Cancellation
// ---------------------------------------------------------------------------

struct AbortState {
    aborted: AtomicBool,
    /// Rendered abort reason; absent reasons settle as `command aborted`.
    reason: Mutex<Option<String>>,
    notify: Notify,
}

/// Cancellation signal owned by the UI request, mirroring `AbortSignal`.
#[derive(Clone)]
pub struct AbortSignal {
    state: Arc<AbortState>,
}

impl AbortSignal {
    pub fn aborted(&self) -> bool {
        self.state.aborted.load(Ordering::Acquire)
    }

    /// The signal's normalized abort error message when already aborted.
    pub fn cancellation(&self) -> Option<String> {
        self.aborted().then(|| self.abort_message())
    }

    fn abort_message(&self) -> String {
        self.state
            .reason
            .lock()
            .expect("abort reason poisoned")
            .clone()
            .unwrap_or_else(|| "command aborted".to_owned())
    }

    /// Resolve once the signal aborts. Returns immediately when pre-aborted.
    pub async fn wait(&self) {
        loop {
            if self.aborted() {
                return;
            }
            self.state.notify.notified().await;
        }
    }
}

/// Owning controller for one [`AbortSignal`].
pub struct AbortController {
    state: Arc<AbortState>,
}

impl AbortController {
    pub fn new() -> (Self, AbortSignal) {
        let state = Arc::new(AbortState {
            aborted: AtomicBool::new(false),
            reason: Mutex::new(None),
            notify: Notify::new(),
        });
        (
            Self {
                state: state.clone(),
            },
            AbortSignal { state },
        )
    }

    /// Abort with an optional rendered reason. Mirrors `AbortController.abort`:
    /// an `Error` reason propagates itself, a string reason becomes its message,
    /// and anything else settles as `command aborted`. Rust reasons are
    /// pre-rendered strings, so a present reason is used verbatim.
    pub fn abort(&self, reason: Option<String>) {
        *self.state.reason.lock().expect("abort reason poisoned") = reason;
        self.state.aborted.store(true, Ordering::Release);
        self.state.notify.notify_waiters();
    }
}

// ---------------------------------------------------------------------------
// Attachment facades
// ---------------------------------------------------------------------------

/// Stable attachment failure codes used for protocol error routing; exact
/// mirror of `dsh-attachment`'s `ATTACHMENT_ERROR_CODES`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AttachmentErrorCode {
    #[serde(rename = "TOO_MANY_IMAGES")]
    TooManyImages,
    #[serde(rename = "IMAGES_TOO_LARGE")]
    ImagesTooLarge,
    #[serde(rename = "UNSUPPORTED_IMAGE_TYPE")]
    UnsupportedImageType,
    #[serde(rename = "INVALID_IMAGE_BASE64")]
    InvalidImageBase64,
    #[serde(rename = "INVALID_IMAGE")]
    InvalidImage,
    #[serde(rename = "IMAGE_TYPE_MISMATCH")]
    ImageTypeMismatch,
    #[serde(rename = "IMAGE_TOO_LARGE")]
    ImageTooLarge,
    #[serde(rename = "IMAGE_TOO_MANY_PIXELS")]
    ImageTooManyPixels,
    #[serde(rename = "IMAGE_DIMENSION_TOO_LARGE")]
    ImageDimensionTooLarge,
    #[serde(rename = "INVALID_FILE_BASE64")]
    InvalidFileBase64,
    #[serde(rename = "INVALID_ATTACHMENT_REF")]
    InvalidAttachmentRef,
    #[serde(rename = "ATTACHMENT_CORRUPT")]
    AttachmentCorrupt,
    #[serde(rename = "ATTACHMENT_WRITE_FAILED")]
    AttachmentWriteFailed,
    #[serde(rename = "ATTACHMENT_NOT_FOUND")]
    AttachmentNotFound,
    #[serde(rename = "ATTACHMENT_READ_FAILED")]
    AttachmentReadFailed,
    #[serde(rename = "ATTACHMENT_PROJECTION_UNSUPPORTED")]
    AttachmentProjectionUnsupported,
    #[serde(rename = "IMAGE_REQUEST_TOO_LARGE")]
    ImageRequestTooLarge,
    #[serde(rename = "ATTACHMENT_FILES_UNSUPPORTED")]
    AttachmentFilesUnsupported,
}

impl AttachmentErrorCode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::TooManyImages => "TOO_MANY_IMAGES",
            Self::ImagesTooLarge => "IMAGES_TOO_LARGE",
            Self::UnsupportedImageType => "UNSUPPORTED_IMAGE_TYPE",
            Self::InvalidImageBase64 => "INVALID_IMAGE_BASE64",
            Self::InvalidImage => "INVALID_IMAGE",
            Self::ImageTypeMismatch => "IMAGE_TYPE_MISMATCH",
            Self::ImageTooLarge => "IMAGE_TOO_LARGE",
            Self::ImageTooManyPixels => "IMAGE_TOO_MANY_PIXELS",
            Self::ImageDimensionTooLarge => "IMAGE_DIMENSION_TOO_LARGE",
            Self::InvalidFileBase64 => "INVALID_FILE_BASE64",
            Self::InvalidAttachmentRef => "INVALID_ATTACHMENT_REF",
            Self::AttachmentCorrupt => "ATTACHMENT_CORRUPT",
            Self::AttachmentWriteFailed => "ATTACHMENT_WRITE_FAILED",
            Self::AttachmentNotFound => "ATTACHMENT_NOT_FOUND",
            Self::AttachmentReadFailed => "ATTACHMENT_READ_FAILED",
            Self::AttachmentProjectionUnsupported => "ATTACHMENT_PROJECTION_UNSUPPORTED",
            Self::ImageRequestTooLarge => "IMAGE_REQUEST_TOO_LARGE",
            Self::AttachmentFilesUnsupported => "ATTACHMENT_FILES_UNSUPPORTED",
        }
    }
}

/// Coded attachment failure, mirroring `dsh-attachment`'s `AttachmentError`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AttachmentError {
    pub message: String,
    pub code: AttachmentErrorCode,
}

impl AttachmentError {
    pub fn new(message: impl Into<String>, code: AttachmentErrorCode) -> Self {
        Self {
            message: message.into(),
            code,
        }
    }
}

impl std::fmt::Display for AttachmentError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for AttachmentError {}

/// Store input for one decoded upload, mirroring `SaveImageAttachment`.
#[derive(Clone, Debug)]
pub struct SaveImageAttachment {
    pub data: Vec<u8>,
    pub media_type: ImageMediaType,
    pub name: Option<String>,
}

/// Batch image admission surface of the deployment attachment store.
/// Cross-lane facade for `dsh-attachment`'s `AttachmentStore.saveImages`:
/// count and aggregate-byte limits, media-type and per-image validation, and
/// ordered commit all belong to the implementing store.
#[async_trait]
pub trait CommandAttachmentStore: Send + Sync {
    async fn save_images(
        &self,
        inputs: Vec<SaveImageAttachment>,
    ) -> Result<Vec<ImageAttachmentRef>, AttachmentError>;
}

/// Decode one image upload payload while rejecting non-canonical base64 forms.
fn decode_canonical_base64(data: &str) -> Result<Vec<u8>, AttachmentError> {
    let invalid = || {
        AttachmentError::new(
            "Image upload is not canonical base64.",
            AttachmentErrorCode::InvalidImageBase64,
        )
    };
    if data.is_empty() {
        return Err(invalid());
    }
    let decoded = BASE64.decode(data).map_err(|_| invalid())?;
    if BASE64.encode(&decoded) != data {
        return Err(invalid());
    }
    Ok(decoded)
}

/// Admit one wire image batch: enforce canonical base64 on every member, then
/// delegate batch admission to the store. Mirrors `admitEncodedImages`.
pub async fn admit_encoded_images(
    store: &dyn CommandAttachmentStore,
    images: &[EncodedImageAttachment],
) -> Result<Vec<ImageAttachmentRef>, AttachmentError> {
    let inputs = images
        .iter()
        .map(|image| {
            Ok(SaveImageAttachment {
                data: decode_canonical_base64(&image.data)?,
                media_type: image.media_type,
                name: image.name.clone(),
            })
        })
        .collect::<Result<Vec<_>, AttachmentError>>()?;
    store.save_images(inputs).await
}

// ---------------------------------------------------------------------------
// Agent / session facades
// ---------------------------------------------------------------------------

/// Failure of a log-only lifecycle append. The `command/run` append failure
/// fails the execution loud with this error.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandLogError(pub String);

impl std::fmt::Display for CommandLogError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for CommandLogError {}

/// Log-only session event sink of the receiving agent's session. Implementors
/// append `command/run`/`command/done` directly: no turn wraps them and no
/// flush is forced — persistence drains at ordinary checkpoints.
pub trait CommandSessionLog: Send + Sync {
    fn append_command_run(&self, event: CommandRunEvent) -> Result<(), CommandLogError>;
    fn append_command_done(&self, event: CommandDoneEvent) -> Result<(), CommandLogError>;
}

/// Cross-lane facade for the exact receiving agent: its scoped-layer key and
/// its session's lifecycle sink. Everything else the TypeScript `Agent`
/// carries is invisible to this registry.
pub trait CommandAgent: Send + Sync {
    fn scope_key(&self) -> ScopeKey;
    fn session_log(&self) -> Arc<dyn CommandSessionLog>;
}

/// Host resolver for Session-scoped staged file-upload receipts.
pub type CommandFileReceiptResolver =
    Arc<dyn Fn(&dyn CommandAgent, &str) -> Option<FileAttachmentRef> + Send + Sync>;

// ---------------------------------------------------------------------------
// Command definitions and handlers
// ---------------------------------------------------------------------------

/// Invocation passed to one registered command handler.
pub struct CommandInvocation {
    /// Pairing id already written to this invocation's `command/run` event.
    pub command_id: CommandId,
    /// Exact agent whose UI received the command.
    pub agent: Arc<dyn CommandAgent>,
    /// Exact text following the registered command name, including separator
    /// whitespace.
    pub raw_input: String,
    /// Durably admitted image and file blocks accompanying this invocation,
    /// in submission order; empty unless the definition declares
    /// `input.attachments`.
    pub attachments: Vec<CommandAttachmentBlock>,
    /// Cancellation signal owned by the UI request.
    pub signal: AbortSignal,
}

/// One registered command handler. Fallible like its TypeScript counterpart:
/// a thrown or aborted handler settles as `kind: 'error'` with the rendered
/// failure and the error propagates to the executor caller.
#[async_trait]
pub trait CommandHandler: Send + Sync {
    async fn invoke(
        &self,
        invocation: CommandInvocation,
    ) -> Result<CommandResult, Box<dyn std::error::Error + Send + Sync>>;
}

/// Discovery metadata and direct UI handler of one command registration.
pub struct CommandDefinition {
    pub definition_id: Option<CommandDefinitionId>,
    pub name: String,
    pub description: String,
    pub input: Option<CommandInputDescriptor>,
    /// When `Some(false)`, the input payload is omitted from `command/run`
    /// because an authoritative domain event owns it.
    pub record_input: Option<bool>,
    pub handler: Arc<dyn CommandHandler>,
}

/// Definition rejection raised before invalid metadata can reach a UI
/// protocol. Messages are verbatim the TypeScript `TypeError` texts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandDefinitionError(pub String);

impl std::fmt::Display for CommandDefinitionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for CommandDefinitionError {}

/// Whether one ASCII byte may continue a command name.
fn is_name_char(byte: u8) -> bool {
    byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_' || byte == b'-'
}

/// Whether one byte matches the registration/parse name shape
/// `[a-z][a-z0-9_-]*` in full.
fn is_valid_command_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    match bytes.first() {
        Some(first) if first.is_ascii_lowercase() => bytes[1..].iter().all(|&b| is_name_char(b)),
        _ => false,
    }
}

/// Parse an exact slash command without normalizing its trailing input.
///
/// Returns `None` when the line is not a command. Mirrors `parseCommand`:
/// `/^\/([a-z][a-z0-9_-]*)(?=$|[\t\n\r ])/u` — the name must be followed by
/// the end of the line or one of tab, LF, CR, or space, and `raw_input` keeps
/// that separator whitespace.
pub fn parse_command(line: &str) -> Option<ParsedCommand> {
    let bytes = line.as_bytes();
    if bytes.first() != Some(&b'/') {
        return None;
    }
    let mut end = 1;
    while end < bytes.len() && is_name_char(bytes[end]) {
        end += 1;
    }
    // The first capture requires a lowercase ASCII head, so a name of length
    // zero — or one whose head is not lowercase — cannot match.
    if end == 1 || !bytes[1].is_ascii_lowercase() {
        return None;
    }
    match bytes.get(end) {
        None | Some(b'\t') | Some(b'\n') | Some(b'\r') | Some(b' ') => {}
        _ => return None,
    }
    Some(ParsedCommand {
        name: line[1..end].to_owned(),
        raw_input: line[end..].to_owned(),
    })
}

struct RegisteredCommand {
    descriptor: CommandDescriptor,
    record_input: Option<bool>,
    handler: Arc<dyn CommandHandler>,
}

/// Reject invalid command metadata before it can reach a UI protocol.
/// Mirrors `normalizeDefinition`; typeof-shaped rejections that the Rust
/// types already make impossible are omitted.
fn normalize_definition(
    definition: CommandDefinition,
) -> Result<RegisteredCommand, CommandDefinitionError> {
    if !is_valid_command_name(&definition.name) {
        return Err(CommandDefinitionError(format!(
            "command name \"{}\" must match {}",
            definition.name, COMMAND_NAME_PATTERN_RENDER
        )));
    }
    if definition.description.trim().is_empty() {
        return Err(CommandDefinitionError(format!(
            "command \"{}\" description must not be empty",
            definition.name
        )));
    }
    let input = match definition.input {
        None => None,
        Some(raw) => {
            if raw.hint.trim().is_empty() {
                return Err(CommandDefinitionError(format!(
                    "command \"{}\" input hint must not be empty",
                    definition.name
                )));
            }
            Some(CommandInputDescriptor {
                hint: raw.hint,
                attachments: match raw.attachments {
                    Some(true) => Some(true),
                    _ => None,
                },
            })
        }
    };
    let descriptor = CommandDescriptor {
        definition_id: definition.definition_id,
        name: definition.name,
        description: definition.description,
        input,
    };
    Ok(RegisteredCommand {
        descriptor,
        record_input: definition.record_input,
        handler: definition.handler,
    })
}

/// Validate a handler result at the registry boundary. Mirrors
/// `normalizeResult`; messages are verbatim the TypeScript `TypeError` texts.
pub fn normalize_result(command: &str, result: &CommandResult) -> Result<(), String> {
    match result {
        CommandResult::Success {
            source_event_seq, ..
        } => {
            if let Some(seq) = source_event_seq
                && *seq > MAX_SAFE_INTEGER
            {
                return Err(format!(
                    "command \"{command}\" success sourceEventSeq must be a non-negative safe integer when supplied"
                ));
            }
            Ok(())
        }
        CommandResult::Error { text } => {
            if text.trim().is_empty() {
                return Err(format!(
                    "command \"{command}\" error text must be a non-empty string"
                ));
            }
            Ok(())
        }
    }
}

// ---------------------------------------------------------------------------
// Registry
// ---------------------------------------------------------------------------

type ChangeCallback = Arc<dyn Fn() + Send + Sync>;

struct Layer {
    /// Name-keyed registrations of one global or scoped layer. Insertion
    /// order is unobservable: the effective view is consumed by exact-name
    /// lookup or by `list`, which sorts by name.
    commands: HashMap<String, Arc<RegisteredCommand>>,
}

impl Layer {
    fn is_empty(&self) -> bool {
        self.commands.is_empty()
    }
}

struct RegistryState {
    /// Global registrations, shadowed per agent by scoped layers.
    global: Layer,
    /// Per-agent scoped registrations keyed by the agent's scope identity.
    scoped: HashMap<ScopeKey, Layer>,
    /// Sole authority resolving staged file receipts for command submissions.
    file_receipt_resolver: Option<CommandFileReceiptResolver>,
    /// Optional deployment attachment store, mirroring `ctx.get('attachments')`.
    attachment_store: Option<Arc<dyn CommandAttachmentStore>>,
}

/// Human-command registry. Plain-context definitions are global; definitions
/// registered with a scope shadow globals for that agent.
pub struct CommandRuntime {
    state: Arc<RwLock<RegistryState>>,
    /// Monotonic per-instance counter behind `mint_command_id`.
    command_seq: AtomicU64,
    /// Instance token keeping minted ids unique across process restarts over
    /// one resumed log.
    instance_token: String,
    listeners: Arc<Mutex<Vec<(u64, ChangeCallback)>>>,
    next_listener_id: AtomicU64,
}

impl Default for CommandRuntime {
    fn default() -> Self {
        Self::new()
    }
}

impl CommandRuntime {
    pub fn new() -> Self {
        // First 8 characters of a randomUUID, mirroring the TypeScript token.
        let instance_token = dsh_prelude::uuid::Uuid::new_v4()
            .to_string()
            .chars()
            .take(8)
            .collect();
        Self {
            state: Arc::new(RwLock::new(RegistryState {
                global: Layer {
                    commands: HashMap::new(),
                },
                scoped: HashMap::new(),
                file_receipt_resolver: None,
                attachment_store: None,
            })),
            command_seq: AtomicU64::new(0),
            instance_token,
            listeners: Arc::new(Mutex::new(Vec::new())),
            next_listener_id: AtomicU64::new(0),
        }
    }

    /// Install or remove the deployment attachment store, mirroring the
    /// optional `attachments` service composition.
    pub fn set_attachment_store(&self, store: Option<Arc<dyn CommandAttachmentStore>>) {
        self.state
            .write()
            .expect("commands registry poisoned")
            .attachment_store = store;
    }

    /// Observe registry mutations. Observer failures are contained and cannot
    /// veto the mutation. Returns the exact disposer.
    pub fn on_change(&self, callback: ChangeCallback) -> ChangeListenerRegistration {
        let id = self.next_listener_id.fetch_add(1, Ordering::Relaxed);
        self.listeners
            .lock()
            .expect("commands listeners poisoned")
            .push((id, callback));
        ChangeListenerRegistration {
            listeners: Arc::downgrade(&self.listeners),
            id,
        }
    }

    /// Register a global (`scope: None`) or agent-scoped command.
    ///
    /// Returns the exact effect disposer that unregisters this definition.
    pub fn register(
        self: &Arc<Self>,
        definition: CommandDefinition,
        scope: Option<ScopeKey>,
    ) -> Result<CommandRegistration, CommandDefinitionError> {
        let registered = Arc::new(normalize_definition(definition)?);
        let name = registered.descriptor.name.clone();
        {
            let mut state = self.state.write().expect("commands registry poisoned");
            let layer = match &scope {
                None => &mut state.global,
                Some(key) => state.scoped.entry(key.clone()).or_insert_with(|| Layer {
                    commands: HashMap::new(),
                }),
            };
            if layer.commands.contains_key(&name) {
                return Err(CommandDefinitionError(match &scope {
                    None => format!(
                        "command \"{name}\" is already registered (for a per-agent variant, mount a command-injected plugin under that agent's `agent.ctx`)"
                    ),
                    Some(_) => format!("command \"{name}\" is already registered in this scope"),
                }));
            }
            layer.commands.insert(name.clone(), registered.clone());
        }
        self.notify_change();
        Ok(CommandRegistration {
            runtime: Arc::downgrade(self),
            scope,
            name,
            registered,
            active: true,
        })
    }

    /// Register the sole authority that resolves staged file receipts for
    /// command submissions. Returns the disposer that removes this exact
    /// resolver.
    pub fn register_file_receipt_resolver(
        self: &Arc<Self>,
        resolver: CommandFileReceiptResolver,
    ) -> Result<FileReceiptResolverRegistration, String> {
        let mut state = self.state.write().expect("commands registry poisoned");
        if state.file_receipt_resolver.is_some() {
            return Err("commands: a file receipt resolver is already registered".to_owned());
        }
        state.file_receipt_resolver = Some(resolver.clone());
        drop(state);
        Ok(FileReceiptResolverRegistration {
            runtime: Arc::downgrade(self),
            resolver,
            active: true,
        })
    }

    /// List the effective immutable command descriptors for one agent scope,
    /// name-sorted after scoped shadowing. Mirrors the `list` Remote.
    pub fn list(&self, scope: Option<&ScopeKey>) -> Vec<CommandDescriptor> {
        let view = self.view(scope);
        let mut descriptors: Vec<CommandDescriptor> = view
            .values()
            .map(|command| command.descriptor.clone())
            .collect();
        // Names are unique in the effective view, so equality is impossible.
        descriptors.sort_by(|left, right| left.name.cmp(&right.name));
        descriptors
    }

    /// Resolve one effective command definition's handler-free descriptor and
    /// registration by exact name. Mirrors `find`.
    pub fn find(&self, scope: Option<&ScopeKey>, name: &str) -> Option<CommandDescriptor> {
        self.view(scope).get(name).map(|c| c.descriptor.clone())
    }

    /// Effective name-keyed view: global definitions overlaid by exact scoped
    /// shadows. Mirrors `ScopedLayers.merge`.
    fn view(&self, scope: Option<&ScopeKey>) -> HashMap<String, Arc<RegisteredCommand>> {
        let state = self.state.read().expect("commands registry poisoned");
        let mut view = state.global.commands.clone();
        if let Some(key) = scope
            && let Some(layer) = state.scoped.get(key)
        {
            for (name, command) in &layer.commands {
                view.insert(name.clone(), command.clone());
            }
        }
        view
    }

    /// Mint the next pairing id (monotonic; instance-token-prefixed so a
    /// resumed log never repeats one).
    fn mint_command_id(&self) -> CommandId {
        let seq = self.command_seq.fetch_add(1, Ordering::Relaxed) + 1;
        CommandId::new(format!("cmd-{}-{seq}", self.instance_token))
    }

    /// Notify every registry observer without making UI refresh load-bearing.
    /// One synchronous panic starves no later listener, mirroring the
    /// per-callback containment of the TypeScript emit loop.
    fn notify_change(&self) {
        let callbacks: Vec<ChangeCallback> = self
            .listeners
            .lock()
            .expect("commands listeners poisoned")
            .iter()
            .map(|(_, cb)| cb.clone())
            .collect();
        for callback in callbacks {
            if let Err(payload) = catch_unwind(AssertUnwindSafe(|| callback())) {
                let rendered = payload
                    .downcast_ref::<&str>()
                    .map(|s| (*s).to_owned())
                    .or_else(|| payload.downcast_ref::<String>().cloned())
                    .unwrap_or_else(|| "<unrenderable thrown value>".to_owned());
                tracing::warn!("commands/change listener threw: {rendered}");
            }
        }
    }

    /// Parse and execute a known command without sending it to the model.
    ///
    /// A resolved command's lifecycle is logged: `command/run` is appended
    /// before the handler is invoked and `command/done` after settlement (a
    /// thrown or aborted handler settles as `kind: 'error'`). Admission
    /// misses (syntax or unknown name) log nothing. A `command/run` append
    /// failure fails the execution loud; a `command/done` append failure on
    /// the handler-failure path is contained so the handler's own error stays
    /// the reported failure.
    ///
    /// Returns `Ok(None)` when syntax or name does not resolve.
    pub async fn execute(
        &self,
        agent: Arc<dyn CommandAgent>,
        line: &str,
        submitted_attachments: &[CommandSubmitAttachment],
        signal: &AbortSignal,
    ) -> Result<Option<CommandExecution>, CommandExecuteError> {
        let Some(parsed) = parse_command(line) else {
            return Ok(None);
        };
        let scope = agent.scope_key();
        let Some(command) = self.view(Some(&scope)).get(&parsed.name).cloned() else {
            return Ok(None);
        };
        if let Some(message) = signal.cancellation() {
            return Err(CommandExecuteError::aborted(message));
        }
        let command_id = self.mint_command_id();
        let log = agent.session_log();
        log.append_command_run(CommandRunEvent {
            command_id: command_id.clone(),
            name: parsed.name.clone(),
            args: match command.record_input {
                Some(false) => None,
                _ => Some(parsed.raw_input.clone()),
            },
            source: CommandSource::User,
        })
        .map_err(CommandExecuteError::log)?;
        let settle = |result: CommandResult| -> Result<CommandExecution, CommandExecuteError> {
            let (kind, text, source_event_seq) = match &result {
                CommandResult::Success {
                    text,
                    source_event_seq,
                } => (CommandDoneKind::Success, text.clone(), *source_event_seq),
                CommandResult::Error { text } => (CommandDoneKind::Error, Some(text.clone()), None),
            };
            log.append_command_done(CommandDoneEvent {
                command_id: command_id.clone(),
                kind,
                text,
                source_event_seq: match kind {
                    CommandDoneKind::Success => source_event_seq,
                    CommandDoneKind::Error => None,
                },
            })
            .map_err(CommandExecuteError::log)?;
            Ok(CommandExecution {
                command_id: command_id.clone(),
                result,
            })
        };
        let mut attachments: Vec<CommandAttachmentBlock> = Vec::new();
        if !submitted_attachments.is_empty() {
            let accepts = command
                .descriptor
                .input
                .as_ref()
                .and_then(|input| input.attachments)
                == Some(true);
            if !accepts {
                return settle(CommandResult::Error {
                    text: format!("/{} does not accept attachments", parsed.name),
                })
                .map(Some);
            }
            let store = {
                self.state
                    .read()
                    .expect("commands registry poisoned")
                    .attachment_store
                    .clone()
            };
            let Some(store) = store else {
                return settle(CommandResult::Error {
                    text: format!(
                        "/{}: attachments are unavailable because no attachment store is composed",
                        parsed.name
                    ),
                })
                .map(Some);
            };
            let resolver = {
                self.state
                    .read()
                    .expect("commands registry poisoned")
                    .file_receipt_resolver
                    .clone()
            };
            match admit_command_attachments(&*store, submitted_attachments, |receipt_id| {
                resolver.as_ref().and_then(|r| r(&*agent, receipt_id))
            })
            .await
            {
                Ok(admitted) => attachments = admitted,
                Err(error) => {
                    // Every admission failure is a coded AttachmentError —
                    // caller-correctable — so it settles as an error result
                    // before the handler runs. In the TypeScript original a
                    // non-conforming store could throw a non-AttachmentError
                    // that instead settles thrown; the typed Rust store
                    // contract makes that shape impossible.
                    return settle(CommandResult::Error {
                        text: error.message,
                    })
                    .map(Some);
                }
            }
            // Cancellation must be honored BEFORE the handler runs: admission
            // may await slow storage, and a handler entered after the caller
            // cancelled would mutate state the retrying caller then duplicates.
            if let Some(message) = signal.cancellation() {
                let error = CommandExecuteError::aborted(message);
                self.settle_thrown(&*log, &parsed.name, &command_id, &error);
                return Err(error);
            }
        }
        let invocation = CommandInvocation {
            command_id: command_id.clone(),
            agent: agent.clone(),
            raw_input: parsed.raw_input.clone(),
            attachments,
            signal: signal.clone(),
        };
        let handler = command.handler.clone();
        let outcome = with_abort(handler.invoke(invocation), signal).await;
        let result = match outcome {
            Ok(result) => match normalize_result(&parsed.name, &result) {
                Ok(()) => result,
                Err(message) => {
                    let error = CommandExecuteError::handler(message);
                    self.settle_thrown(&*log, &parsed.name, &command_id, &error);
                    return Err(error);
                }
            },
            Err(message) => {
                let error = CommandExecuteError::handler(message);
                self.settle_thrown(&*log, &parsed.name, &command_id, &error);
                return Err(error);
            }
        };
        settle(result).map(Some)
    }

    /// Contained `command/done` error append for a thrown handler or
    /// admission failure.
    fn settle_thrown(
        &self,
        log: &dyn CommandSessionLog,
        command: &str,
        command_id: &CommandId,
        error: &CommandExecuteError,
    ) {
        if let Err(append_error) = log.append_command_done(CommandDoneEvent {
            command_id: command_id.clone(),
            kind: CommandDoneKind::Error,
            text: Some(error.message.clone()),
            source_event_seq: None,
        }) {
            tracing::warn!(
                "command \"{command}\": command/done append failed: {}",
                append_error.0
            );
        }
    }
}

/// Stop awaiting an uncooperative handler once its owning UI request aborts.
/// Returns the handler outcome or the normalized abort message.
async fn with_abort(
    future: impl std::future::Future<
        Output = Result<CommandResult, Box<dyn std::error::Error + Send + Sync>>,
    >,
    signal: &AbortSignal,
) -> Result<CommandResult, String> {
    if let Some(message) = signal.cancellation() {
        return Err(message);
    }
    tokio::select! {
        biased;
        _ = signal.wait() => Err(signal.cancellation().unwrap_or_else(|| "command aborted".to_owned())),
        outcome = future => match outcome {
            Ok(result) => Ok(result),
            Err(error) => Err(error.to_string()),
        },
    }
}

/// Admit a mixed command batch and restore its original image/file order.
/// Mirrors `admitCommandAttachments`.
async fn admit_command_attachments(
    store: &dyn CommandAttachmentStore,
    attachments: &[CommandSubmitAttachment],
    resolve_file_receipt: impl Fn(&str) -> Option<FileAttachmentRef>,
) -> Result<Vec<CommandAttachmentBlock>, AttachmentError> {
    let mut files: HashMap<String, FileAttachmentRef> = HashMap::new();
    for attachment in attachments {
        let CommandSubmitAttachment::File { receipt_id } = attachment else {
            continue;
        };
        if files.contains_key(receipt_id) {
            continue;
        }
        let Some(file) = resolve_file_receipt(receipt_id) else {
            return Err(AttachmentError::new(
                "File upload receipt is unknown for this session.",
                AttachmentErrorCode::AttachmentNotFound,
            ));
        };
        files.insert(receipt_id.clone(), file);
    }
    let images: Vec<EncodedImageAttachment> = attachments
        .iter()
        .filter_map(|attachment| match attachment {
            CommandSubmitAttachment::Image {
                media_type,
                data,
                name,
            } => Some(EncodedImageAttachment {
                media_type: *media_type,
                data: data.clone(),
                name: name.clone(),
            }),
            _ => None,
        })
        .collect();
    let image_refs = if images.is_empty() {
        Vec::new()
    } else {
        admit_encoded_images(store, &images).await?
    };
    let mut image_index = 0;
    let mut blocks = Vec::with_capacity(attachments.len());
    for attachment in attachments {
        match attachment {
            CommandSubmitAttachment::Image { .. } => {
                let reference = image_refs[image_index].clone();
                image_index += 1;
                blocks.push(CommandAttachmentBlock::Image {
                    attachment: reference,
                    offloaded: None,
                });
            }
            CommandSubmitAttachment::File { receipt_id } => {
                blocks.push(CommandAttachmentBlock::File {
                    attachment: files[receipt_id].clone(),
                });
            }
        }
    }
    Ok(blocks)
}

/// Execution failure thrown to the dispatching caller after its `command/done`
/// settlement. `message` is the exact text the lifecycle record carries.
#[derive(Clone, Debug)]
pub struct CommandExecuteError {
    pub message: String,
    kind: CommandExecuteErrorKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CommandExecuteErrorKind {
    Aborted,
    Handler,
    Log,
}

impl CommandExecuteError {
    fn aborted(message: String) -> Self {
        Self {
            message,
            kind: CommandExecuteErrorKind::Aborted,
        }
    }

    fn handler(message: String) -> Self {
        Self {
            message,
            kind: CommandExecuteErrorKind::Handler,
        }
    }

    fn log(error: CommandLogError) -> Self {
        Self {
            message: error.0,
            kind: CommandExecuteErrorKind::Log,
        }
    }

    pub fn is_abort(&self) -> bool {
        self.kind == CommandExecuteErrorKind::Aborted
    }
}

impl std::fmt::Display for CommandExecuteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for CommandExecuteError {}

// ---------------------------------------------------------------------------
// Registration disposers
// ---------------------------------------------------------------------------

/// Exact effect disposer unregistering one command definition on drop.
pub struct CommandRegistration {
    runtime: Weak<CommandRuntime>,
    scope: Option<ScopeKey>,
    name: String,
    registered: Arc<RegisteredCommand>,
    active: bool,
}

impl CommandRegistration {
    /// Unregister exactly this definition. Idempotent.
    pub fn dispose(&mut self) {
        if !self.active {
            return;
        }
        self.active = false;
        let Some(runtime) = self.runtime.upgrade() else {
            return;
        };
        let mut state = runtime.state.write().expect("commands registry poisoned");
        let layer = match &self.scope {
            None => Some(&mut state.global),
            Some(key) => state.scoped.get_mut(key),
        };
        if let Some(layer) = layer {
            // Remove only when the exact registration is still installed: a
            // re-registered same-name successor must survive this disposal.
            let exact = layer
                .commands
                .get(&self.name)
                .is_some_and(|current| Arc::ptr_eq(current, &self.registered));
            if exact {
                layer.commands.remove(&self.name);
            }
            if let Some(key) = &self.scope
                && layer.is_empty()
            {
                state.scoped.remove(key);
            }
        }
        drop(state);
        runtime.notify_change();
    }
}

impl std::fmt::Debug for CommandRegistration {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CommandRegistration")
            .field("name", &self.name)
            .field("scope", &self.scope)
            .field("active", &self.active)
            .finish()
    }
}

impl Drop for CommandRegistration {
    fn drop(&mut self) {
        self.dispose();
    }
}

/// Disposer removing exactly the registered file receipt resolver on drop.
pub struct FileReceiptResolverRegistration {
    runtime: Weak<CommandRuntime>,
    resolver: CommandFileReceiptResolver,
    active: bool,
}

impl FileReceiptResolverRegistration {
    pub fn dispose(&mut self) {
        if !self.active {
            return;
        }
        self.active = false;
        let Some(runtime) = self.runtime.upgrade() else {
            return;
        };
        let mut state = runtime.state.write().expect("commands registry poisoned");
        let exact = state
            .file_receipt_resolver
            .as_ref()
            .is_some_and(|current| Arc::ptr_eq(current, &self.resolver));
        if exact {
            state.file_receipt_resolver = None;
        }
    }
}

impl Drop for FileReceiptResolverRegistration {
    fn drop(&mut self) {
        self.dispose();
    }
}

/// Exact disposer removing one `commands/change` observer on drop.
pub struct ChangeListenerRegistration {
    listeners: Weak<Mutex<Vec<(u64, ChangeCallback)>>>,
    id: u64,
}

impl ChangeListenerRegistration {
    pub fn dispose(self) {}
}

impl Drop for ChangeListenerRegistration {
    fn drop(&mut self) {
        if let Some(listeners) = self.listeners.upgrade()
            && let Ok(mut guard) = listeners.lock()
        {
            guard.retain(|(listener_id, _)| *listener_id != self.id);
        }
    }
}
