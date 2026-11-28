//! Scope-addressed conversation send, cancel, draft attachment, and upload
//! orchestration.
//!
//! The oracle service is browser-bound only at the edges: object URLs,
//! `FileReader`, DOM image probes, and scope lookup through Cordis.  This
//! native implementation keeps those edges explicit.  Attachment bytes and a
//! `blob:`-compatible preview identity remain in the platform-neutral model;
//! session and upload transports are injected traits, so the GPUI application
//! can bind the real host gateway without dragging a browser runtime into the
//! product.

use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering as AtomicOrdering};
use std::sync::{Arc, Mutex, RwLock};

use dsh_prelude::async_trait;
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::tokio;
use dsh_prelude::uuid::Uuid;

use super::slots::{
    ComposerAttachment, ComposerFileAttachment, ComposerImageAttachment, DraftFile,
    DraftFileUpload, DraftFileUploads, FileAttachmentRef, ImageMediaType,
};

/// Outward conversation face (`ctx.conversation` in the oracle): scoped verbs
/// plus access to the input and composer-block registries.  Native scope
/// resolution supplies the session binding to [`ConversationController`]; this
/// trait names the complete public operation set for adapters.
#[async_trait]
pub trait IConversation: Send + Sync {
    async fn send(&self, text: &str) -> Result<(), String>;
    async fn update_queue(&self, item_id: &str, action: QueueAction) -> Result<(), String>;
    async fn cancel(&self) -> Result<(), String>;
    async fn load_older(&self) -> Result<(), String>;
}

/// Create one native image draft descriptor; only its id enters input state.
pub fn browser_draft_attachment(file: DraftFile) -> ComposerImageAttachment {
    ComposerImageAttachment {
        id: Uuid::new_v4().to_string(),
        preview_url: format!("blob:{}", Uuid::new_v4()),
        file,
        width: None,
        height: None,
    }
}

/// Canonical base64 of one image, matching FileReader data-url payload bytes.
pub async fn base64_image_of(file: &DraftFile) -> String {
    base64_encode(&file.bytes)
}

/// Upload concurrency while the Host sends no limit.
pub const ABSENT_UPLOAD_LIMIT: usize = 2;

/// Unsupported browser-declared image type, localized by the UI boundary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnsupportedImageMediaTypeError {
    pub media_type: String,
}

impl fmt::Display for UnsupportedImageMediaTypeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "unsupported image media type: {}",
            if self.media_type.is_empty() {
                "(empty)"
            } else {
                &self.media_type
            }
        )
    }
}

impl std::error::Error for UnsupportedImageMediaTypeError {}

/// Validate an accepted raster image MIME value.
pub fn image_media_type(value: &str) -> Result<ImageMediaType, UnsupportedImageMediaTypeError> {
    match value {
        "image/png" => Ok(ImageMediaType::Png),
        "image/jpeg" => Ok(ImageMediaType::Jpeg),
        "image/webp" => Ok(ImageMediaType::Webp),
        "image/gif" => Ok(ImageMediaType::Gif),
        _ => Err(UnsupportedImageMediaTypeError {
            media_type: value.to_owned(),
        }),
    }
}

/// Whether a declared MIME selects the image draft path.
pub fn is_image_media_type(value: &str) -> bool {
    image_media_type(value).is_ok()
}

/// Snapshot store with the same publication shape as `client/store`: reads are
/// synchronous, subscriptions are identity-stable, and mutation methods publish
/// only after the new value is installed.
pub struct SnapshotStore<T> {
    value: Arc<RwLock<T>>,
    listeners: Arc<Mutex<HashMap<u64, Box<dyn FnMut() + Send>>>>,
    next_listener: Arc<AtomicU64>,
}

impl<T> Clone for SnapshotStore<T> {
    fn clone(&self) -> Self {
        Self {
            value: Arc::clone(&self.value),
            listeners: Arc::clone(&self.listeners),
            next_listener: Arc::clone(&self.next_listener),
        }
    }
}

