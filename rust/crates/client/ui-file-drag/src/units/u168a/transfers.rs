use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::sync::Arc;

use dsh_prelude::{anyhow, futures, tokio, uuid::Uuid};
use dsh_ui_prelude::gpui::{
    App, AppContext, ParentElement, Render, StatefulInteractiveElement, Window,
};
use futures::future::{Either, LocalBoxFuture, select};
use sha2::{Digest, Sha256};
use tokio::sync::watch;

/// One-way cancellation shared by a caller and its preparation.
#[derive(Clone)]
pub struct Cancellation(watch::Sender<bool>);

impl Default for Cancellation {
    fn default() -> Self {
        Self(watch::channel(false).0)
    }
}

impl Cancellation {
    /// Cancel pending work; cancellation is not reversible.
    pub fn cancel(&self) {
        self.0.send_replace(true);
    }

    /// Resolve on cancellation even if cancellation preceded the subscription.
    pub async fn cancelled(&self) {
        let mut receiver = self.0.subscribe();
        let _ = receiver.wait_for(|cancelled| *cancelled).await;
    }

    fn is_cancelled(&self) -> bool {
        *self.0.borrow()
    }
}

/// Caller export naming. Empty MIME defers to the loaded content type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DragFileName {
    pub name: Option<String>,
    pub media_type: String,
    pub output_extension: Option<String>,
}

/// Original bytes, either already loaded or fetched through the client resource transport.
pub enum SourceContent {
    Bytes {
        bytes: Arc<[u8]>,
        media_type: String,
    },
    Url(String),
}

/// Content and optional Host resource address eligible for a native borrow.
pub struct FileDragSource {
    pub content: SourceContent,
    pub naming: DragFileName,
    pub resource_address: Option<String>,
}

/// Retained copy consumed by application-local drop targets and native staging.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ByteFile {
    pub bytes: Arc<[u8]>,
    pub name: String,
    pub media_type: String,
}

/// Shared client source transport and canonical util-file-drag export naming.
pub trait SourceFiles {
    /// Read a successful response with no HTTP referrer; return bytes and response MIME.
    fn fetch<'a>(&'a self, url: &'a str)
    -> LocalBoxFuture<'a, anyhow::Result<(Arc<[u8]>, String)>>;

    /// Resolve sanitized filename and MIME extensions exactly as util-file-drag does.
    fn resolve_drag_file_name(&self, naming: &DragFileName) -> String;
}

/// A caller-minted cancellation identity, unique to a native prepare invocation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DragRequestId(pub Uuid);

/// Opaque handle issued and validated by the desktop file-drag owner.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct DragHandle(pub String);

/// Native preparation attempts Host-authorized borrowing before staging a byte copy.
#[derive(Debug)]
pub enum NativeSource {
    Resource {
        address: String,
        naming: DragFileName,
        sha256: Option<String>,
        size: Option<usize>,
    },
    Bytes {
        file: ByteFile,
        output_extension: Option<String>,
    },
}

/// Desktop shell capability. It never accepts a raw caller-controlled filesystem path.
pub trait NativeFileDrag {
    /// Prepare asynchronously. A refused resource returns None to trigger the byte fallback.
    fn prepare(
        &self,
        source: NativeSource,
        id: DragRequestId,
    ) -> LocalBoxFuture<'_, anyhow::Result<Option<DragHandle>>>;

    /// Cancel pending preparation by request ID, not by handle.
    fn cancel(&self, id: DragRequestId);

    /// Begin OS file dragging from the gesture; the returned future settles acceptance.
    fn start(
        &self,
        handle: &DragHandle,
        window: &mut Window,
    ) -> LocalBoxFuture<'static, anyhow::Result<bool>>;

    /// Release the lease; the shell retains OS-delivered copies for its read grace period.
    fn release(&self, handle: &DragHandle);
}