impl<T> SnapshotStore<T> {
    pub fn new(value: T) -> Self {
        Self {
            value: Arc::new(RwLock::new(value)),
            listeners: Arc::new(Mutex::new(HashMap::new())),
            next_listener: Arc::new(AtomicU64::new(0)),
        }
    }

    pub fn snapshot(&self) -> T
    where
        T: Clone,
    {
        self.value.read().expect("snapshot store lock").clone()
    }

    pub fn set(&self, value: T) {
        *self.value.write().expect("snapshot store lock") = value;
        self.notify();
    }

    pub fn update(&self, mutate: impl FnOnce(&mut T)) {
        mutate(&mut self.value.write().expect("snapshot store lock"));
        self.notify();
    }

    pub fn subscribe(&self, listener: impl FnMut() + Send + 'static) -> SnapshotSubscription {
        let id = self.next_listener.fetch_add(1, AtomicOrdering::Relaxed) + 1;
        self.listeners
            .lock()
            .expect("snapshot listeners lock")
            .insert(id, Box::new(listener));
        SnapshotSubscription {
            id,
            listeners: Arc::clone(&self.listeners),
        }
    }

    fn notify(&self) {
        let mut listeners = self.listeners.lock().expect("snapshot listeners lock");
        for listener in listeners.values_mut() {
            listener();
        }
    }
}

/// RAII unsubscribe handle.
pub struct SnapshotSubscription {
    id: u64,
    listeners: Arc<Mutex<HashMap<u64, Box<dyn FnMut() + Send>>>>,
}

impl Drop for SnapshotSubscription {
    fn drop(&mut self) {
        if let Ok(mut listeners) = self.listeners.lock() {
            listeners.remove(&self.id);
        }
    }
}

/// Cooperative cancellation token passed to upload transports.
#[derive(Clone, Debug, Default)]
pub struct UploadCancellation {
    aborted: Arc<AtomicBool>,
}

impl UploadCancellation {
    pub fn abort(&self) {
        self.aborted.store(true, AtomicOrdering::Relaxed);
    }

    pub fn aborted(&self) -> bool {
        self.aborted.load(AtomicOrdering::Relaxed)
    }

    fn same_token(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.aborted, &other.aborted)
    }
}

/// Successful upload admission.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UploadReceipt {
    #[serde(rename = "receiptId")]
    pub receipt_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<FileAttachmentRef>,
}

/// Structured transport failure returned by the host file-upload service.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UploadFailure {
    pub code: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

pub type UploadOutcome = Result<UploadReceipt, UploadFailure>;
pub type UploadProgress = Arc<dyn Fn(u64, Option<u64>) + Send + Sync>;

/// Host upload transport consumed by the controller.
#[async_trait]
pub trait FileUploadProvider: Send + Sync {
    async fn upload(
        &self,
        session_id: &str,
        file: DraftFile,
        name: Option<String>,
        cancellation: UploadCancellation,
        progress: UploadProgress,
    ) -> UploadOutcome;

    async fn upload_image(
        &self,
        session_id: &str,
        file: DraftFile,
        media_type: ImageMediaType,
        name: Option<String>,
        cancellation: UploadCancellation,
        progress: UploadProgress,
    ) -> UploadOutcome;
}

/// Prompt wire content admitted by a Session.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum PromptContent {
    Text {
        text: String,
    },
    File {
        #[serde(rename = "receiptId")]
        receipt_id: String,
    },
    Image {
        #[serde(rename = "mediaType")]
        media_type: ImageMediaType,
        data: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
}

/// Queue or steer delivery selected by composer policy.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum InputSubmitMode {
    Queue,
    Steer,
}

/// Host admission outcome exposed to composer choreography.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum SubmitOutcome {
    Success,
    Error,
}

/// Structured remote operation failure.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteFailure {
    pub code: String,
    pub message: String,
}

impl fmt::Display for RemoteFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for RemoteFailure {}

/// Session operations consumed by the conversation service.
#[async_trait]
pub trait ConversationSessionFace: Send + Sync {
    async fn prompt(
        &self,
        content: Vec<PromptContent>,
        mode: InputSubmitMode,
        request_id: Option<String>,
    ) -> Result<(), RemoteFailure>;
    async fn update_queue(&self, item_id: &str, action: &QueueAction) -> Result<(), RemoteFailure>;
    async fn cancel(&self) -> Result<(), RemoteFailure>;
    async fn load_older(&self) -> Result<(), RemoteFailure>;
}