/// Preparation errors. Source gesture adapters decide when to report them.
#[derive(Debug, thiserror::Error)]
pub enum DragError {
    #[error("File transfers disposed")]
    Disposed,
    #[error("File preparation cancelled")]
    Cancelled,
    #[error("File read failed")]
    ReadFailed(#[source] anyhow::Error),
    #[error("File preparation unavailable")]
    Unavailable,
    #[error(transparent)]
    Native(#[from] anyhow::Error),
}

struct NativeLease {
    desktop: Rc<dyn NativeFileDrag>,
    handle: DragHandle,
}

impl Drop for NativeLease {
    fn drop(&mut self) {
        self.desktop.release(&self.handle);
    }
}

enum Preparation {
    Local(Rc<ByteFile>),
    Native(Rc<NativeLease>),
}

/// A copy-only payload for GPUI drop listeners. Bytes stay in the activation that minted it.
pub struct LocalFileDrag(Uuid);

struct Active {
    token: Uuid,
    file: Rc<ByteFile>,
}

#[derive(Default)]
struct State {
    prepared: HashMap<Uuid, Preparation>,
    active: Option<Active>,
}

type FailureReporter = Rc<dyn Fn(&mut App)>;

/// Owns asynchronous preparation and application-local drop resolution.
pub struct FileTransfers {
    sources: Rc<dyn SourceFiles>,
    desktop: Option<Rc<dyn NativeFileDrag>>,
    lifetime: Cancellation,
    state: Rc<RefCell<State>>,
    report_failure: FailureReporter,
}

impl FileTransfers {
    /// Select the transport once for this activation. Only pass a verified desktop capability.
    pub fn new(
        sources: Rc<dyn SourceFiles>,
        desktop: Option<Rc<dyn NativeFileDrag>>,
        report_failure: impl Fn(&mut App) + 'static,
    ) -> Self {
        Self {
            sources,
            desktop,
            lifetime: Cancellation::default(),
            state: Rc::default(),
            report_failure: Rc::new(report_failure),
        }
    }

    /// Resolve only the current token minted by this activation.
    pub fn read(&self, payload: &LocalFileDrag) -> Option<Rc<ByteFile>> {
        let state = self.state.borrow();
        let active = state.active.as_ref()?;
        (active.token == payload.0).then(|| active.file.clone())
    }

    /// End the current drag, cancel pending work, and release all preparations.
    pub fn dispose(&self) {
        self.lifetime.cancel();
        let state = self.state.take();
        drop(state);
    }

    fn assert_open(&self, signal: &Cancellation) -> Result<(), DragError> {
        if self.lifetime.is_cancelled() {
            Err(DragError::Disposed)
        } else if signal.is_cancelled() {
            Err(DragError::Cancelled)
        } else {
            Ok(())
        }
    }

    async fn cancelled(&self, signal: &Cancellation) {
        let _ = select(
            Box::pin(self.lifetime.cancelled()),
            Box::pin(signal.cancelled()),
        )
        .await;
    }

    async fn read_source(
        &self,
        source: &FileDragSource,
        signal: &Cancellation,
    ) -> Result<ByteFile, DragError> {
        self.assert_open(signal)?;
        let (bytes, source_media_type) = match &source.content {
            SourceContent::Bytes { bytes, media_type } => (bytes.clone(), media_type.clone()),
            SourceContent::Url(url) => {
                match select(self.sources.fetch(url), Box::pin(self.cancelled(signal))).await {
                    Either::Left((result, _)) => {
                        self.assert_open(signal)?;
                        result.map_err(DragError::ReadFailed)?
                    }
                    Either::Right(_) => {
                        self.assert_open(signal)?;
                        unreachable!("cancellation signals are one-way")
                    }
                }
            }
        };
        let mut naming = source.naming.clone();
        if naming.media_type.is_empty() {
            naming.media_type = source_media_type;
        }
        let name = self.sources.resolve_drag_file_name(&naming);
        let media_type = if naming
            .media_type
            .bytes()
            .all(|b| (0x20..=0x7e).contains(&b))
        {
            naming.media_type.to_ascii_lowercase()
        } else {
            String::new()
        };
        Ok(ByteFile {
            bytes,
            name,
            media_type,
        })
    }

    async fn prepare_native(
        &self,
        desktop: &Rc<dyn NativeFileDrag>,
        source: NativeSource,
        signal: &Cancellation,
    ) -> Result<Option<Rc<NativeLease>>, DragError> {
        struct Pending<'a>(&'a dyn NativeFileDrag, Option<DragRequestId>);
        impl Drop for Pending<'_> {
            fn drop(&mut self) {
                if let Some(id) = self.1 {
                    self.0.cancel(id);
                }
            }
        }

        self.assert_open(signal)?;
        let id = DragRequestId(Uuid::new_v4());
        let mut pending = Pending(desktop.as_ref(), Some(id));
        let result = match select(
            desktop.prepare(source, id),
            Box::pin(self.cancelled(signal)),
        )
        .await
        {
            Either::Left((result, _)) => result,
            Either::Right((_, preparation)) => {
                desktop.cancel(id);
                pending.1 = None;
                preparation.await
            }
        };
        pending.1 = None;
        let lease = result.map(|handle| {
            handle.map(|handle| {
                Rc::new(NativeLease {
                    desktop: desktop.clone(),
                    handle,
                })
            })
        });
        self.assert_open(signal)?;
        Ok(lease?)
    }