/// Queue operation applied to one pending inbox occurrence.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum QueueAction {
    Remove,
    Edit { text: String },
    Steer,
}

/// Serialized ordered draft attachments without sending or releasing them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DraftAttachmentSerializationResult {
    pub attachments: Vec<PromptContent>,
}

struct UploadTask {
    session_id: String,
    attachment: ComposerAttachment,
    cancellation: UploadCancellation,
}

struct ControllerInner {
    draft_attachments: Mutex<HashMap<String, ComposerAttachment>>,
    file_uploads: SnapshotStore<DraftFileUploads>,
    operations: Mutex<HashMap<String, UploadCancellation>>,
    queue: Mutex<VecDeque<UploadTask>>,
    active_file_uploads: AtomicUsize,
    max_concurrent_file_uploads: SnapshotStore<Option<usize>>,
    provider: Option<Arc<dyn FileUploadProvider>>,
    subscriptions: Mutex<Vec<SnapshotSubscription>>,
}

impl ControllerInner {
    fn finish_upload(self: &Arc<Self>, id: &str, cancellation: &UploadCancellation) {
        if let Ok(mut operations) = self.operations.lock() {
            if operations
                .get(id)
                .is_some_and(|current| current.same_token(cancellation))
            {
                operations.remove(id);
            }
        }
        self.active_file_uploads
            .fetch_sub(1, AtomicOrdering::Relaxed);
        pump_file_uploads(self);
    }
}

/// Session-bound adapter produced by the application scope resolver.  It
/// preserves the oracle's scoped public face while keeping service construction
/// independent of any dependency-injection runtime.
pub struct ScopedConversation {
    pub controller: ConversationController,
    pub session: Arc<dyn ConversationSessionFace>,
}

#[async_trait]
impl IConversation for ScopedConversation {
    async fn send(&self, text: &str) -> Result<(), String> {
        self.controller.send(self.session.as_ref(), text).await
    }

    async fn update_queue(&self, item_id: &str, action: QueueAction) -> Result<(), String> {
        self.controller
            .update_queue(self.session.as_ref(), item_id, action)
            .await
    }

    async fn cancel(&self) -> Result<(), String> {
        self.controller.cancel(self.session.as_ref()).await
    }

    async fn load_older(&self) -> Result<(), String> {
        self.controller.load_older(self.session.as_ref()).await
    }
}

/// Scope-addressed conversation controller.  Scope resolution itself belongs
/// to the embedding application; methods that operate on a Session accept the
/// resolved native session face explicitly rather than hiding that boundary.
#[derive(Clone)]
pub struct ConversationController {
    inner: Arc<ControllerInner>,
}

impl ConversationController {
    pub fn new(
        max_concurrent_file_uploads: SnapshotStore<Option<usize>>,
        provider: Option<Arc<dyn FileUploadProvider>>,
    ) -> Self {
        let inner = Arc::new(ControllerInner {
            draft_attachments: Mutex::new(HashMap::new()),
            file_uploads: SnapshotStore::new(DraftFileUploads::new()),
            operations: Mutex::new(HashMap::new()),
            queue: Mutex::new(VecDeque::new()),
            active_file_uploads: AtomicUsize::new(0),
            max_concurrent_file_uploads,
            provider,
            subscriptions: Mutex::new(Vec::new()),
        });
        let controller = Self { inner };
        let weak = Arc::downgrade(&controller.inner);
        let subscription = controller
            .inner
            .max_concurrent_file_uploads
            .subscribe(move || {
                if let Some(inner) = weak.upgrade() {
                    pump_file_uploads(&inner);
                }
            });
        controller
            .inner
            .subscriptions
            .lock()
            .expect("upload subscriptions lock")
            .push(subscription);
        controller
    }

    /// Live upload state per draft that uploads when added.
    pub fn file_uploads(&self) -> SnapshotStore<DraftFileUploads> {
        self.inner.file_uploads.clone()
    }

    /// Send prompt text verbatim as one text block.
    pub async fn send(
        &self,
        session: &dyn ConversationSessionFace,
        text: &str,
    ) -> Result<(), String> {
        session
            .prompt(
                vec![PromptContent::Text {
                    text: text.to_owned(),
                }],
                InputSubmitMode::Queue,
                None,
            )
            .await
            .map_err(|error| format!("conversation.send failed: {error}"))
    }

    /// Submit ordered draft attachments with text through one host admission.
    ///
    /// The native port preserves the externally important ordering and failure
    /// semantics: all attachments must still exist, generic files must already
    /// have ready receipts, images without receipts are base64 encoded inline,
    /// and nonempty text follows attachment blocks.  Submission-echo placement
    /// is supplied by the Session implementation at the integration boundary.
    pub async fn send_session(
        &self,
        session: &dyn ConversationSessionFace,
        text: &str,
        attachment_ids: &[String],
        mode: InputSubmitMode,
        request_id: Option<String>,
    ) -> Result<SubmitOutcome, String> {
        let attachments = self.resolve_draft_attachments(attachment_ids);
        if attachments.len() != attachment_ids.len() {
            return Err(
                "conversation.sendSession: one or more draft attachments are no longer available"
                    .into(),
            );
        }
        let uploads = self.inner.file_uploads.snapshot();
        let mut content = Vec::new();
        for attachment in &attachments {
            match attachment {
                ComposerAttachment::File(file) => {
                    let Some(DraftFileUpload::Ready { receipt_id, .. }) = uploads.get(&file.id)
                    else {
                        return Err("conversation.sendSession: one or more files have not finished uploading".into());
                    };
                    content.push(PromptContent::File {
                        receipt_id: receipt_id.clone(),
                    });
                }
                ComposerAttachment::Image(image) => {
                    if let Some(receipt_id) = uploads
                        .get(&image.id)
                        .and_then(DraftFileUpload::ready_receipt)
                    {
                        content.push(PromptContent::File {
                            receipt_id: receipt_id.to_owned(),
                        });
                    } else {
                        let encoded = encode_image(&image.file)?;
                        content.push(encoded);
                    }
                }
            }
        }
        if !text.is_empty() {
            content.push(PromptContent::Text {
                text: text.to_owned(),
            });
        }
        match session.prompt(content, mode, request_id).await {
            Ok(()) => Ok(SubmitOutcome::Success),
            Err(_) => Ok(SubmitOutcome::Error),
        }
    }

    /// Create runtime-only draft attachments. Images use an internal preview
    /// identity; generic files and accepted images start background upload.
    pub fn create_drafts(
        &self,
        session_id: &str,
        files: &[DraftFile],
        upload_images: bool,
    ) -> Vec<ComposerAttachment> {
        let mut created = Vec::with_capacity(files.len());
        for file in files {
            let attachment = if is_image_media_type(&file.media_type) {
                let mut image = browser_draft_attachment(file.clone());
                probe_dimensions(&mut image);
                ComposerAttachment::Image(image)
            } else {
                ComposerAttachment::File(ComposerFileAttachment {
                    id: Uuid::new_v4().to_string(),
                    file: file.clone(),
                })
            };
            self.inner
                .draft_attachments
                .lock()
                .expect("draft attachments lock")
                .insert(attachment.id().to_owned(), attachment.clone());
            let should_upload = match &attachment {
                ComposerAttachment::Image(_) => upload_images,
                ComposerAttachment::File(_) => true,
            };
            if should_upload {
                self.begin_file_upload(session_id, &attachment);
            }
            created.push(attachment);
        }
        created
    }

    /// Restart one failed file or image upload.
    pub fn retry_file_upload(&self, session_id: &str, id: &str) {
        let attachment = self
            .inner
            .draft_attachments
            .lock()
            .expect("draft attachments lock")
            .get(id)
            .cloned();
        let Some(attachment) = attachment else { return };
        if !matches!(
            self.inner.file_uploads.snapshot().get(id),
            Some(DraftFileUpload::Error { .. })
        ) {
            return;
        }
        self.begin_file_upload(session_id, &attachment);
    }