    /// Prepare before starting a gesture. Dropping or releasing the result retires the preparation.
    pub async fn prepare(
        &self,
        source: FileDragSource,
        signal: &Cancellation,
    ) -> Result<PreparedFileDrag, DragError> {
        self.assert_open(signal)?;
        let preparation = if let Some(desktop) = &self.desktop {
            let mut lease = None;
            if let Some(address) = &source.resource_address {
                let (sha256, size) = match &source.content {
                    SourceContent::Bytes { bytes, .. } => (
                        Some(format!("{:x}", Sha256::digest(bytes))),
                        Some(bytes.len()),
                    ),
                    SourceContent::Url(_) => (None, None),
                };
                lease = self
                    .prepare_native(
                        desktop,
                        NativeSource::Resource {
                            address: address.clone(),
                            naming: source.naming.clone(),
                            sha256,
                            size,
                        },
                        signal,
                    )
                    .await
                    .unwrap_or(None);
                self.assert_open(signal)?;
            }
            let lease = match lease {
                Some(lease) => lease,
                None => {
                    let file = self.read_source(&source, signal).await?;
                    self.prepare_native(
                        desktop,
                        NativeSource::Bytes {
                            file,
                            output_extension: source.naming.output_extension,
                        },
                        signal,
                    )
                    .await?
                    .ok_or(DragError::Unavailable)?
                }
            };
            Preparation::Native(lease)
        } else {
            Preparation::Local(Rc::new(self.read_source(&source, signal).await?))
        };
        self.assert_open(signal)?;
        let id = Uuid::new_v4();
        self.state.borrow_mut().prepared.insert(id, preparation);
        Ok(PreparedFileDrag {
            id,
            state: Rc::downgrade(&self.state),
            report_failure: self.report_failure.clone(),
            lifetime: self.lifetime.clone(),
        })
    }
}

impl Drop for FileTransfers {
    fn drop(&mut self) {
        self.dispose();
    }
}

struct LocalDragEnd {
    state: Weak<RefCell<State>>,
    token: Uuid,
}

impl Drop for LocalDragEnd {
    fn drop(&mut self) {
        let Some(state) = self.state.upgrade() else {
            return;
        };
        let mut state = state.borrow_mut();
        if state
            .active
            .as_ref()
            .is_some_and(|active| active.token == self.token)
        {
            state.active = None;
        }
    }
}

/// A release-on-drop preparation. The source retains this while the gesture is armed.
pub struct PreparedFileDrag {
    id: Uuid,
    state: Weak<RefCell<State>>,
    report_failure: FailureReporter,
    lifetime: Cancellation,
}

impl PreparedFileDrag {
    fn local_state(&self) -> Option<Rc<RefCell<State>>> {
        let state = self.state.upgrade()?;
        let is_local = matches!(
            state.borrow().prepared.get(&self.id),
            Some(Preparation::Local(_))
        );
        is_local.then_some(state)
    }