    /// Stage carried drafts again for a new Session.
    pub fn rebind_draft_files(&self, session_id: &str, ids: &[String], upload_images: bool) {
        for id in ids {
            let attachment = self
                .inner
                .draft_attachments
                .lock()
                .expect("draft attachments lock")
                .get(id)
                .cloned();
            let Some(attachment) = attachment else {
                continue;
            };
            if attachment.is_image() && !upload_images {
                self.drop_upload(id);
            } else {
                self.begin_file_upload(session_id, &attachment);
            }
        }
    }

    /// Resolve ordered input-state ids to runtime-owned draft attachments.
    pub fn resolve_draft_attachments(&self, ids: &[String]) -> Vec<ComposerAttachment> {
        let attachments = self
            .inner
            .draft_attachments
            .lock()
            .expect("draft attachments lock");
        ids.iter()
            .filter_map(|id| attachments.get(id).cloned())
            .collect()
    }

    /// Serialize ordered draft attachments to command-submit wire payloads.
    pub async fn serialize_draft_attachments(
        &self,
        attachment_ids: &[String],
    ) -> Result<DraftAttachmentSerializationResult, String> {
        let attachments = self.resolve_draft_attachments(attachment_ids);
        if attachments.len() != attachment_ids.len() {
            return Err("conversation.serializeDraftAttachments: one or more draft attachments are no longer available".into());
        }
        let uploads = self.inner.file_uploads.snapshot();
        let mut serialized = Vec::with_capacity(attachments.len());
        for attachment in attachments {
            match attachment {
                ComposerAttachment::Image(image) => serialized.push(encode_image(&image.file)?),
                ComposerAttachment::File(file) => {
                    let Some(DraftFileUpload::Ready { receipt_id, .. }) = uploads.get(&file.id)
                    else {
                        return Err("conversation.serializeDraftAttachments: one or more files have not finished uploading".into());
                    };
                    serialized.push(PromptContent::File {
                        receipt_id: receipt_id.clone(),
                    });
                }
            }
        }
        Ok(DraftAttachmentSerializationResult {
            attachments: serialized,
        })
    }

    /// Release one browser-owned draft attachment, aborting its active upload.
    pub fn release_draft_attachment(&self, id: &str) {
        let attachment = self
            .inner
            .draft_attachments
            .lock()
            .expect("draft attachments lock")
            .remove(id);
        if attachment.is_none() {
            return;
        }
        self.drop_upload(id);
    }

    /// Release a set of browser-owned draft attachments.
    pub fn release_draft_attachments(&self, attachments: &[ComposerAttachment]) {
        for attachment in attachments {
            self.release_draft_attachment(attachment.id());
        }
    }

    /// Apply one operation to a pending queue occurrence.  Steer pre-admission
    /// races are converged queue delivery and resolve successfully.
    pub async fn update_queue(
        &self,
        session: &dyn ConversationSessionFace,
        item_id: &str,
        action: QueueAction,
    ) -> Result<(), String> {
        match session.update_queue(item_id, &action).await {
            Ok(()) => Ok(()),
            Err(error)
                if action == QueueAction::Steer
                    && (error.code == "session/steer-unavailable"
                        || error.code == "session/queue-item-not-found") =>
            {
                Ok(())
            }
            Err(error) => Err(format!("conversation.updateQueue failed: {error}")),
        }
    }

    /// Cancel the session's in-flight turn while preserving its pending queue.
    pub async fn cancel(&self, session: &dyn ConversationSessionFace) -> Result<(), String> {
        session
            .cancel()
            .await
            .map_err(|error| format!("conversation.cancel failed: {error}"))
    }

    /// Pull one older history page.
    pub async fn load_older(&self, session: &dyn ConversationSessionFace) -> Result<(), String> {
        session
            .load_older()
            .await
            .map_err(|error| error.to_string())
    }

    /// Abort all active uploads and release every runtime attachment.
    pub fn dispose(&self) {
        if let Ok(mut operations) = self.inner.operations.lock() {
            for (_, cancellation) in operations.drain() {
                cancellation.abort();
            }
        }
        if let Ok(mut queue) = self.inner.queue.lock() {
            queue.clear();
        }
        self.inner
            .draft_attachments
            .lock()
            .expect("draft attachments lock")
            .clear();
        self.inner.file_uploads.set(DraftFileUploads::new());
    }

    /// Begin or replace one attachment upload and enqueue it behind the
    /// configured concurrency limit.
    pub fn begin_file_upload(&self, session_id: &str, attachment: &ComposerAttachment) {
        if let Some(old) = self
            .inner
            .operations
            .lock()
            .expect("upload operations lock")
            .get(attachment.id())
            .cloned()
        {
            old.abort();
        }
        let cancellation = UploadCancellation::default();
        self.inner
            .operations
            .lock()
            .expect("upload operations lock")
            .insert(attachment.id().to_owned(), cancellation.clone());
        self.inner.file_uploads.update(|uploads| {
            uploads.insert(
                attachment.id().to_owned(),
                DraftFileUpload::Uploading {
                    loaded: 0,
                    total: None,
                },
            );
        });
        let task = UploadTask {
            session_id: session_id.to_owned(),
            attachment: attachment.clone(),
            cancellation,
        };
        self.inner
            .queue
            .lock()
            .expect("upload queue lock")
            .push_back(task);
        pump_file_uploads(&self.inner);
    }

    /// Public pump used when construction happened outside a Tokio runtime.
    pub fn pump_file_uploads(&self) {
        pump_file_uploads(&self.inner);
    }

    fn drop_upload(&self, id: &str) {
        let operation = self
            .inner
            .operations
            .lock()
            .expect("upload operations lock")
            .remove(id);
        if let Some(operation) = operation {
            operation.abort();
        }
        self.forget_upload(id);
    }

    fn forget_upload(&self, id: &str) {
        let mut uploads = self.inner.file_uploads.snapshot();
        if uploads.remove(id).is_some() {
            self.inner.file_uploads.set(uploads);
        }
    }
}

fn pump_file_uploads(inner: &Arc<ControllerInner>) {
    loop {
        let limit = inner
            .max_concurrent_file_uploads
            .snapshot()
            .unwrap_or(ABSENT_UPLOAD_LIMIT);
        if inner.active_file_uploads.load(AtomicOrdering::Relaxed) >= limit {
            return;
        }
        let task = inner.queue.lock().expect("upload queue lock").pop_front();
        let Some(task) = task else { return };
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            inner
                .queue
                .lock()
                .expect("upload queue lock")
                .push_front(task);
            return;
        };
        inner
            .active_file_uploads
            .fetch_add(1, AtomicOrdering::Relaxed);
        let inner_clone = Arc::clone(inner);
        handle.spawn(async move {
            perform_upload(inner_clone.clone(), task).await;
        });
    }
}