    /// Bind GPUI copy dragging on an armed local source. The drag view, not the source row,
    /// owns the end guard, so dropping remains valid after the source unmounts.
    pub fn bind_local<E, V>(
        &self,
        element: E,
        preview: impl Fn(&ByteFile, &mut Window, &mut App) -> V + 'static,
    ) -> E
    where
        E: StatefulInteractiveElement,
        V: Render,
    {
        let Some(state) = self.local_state() else {
            return element;
        };
        let state = Rc::downgrade(&state);
        let id = self.id;
        element.on_drag(
            LocalFileDrag(Uuid::new_v4()),
            move |payload, _, window, cx| {
                let file = state.upgrade().and_then(|state| {
                    let mut state = state.borrow_mut();
                    let Some(Preparation::Local(file)) = state.prepared.get(&id) else {
                        return None;
                    };
                    let file = file.clone();
                    state.active = Some(Active {
                        token: payload.0,
                        file: file.clone(),
                    });
                    Some(file)
                });
                let view = file.as_ref().map(|file| preview(file, window, cx));
                let view = view.map(|view| cx.new(|_| view));
                cx.new(|_| DragView {
                    view,
                    _end: LocalDragEnd {
                        state: state.clone(),
                        token: payload.0,
                    },
                })
            },
        )
    }

    /// Start native dragging from the pointer gesture. Returns false to suppress the default
    /// GPUI drag, including when the shell subsequently rejects the OS operation.
    pub fn start_native(&self, window: &mut Window, cx: &mut App) -> bool {
        let lease = self.state.upgrade().and_then(|state| {
            let state = state.borrow();
            match state.prepared.get(&self.id) {
                Some(Preparation::Native(lease)) => Some(lease.clone()),
                _ => None,
            }
        });
        if let Some(lease) = lease {
            let started = lease.desktop.start(&lease.handle, window);
            let report = self.report_failure.clone();
            let lifetime = self.lifetime.clone();
            window
                .spawn(cx, async move |cx| {
                    if !matches!(started.await, Ok(true)) && !lifetime.is_cancelled() {
                        let _ = cx.update(|_, app| report(app));
                    }
                    drop(lease);
                })
                .detach();
        }
        false
    }

    /// Prevent further starts. An active drop or OS start retains its own lease.
    pub fn release(&self) {
        if let Some(state) = self.state.upgrade() {
            let item = state.borrow_mut().prepared.remove(&self.id);
            drop(item);
        }
    }
}

impl Drop for PreparedFileDrag {
    fn drop(&mut self) {
        self.release();
    }
}

struct DragView<V: Render> {
    view: Option<dsh_ui_prelude::gpui::Entity<V>>,
    _end: LocalDragEnd,
}

impl<V: Render> Render for DragView<V> {
    fn render(
        &mut self,
        _: &mut Window,
        _: &mut dsh_ui_prelude::gpui::Context<Self>,
    ) -> impl dsh_ui_prelude::gpui::IntoElement {
        dsh_ui_prelude::div().children(self.view.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::{FutureExt, channel::oneshot, executor::block_on, future};

    #[derive(Default)]
    struct Files {
        urls: RefCell<Vec<String>>,
    }

    impl SourceFiles for Files {
        fn fetch<'a>(
            &'a self,
            url: &'a str,
        ) -> LocalBoxFuture<'a, anyhow::Result<(Arc<[u8]>, String)>> {
            self.urls.borrow_mut().push(url.to_owned());
            future::ready(Ok((
                Arc::from(&b"%PDF-original"[..]),
                "application/pdf".into(),
            )))
            .boxed_local()
        }

        fn resolve_drag_file_name(&self, naming: &DragFileName) -> String {
            assert_eq!(naming.media_type, "application/pdf");
            "report.pdf".into()
        }
    }

    #[derive(Default)]
    struct Desktop {
        requests: RefCell<Vec<(DragRequestId, NativeSource)>>,
        cancelled: RefCell<Vec<DragRequestId>>,
        released: RefCell<Vec<DragHandle>>,
        response: RefCell<Option<oneshot::Receiver<DragHandle>>>,
    }

    impl NativeFileDrag for Desktop {
        fn prepare(
            &self,
            source: NativeSource,
            id: DragRequestId,
        ) -> LocalBoxFuture<'_, anyhow::Result<Option<DragHandle>>> {
            let resource = matches!(source, NativeSource::Resource { .. });
            self.requests.borrow_mut().push((id, source));
            let response = self.response.take();
            async move {
                if let Some(response) = response {
                    Ok(Some(response.await?))
                } else if resource {
                    Ok(None)
                } else {
                    Ok(Some(DragHandle("staged".into())))
                }
            }
            .boxed_local()
        }