async fn perform_upload(inner: Arc<ControllerInner>, task: UploadTask) {
    let attachment = task.attachment;
    let id = attachment.id().to_owned();
    let current = inner
        .operations
        .lock()
        .expect("upload operations lock")
        .get(&id)
        .is_some_and(|current| current.same_token(&task.cancellation));
    if !current || task.cancellation.aborted() {
        inner.finish_upload(&id, &task.cancellation);
        return;
    }
    let Some(provider) = inner.provider.clone() else {
        inner.file_uploads.update(|uploads| {
            uploads.insert(
                id.clone(),
                DraftFileUpload::Error {
                    message: "conversation file upload provider unavailable".into(),
                    reason: None,
                },
            );
        });
        inner.finish_upload(&id, &task.cancellation);
        return;
    };
    let session_id = task.session_id.clone();
    let progress_id = id.clone();
    let progress_uploads = inner.file_uploads.clone();
    let progress: UploadProgress = Arc::new(move |loaded, total| {
        let progress_id = progress_id.clone();
        progress_uploads.update(|uploads| {
            if uploads.contains_key(&progress_id) {
                uploads.insert(
                    progress_id.clone(),
                    DraftFileUpload::Uploading { loaded, total },
                );
            }
        });
    });
    let file = attachment.file().clone();
    let name = (!file.name.is_empty()).then(|| file.name.clone());
    let outcome = match &attachment {
        ComposerAttachment::Image(_) => {
            let media_type = match image_media_type(&file.media_type) {
                Ok(media_type) => media_type,
                Err(error) => {
                    inner.file_uploads.update(|uploads| {
                        uploads.insert(
                            id.clone(),
                            DraftFileUpload::Error {
                                message: error.to_string(),
                                reason: None,
                            },
                        );
                    });
                    inner.finish_upload(&id, &task.cancellation);
                    return;
                }
            };
            provider
                .upload_image(
                    &session_id,
                    file,
                    media_type,
                    name,
                    task.cancellation.clone(),
                    progress,
                )
                .await
        }
        ComposerAttachment::File(_) => {
            provider
                .upload(&session_id, file, name, task.cancellation.clone(), progress)
                .await
        }
    };
    let still_current = inner
        .operations
        .lock()
        .expect("upload operations lock")
        .get(&id)
        .is_some_and(|current| current.same_token(&task.cancellation));
    if still_current && !task.cancellation.aborted() {
        inner.file_uploads.update(|uploads| {
            if !uploads.contains_key(&id) {
                return;
            }
            match outcome {
                Ok(receipt) => {
                    uploads.insert(
                        id.clone(),
                        DraftFileUpload::Ready {
                            receipt_id: receipt.receipt_id,
                            file: receipt.file,
                        },
                    );
                }
                Err(error) => {
                    let refusal = error.code == "session/attachment-invalid"
                        || error.code == "subagent/attachment-invalid";
                    uploads.insert(
                        id.clone(),
                        DraftFileUpload::Error {
                            message: error.message,
                            reason: refusal.then_some(error.reason).flatten(),
                        },
                    );
                }
            }
        });
    }
    inner.finish_upload(&id, &task.cancellation);
}

/// Encode one image in canonical base64 wire form.
pub fn encode_image(file: &DraftFile) -> Result<PromptContent, String> {
    Ok(PromptContent::Image {
        media_type: image_media_type(&file.media_type).map_err(|error| error.to_string())?,
        data: base64_encode(&file.bytes),
        name: (!file.name.is_empty()).then(|| file.name.clone()),
    })
}

/// Standard RFC 4648 base64 with padding, matching FileReader data-url output.
pub fn base64_encode(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut output = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let first = chunk[0];
        let second = chunk.get(1).copied().unwrap_or(0);
        let third = chunk.get(2).copied().unwrap_or(0);
        output.push(ALPHABET[(first >> 2) as usize] as char);
        output.push(ALPHABET[(((first & 0b0000_0011) << 4) | (second >> 4)) as usize] as char);
        if chunk.len() > 1 {
            output.push(ALPHABET[(((second & 0b0000_1111) << 2) | (third >> 6)) as usize] as char);
        } else {
            output.push('=');
        }
        if chunk.len() > 2 {
            output.push(ALPHABET[(third & 0b0011_1111) as usize] as char);
        } else {
            output.push('=');
        }
    }
    output
}

/// Give the echo one paint opportunity.  In a native async runtime this is a
/// zero-duration yield rather than a DOM animation frame.
pub async fn next_paint() {
    tokio::task::yield_now().await;
}

/// Decode intrinsic dimensions for the raster formats accepted by the Host.
/// This is a header probe, not a full decode, matching the browser behavior.
pub fn probe_dimensions(attachment: &mut ComposerImageAttachment) {
    let bytes = &attachment.file.bytes;
    let dimensions = png_dimensions(bytes)
        .or_else(|| gif_dimensions(bytes))
        .or_else(|| jpeg_dimensions(bytes))
        .or_else(|| webp_dimensions(bytes));
    if let Some((width, height)) = dimensions {
        attachment.width = Some(width);
        attachment.height = Some(height);
    }
}

fn png_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 24 || bytes.get(..8)? != b"\x89PNG\r\n\x1a\n" {
        return None;
    }
    Some((
        u32::from_be_bytes(bytes[16..20].try_into().ok()?),
        u32::from_be_bytes(bytes[20..24].try_into().ok()?),
    ))
}

fn gif_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 10 || !(bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a")) {
        return None;
    }
    Some((
        u16::from_le_bytes(bytes[6..8].try_into().ok()?) as u32,
        u16::from_le_bytes(bytes[8..10].try_into().ok()?) as u32,
    ))
}

fn jpeg_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 4 || bytes[0] != 0xff || bytes[1] != 0xd8 {
        return None;
    }
    let mut index = 2usize;
    while index + 9 < bytes.len() {
        if bytes[index] != 0xff {
            index += 1;
            continue;
        }
        let marker = bytes[index + 1];
        let length = u16::from_be_bytes(bytes[index + 2..index + 4].try_into().ok()?) as usize;
        if matches!(marker, 0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf) {
            return Some((
                u16::from_be_bytes(bytes[index + 7..index + 9].try_into().ok()?) as u32,
                u16::from_be_bytes(bytes[index + 5..index + 7].try_into().ok()?) as u32,
            ));
        }
        index += 2 + length.max(2);
    }
    None
}

fn webp_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 30 || bytes.get(..4)? != b"RIFF" || bytes.get(8..12)? != b"WEBP" {
        return None;
    }
    match bytes.get(12..16)? {
        b"VP8X" if bytes.len() >= 30 => Some((
            (u32::from(bytes[24]) | (u32::from(bytes[25]) << 8) | (u32::from(bytes[26]) << 16)) + 1,
            (u32::from(bytes[27]) | (u32::from(bytes[28]) << 8) | (u32::from(bytes[29]) << 16)) + 1,
        )),
        b"VP8 " if bytes.len() >= 30 => Some((
            u16::from_le_bytes(bytes[26..28].try_into().ok()?) as u32 & 0x3fff,
            u16::from_le_bytes(bytes[28..30].try_into().ok()?) as u32 & 0x3fff,
        )),
        b"VP8L" if bytes.len() >= 25 => {
            let b0 = u32::from(bytes[21]);
            let b1 = u32::from(bytes[22]);
            let b2 = u32::from(bytes[23]);
            let b3 = u32::from(bytes[24]);
            Some((
                (b0 | (b1 & 0x3f) << 8) + 1,
                (((b1 & 0xc0) >> 6) | (b2 << 2) | ((b3 & 0x0f) << 10)) + 1,
            ))
        }
        _ => None,
    }
}

/// Object-url revocation is a browser resource operation.  Native preview
/// identities are owned by this registry and need no process-global cleanup;
/// the function remains as an explicit adapter seam for embedders.
pub fn revoke_preview(_url: &str) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mime_classification_matches_host_contract() {
        assert!(is_image_media_type("image/png"));
        assert!(is_image_media_type("image/jpeg"));
        assert!(is_image_media_type("image/webp"));
        assert!(is_image_media_type("image/gif"));
        assert!(!is_image_media_type("application/pdf"));
        assert_eq!(
            image_media_type("").unwrap_err().to_string(),
            "unsupported image media type: (empty)"
        );
    }

    #[test]
    fn base64_is_rfc4648() {
        assert_eq!(base64_encode(b""), "");
        assert_eq!(base64_encode(b"f"), "Zg==");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert_eq!(base64_encode(b"foo"), "Zm9v");
        assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn probes_png_dimensions() {
        let mut file = DraftFile::new("a.png", "image/png", vec![0; 24]);
        file.bytes[..8].copy_from_slice(b"\x89PNG\r\n\x1a\n");
        file.bytes[16..20].copy_from_slice(&7u32.to_be_bytes());
        file.bytes[20..24].copy_from_slice(&9u32.to_be_bytes());
        let mut attachment = ComposerImageAttachment {
            id: "i".into(),
            file,
            preview_url: "blob:x".into(),
            width: None,
            height: None,
        };
        probe_dimensions(&mut attachment);
        assert_eq!((attachment.width, attachment.height), (Some(7), Some(9)));
    }
}