        fn cancel(&self, id: DragRequestId) {
            self.cancelled.borrow_mut().push(id);
        }

        fn start(
            &self,
            _: &DragHandle,
            _: &mut Window,
        ) -> LocalBoxFuture<'static, anyhow::Result<bool>> {
            future::ready(Ok(true)).boxed_local()
        }

        fn release(&self, handle: &DragHandle) {
            self.released.borrow_mut().push(handle.clone());
        }
    }

    fn source(content: SourceContent) -> FileDragSource {
        FileDragSource {
            content,
            naming: DragFileName {
                name: Some("report".into()),
                media_type: String::new(),
                output_extension: None,
            },
            resource_address: Some("dsh-resource://file/session/s/report.pdf".into()),
        }
    }

    #[test]
    fn accepts_authorized_resource_without_fetching_url() {
        let files = Rc::new(Files::default());
        let desktop = Rc::new(Desktop::default());
        let (send, receive) = oneshot::channel();
        send.send(DragHandle("borrowed".into())).unwrap();
        desktop.response.replace(Some(receive));
        let transfers = FileTransfers::new(files.clone(), Some(desktop.clone()), |_| {});
        let prepared = block_on(transfers.prepare(
            source(SourceContent::Url("/pdf".into())),
            &Cancellation::default(),
        ))
        .unwrap();
        assert!(files.urls.borrow().is_empty());
        assert!(matches!(
            &desktop.requests.borrow()[0].1,
            NativeSource::Resource {
                sha256: None,
                size: None,
                ..
            }
        ));
        prepared.release();
        transfers.dispose();
        assert_eq!(*desktop.released.borrow(), [DragHandle("borrowed".into())]);
    }

    #[test]
    fn copies_original_bytes_after_resource_refusal() {
        let desktop = Rc::new(Desktop::default());
        let transfers =
            FileTransfers::new(Rc::new(Files::default()), Some(desktop.clone()), |_| {});
        let bytes = Arc::from(&b"%PDF-original"[..]);
        let content = SourceContent::Bytes {
            bytes,
            media_type: "application/pdf".into(),
        };
        let _prepared =
            block_on(transfers.prepare(source(content), &Cancellation::default())).unwrap();
        let requests = desktop.requests.borrow();
        match &requests[0].1 {
            NativeSource::Resource {
                sha256: Some(hash),
                size: Some(13),
                ..
            } => assert_eq!(hash.len(), 64),
            request => panic!("expected resource manifest: {request:?}"),
        }
        match &requests[1].1 {
            NativeSource::Bytes { file, .. } => {
                assert_eq!(file.name, "report.pdf");
                assert_eq!(&*file.bytes, b"%PDF-original");
            }
            request => panic!("expected byte copy: {request:?}"),
        }
        assert_ne!(requests[0].0, requests[1].0);
    }

    #[test]
    fn cancels_pending_request_then_releases_a_late_handle() {
        let desktop = Rc::new(Desktop::default());
        let (send, receive) = oneshot::channel();
        desktop.response.replace(Some(receive));
        let transfers =
            FileTransfers::new(Rc::new(Files::default()), Some(desktop.clone()), |_| {});
        let signal = Cancellation::default();
        let mut preparing =
            Box::pin(transfers.prepare(source(SourceContent::Url("/pdf".into())), &signal));
        assert!(preparing.as_mut().now_or_never().is_none());
        let id = desktop.requests.borrow()[0].0;
        signal.cancel();
        assert!(preparing.as_mut().now_or_never().is_none());
        assert_eq!(*desktop.cancelled.borrow(), [id]);
        send.send(DragHandle("late".into())).unwrap();
        assert!(matches!(block_on(preparing), Err(DragError::Cancelled)));
        assert_eq!(*desktop.released.borrow(), [DragHandle("late".into())]);
        assert_eq!(desktop.requests.borrow().len(), 1);
    }
}
