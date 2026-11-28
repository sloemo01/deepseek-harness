//! `WorkingDirectoryService`: one owner for each Session's directory and its
//! model-visible changes.
//!
//! Exact port of the oracle `packages/session/working-directory/src/index.ts`.
//! A Session works in one directory. Relative paths resolve from it, and it is
//! the workspace root that the write boundary, file views, and discovery
//! follow. Only Host operations move it, through [`WorkingDirectoryService::set`]
//! or the recovery of [`WorkingDirectoryService::ensure`]. The
//! `working-directory/change` events of a log written while the model could
//! move the directory do not move it.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use dsh_prelude::futures::future::BoxFuture;
use dsh_prelude::serde_json::json;
use dsh_prelude::tokio::sync::{Mutex as AsyncMutex, Notify};

use super::cancel::CancellationToken;
use super::error::{HarnessError, WorkingDirectoryError, WorkingDirectoryErrorCode};
use super::facades::{AccessRequest, AgentFacade, FsFacade, FsFileType, SessionFacade};
use super::projection::{fold_working_directory, is_absolute};

/// JSON.stringify of a string, for exact oracle message interpolation.
fn js(value: &str) -> String {
    dsh_prelude::serde_json::to_string(value).expect("string serialization is infallible")
}

/// System-prompt context contribution name, fixed by the oracle.
pub const WORKING_DIRECTORY_CONTEXT_NAME: &str = "working-directory:current";

/// Model-visible message source kind of committed transition notices.
pub const WORKING_DIRECTORY_SOURCE_KIND: &str = "working-directory";

/// Terminal validation/commit step of a `working-directory/access` waterfall.
type AccessTerminal = Box<dyn FnOnce() -> BoxFuture<'static, Result<String, HarnessError>> + Send>;

/// One registered `working-directory/access` waterfall listener.
///
/// Coordinate directory validation and publication with a resource operation
/// on the directory, such as a checkout being removed. A listener that must
/// wait awaits that operation, then calls `next`; every other listener calls
/// `next` at once. A rejection fails the access and leaves the recorded
/// directory unchanged; it is not a fallback.
pub type AccessListener = Arc<
    dyn Fn(AccessRequest, AccessChain) -> BoxFuture<'static, Result<String, HarnessError>>
        + Send
        + Sync,
>;

/// The remaining `working-directory/access` waterfall chain handed to each
/// listener as `next`. Waterfall listeners MUST call `next` to delegate;
/// dropping it short-circuits the chain, exactly as in cordis.
pub struct AccessChain {
    listeners: Arc<Vec<(u64, AccessListener)>>,
    index: usize,
    request: AccessRequest,
    terminal: Option<AccessTerminal>,
}

impl AccessChain {
    /// Delegate to the next listener, or perform validation and commit when
    /// the chain is exhausted.
    pub fn next(mut self) -> BoxFuture<'static, Result<String, HarnessError>> {
        if self.index >= self.listeners.len() {
            let terminal = self
                .terminal
                .take()
                .expect("working-directory/access terminal invoked once");
            return terminal();
        }
        let listener = self.listeners[self.index].1.clone();
        self.index += 1;
        listener(self.request.clone(), self)
    }
}

/// One system-prompt context assembly entry, reduced to the fields this
/// package reads and writes during `system-prompt/assemble`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AssemblyContextEntry {
    /// Context contribution name.
    pub name: String,
    /// Contributed text.
    pub text: String,
    /// Whether the assembler interpolates `{{variables}}` in the text.
    pub interpolate: bool,
}

/// Reconcile the required current-directory context after the rest of the
/// assembly ran, exactly as the oracle's prepended `system-prompt/assemble`
/// listener does after `next()`:
///
/// - when no `working-directory:current` contribution survives, a fresh one
///   is unshifted to the front;
/// - otherwise its text is rewritten with the post-recovery directory and
///   interpolation is forced off, so variable-looking directory names render
///   literally.
///
/// Integration note: the `system-prompt` service migrates in another unit.
/// Its assembler must, for assemblies with an agent, first run
/// [`WorkingDirectoryService::ensure`], then the remaining listeners, then
/// this reconciliation with [`WorkingDirectoryService::context_text`] of the
/// post-ensure state — in a prepended waterfall position.
pub fn reconcile_assembly_contexts(contexts: &mut Vec<AssemblyContextEntry>, text: String) {
    match contexts
        .iter_mut()
        .find(|entry| entry.name == WORKING_DIRECTORY_CONTEXT_NAME)
    {
        None => contexts.insert(
            0,
            AssemblyContextEntry {
                name: WORKING_DIRECTORY_CONTEXT_NAME.to_string(),
                text,
                interpolate: false,
            },
        ),
        Some(contribution) => {
            contribution.text = text;
            contribution.interpolate = false;
        }
    }
}

/// Deployment configuration: default for Sessions without an original project.
#[derive(Clone, Debug, Default)]
pub struct WorkingDirectoryConfig {
    /// Absolute execution-world fallback directory; omitted values use the
    /// launch directory.
    pub default_directory: Option<String>,
}

/// Warn sink for the one non-fatal failure path (notice queueing). Mirrors
/// `ctx.logger.warn`; defaults to `tracing::warn!` when unset.
pub type WarnSink = Arc<dyn Fn(&str) + Send + Sync>;

struct InflightOperations {
    count: AtomicUsize,
    notify: Notify,
}

impl InflightOperations {
    fn track(&self) -> InflightGuard<'_> {
        self.count.fetch_add(1, Ordering::SeqCst);
        InflightGuard { operations: self }
    }

    async fn drain(&self) {
        loop {
            if self.count.load(Ordering::SeqCst) == 0 {
                return;
            }
            let notified = self.notify.notified();
            if self.count.load(Ordering::SeqCst) == 0 {
                return;
            }
            notified.await;
        }
    }
}

struct InflightGuard<'a> {
    operations: &'a InflightOperations,
}

impl Drop for InflightGuard<'_> {
    fn drop(&mut self) {
        self.operations.count.fetch_sub(1, Ordering::SeqCst);
        self.operations.notify.notify_waiters();
    }
}

/// One owner for each Session's directory and its model-visible changes.
pub struct WorkingDirectoryService {
    fs: Arc<dyn FsFacade>,
    /// Absolute deployment fallback for Sessions with no recorded original directory.
    default_directory: String,
    lifecycle: CancellationToken,
    pending: Mutex<HashMap<String, Arc<AsyncMutex<()>>>>,
    operations: InflightOperations,
    access_listeners: RwLock<(u64, Arc<Vec<(u64, AccessListener)>>)>,
    warn: WarnSink,
}

impl WorkingDirectoryService {
    /// Construct the service. `defaultDirectory` falls back to the launch
    /// directory and must be absolute; a relative deployment default is
    /// rejected before any Session is accepted, failing loud at load.
    pub fn new(
        fs: Arc<dyn FsFacade>,
        config: WorkingDirectoryConfig,
        launch_directory: impl FnOnce() -> String,
        warn: Option<WarnSink>,
    ) -> Result<Arc<Self>, HarnessError> {
        let directory = config
            .default_directory
            .unwrap_or_else(|| launch_directory());
        if !is_absolute(&directory) {
            return Err(HarnessError::plain(
                "working-directory: defaultDirectory must be absolute",
            ));
        }
        Ok(Arc::new(Self {
            fs,
            default_directory: directory,
            lifecycle: CancellationToken::new(),
            pending: Mutex::new(HashMap::new()),
            operations: InflightOperations {
                count: AtomicUsize::new(0),
                notify: Notify::new(),
            },
            access_listeners: RwLock::new((0, Arc::new(Vec::new()))),
            warn: warn.unwrap_or_else(|| {
                Arc::new(|message| {
                    dsh_prelude::tracing::warn!("{message}");
                })
            }),
        }))
    }

    /// Absolute deployment fallback for Sessions with no recorded original directory.
    pub fn default_directory(&self) -> &str {
        &self.default_directory
    }

    /// Register a `working-directory/access` waterfall listener; the returned
    /// disposer removes it, mirroring cordis effect disposal.
    pub fn on_access(self: &Arc<Self>, listener: AccessListener) -> impl FnOnce() + Send + 'static {
        let id = {
            let mut table = self
                .access_listeners
                .write()
                .expect("access listeners poisoned");
            table.0 += 1;
            let id = table.0;
            let mut listeners = (*table.1).clone();
            listeners.push((id, listener));
            table.1 = Arc::new(listeners);
            id
        };
        let service = Arc::clone(self);
        move || {
            let mut table = service
                .access_listeners
                .write()
                .expect("access listeners poisoned");
            let mut listeners = (*table.1).clone();
            listeners.retain(|(existing, _)| *existing != id);
            table.1 = Arc::new(listeners);
        }
    }

    /// Service disposal, mirroring the oracle's effect cleanup: the lifecycle
    /// aborts every pending and future operation with
    /// `working-directory service disposed` (`WORKING_DIRECTORY_UNAVAILABLE`),
    /// then disposal waits for all in-flight operations to settle.
    pub async fn dispose(&self) {
        self.lifecycle.abort(WorkingDirectoryError::new(
            "working-directory service disposed",
            WorkingDirectoryErrorCode::Unavailable,
        ));
        self.operations.drain().await;
    }

    /// Read the committed directory without filesystem I/O: where relative
    /// paths resolve, and the workspace root of everything that follows the
    /// Session's checkout.
    ///
    /// Returns the directory of the last Host move, the original project
    /// before any, or the deployment default when none is recorded.
    pub fn get(&self, session: &Arc<dyn SessionFacade>) -> String {
        self.projection_state(session)
            .unwrap_or_else(|| self.default_directory.clone())
    }

    /// The recorded projection state, or `None` when nothing is recorded.
    fn projection_state(&self, session: &Arc<dyn SessionFacade>) -> Option<String> {
        fold_working_directory(session.header_cwd().as_deref(), &session.snapshot_events())
    }

    /// Required system-prompt context text for one Session, verbatim oracle:
    /// `Current working directory: ${JSON.stringify(directory)}.`
    pub fn context_text(&self, session: &Arc<dyn SessionFacade>) -> String {
        format!("Current working directory: {}.", js(&self.get(session)))
    }

    /// Validate the current directory and restore the original project when
    /// it disappeared.
    ///
    /// Returns the existing directory; recovery is committed before
    /// fulfillment. A notice failure is warned without reverting the committed
    /// state. Rejects with `WORKING_DIRECTORY_UNAVAILABLE` when the original
    /// project is also unavailable or the service is disposed, or with the
    /// rejection of a `working-directory/access` listener.
    pub async fn ensure(
        self: &Arc<Self>,
        agent: Arc<dyn AgentFacade>,
        signal: Option<CancellationToken>,
    ) -> Result<String, HarnessError> {
        let service = Arc::clone(self);
        self.serialize(agent.clone(), signal, move |control| {
            let service = service.clone();
            let agent = agent.clone();
            Box::pin(async move {
                let terminal_service = service.clone();
                service
                    .access_waterfall(agent.clone(), None, control.clone(), move || {
                        let service = terminal_service.clone();
                        let agent = agent.clone();
                        let control = control.clone();
                        Box::pin(async move { service.ensure_validated(agent, control).await })
                    })
                    .await
            })
        })
        .await
    }

    /// Move one Session's directory to `path`. Existing processes keep their
    /// directories. Callers are Host operations that chose the directory; a
    /// model-supplied path would move the workspace-write boundary with it.
    ///
    /// `path` is absolute or relative to the Session's current directory.
    /// Returns the canonical absolute directory, committed before fulfillment.
    /// A notice failure is warned; the next request still receives the
    /// committed directory. Rejects with `WORKING_DIRECTORY_INVALID` for an
    /// empty path and `WORKING_DIRECTORY_NOT_FOUND` when the path is not an
    /// existing directory, or with the rejection of a
    /// `working-directory/access` listener.
    pub async fn set(
        self: &Arc<Self>,
        agent: Arc<dyn AgentFacade>,
        path: impl Into<String>,
        signal: Option<CancellationToken>,
    ) -> Result<String, HarnessError> {
        let path = path.into();
        let service = Arc::clone(self);
        self.serialize(agent.clone(), signal, move |control| {
            let service = service.clone();
            let agent = agent.clone();
            Box::pin(async move {
                let terminal_service = service.clone();
                service
                    .access_waterfall(
                        agent.clone(),
                        Some(path.clone()),
                        control.clone(),
                        move || {
                            let service = terminal_service.clone();
                            let agent = agent.clone();
                            let control = control.clone();
                            let path = path.clone();
                            Box::pin(
                                async move { service.set_validated(agent, path, control).await },
                            )
                        },
                    )
                    .await
            })
        })
        .await
    }

    /// Terminal validation of `ensure` inside the access waterfall.
    async fn ensure_validated(
        &self,
        agent: Arc<dyn AgentFacade>,
        control: CancellationToken,
    ) -> Result<String, HarnessError> {
        let session = agent.session();
        let current = self.get(&session);
        let target = self.fs.resolve(&current, None, &control).await?;
        let info = self.fs.stat(&target, &control).await?;
        control.check()?;
        agent.assert_active()?;
        if info.map(|i| i.file_type) == Some(FsFileType::Directory) {
            if self.projection_state(&session).is_none() {
                session.append("workspace-root/change", json!({ "cwd": current }))?;
            }
            return Ok(current);
        }
        let original = session
            .header_cwd()
            .unwrap_or_else(|| self.default_directory.clone());
        let unavailable_message = format!(
            "working-directory: directory does not exist: {}; the current working directory {} is also unavailable",
            js(&original),
            js(&current),
        );
        let restored = self
            .directory(&original, &original, &control, move || {
                WorkingDirectoryError::new(
                    unavailable_message,
                    WorkingDirectoryErrorCode::Unavailable,
                )
            })
            .await?;
        self.commit(&agent, &restored, true, &control)?;
        Ok(restored)
    }

    /// Terminal validation of `set` inside the access waterfall.
    async fn set_validated(
        &self,
        agent: Arc<dyn AgentFacade>,
        path: String,
        control: CancellationToken,
    ) -> Result<String, HarnessError> {
        if path.is_empty() {
            return Err(WorkingDirectoryError::new(
                "working-directory: path must not be empty",
                WorkingDirectoryErrorCode::Invalid,
            ));
        }
        let cwd = self.get(&agent.session());
        let missing_message = format!("working-directory: directory does not exist: {}", js(&path));
        let directory = self
            .directory(&path, &cwd, &control, move || {
                WorkingDirectoryError::new(missing_message, WorkingDirectoryErrorCode::NotFound)
            })
            .await?;
        self.commit(&agent, &directory, false, &control)?;
        Ok(directory)
    }

    /// Resolve, stat, and canonicalize one candidate directory. `missing`
    /// builds the failure when the target is absent or not a directory.
    async fn directory(
        &self,
        path: &str,
        cwd: &str,
        control: &CancellationToken,
        missing: impl FnOnce() -> HarnessError,
    ) -> Result<String, HarnessError> {
        let target = self.fs.resolve(path, Some(cwd), control).await?;
        let info = self.fs.stat(&target, control).await?;
        control.check()?;
        if info.map(|i| i.file_type) != Some(FsFileType::Directory) {
            return Err(missing());
        }
        Ok(self.fs.process_path(&target))
    }

    /// Commit a validated directory change: durable event first, then the
    /// model-visible transition notice. A notice failure is warned without
    /// reverting the committed state.
    fn commit(
        &self,
        agent: &Arc<dyn AgentFacade>,
        directory: &str,
        recovered: bool,
        control: &CancellationToken,
    ) -> Result<(), HarnessError> {
        control.check()?;
        agent.assert_active()?;
        let session = agent.session();
        let previous = self.get(&session);
        if previous == directory {
            return Ok(());
        }
        session.append("workspace-root/change", json!({ "cwd": directory }))?;
        let text = if recovered {
            format!(
                "The working directory {} is unavailable. The working directory is now {}.",
                js(&previous),
                js(directory),
            )
        } else {
            format!(
                "The working directory changed from {} to {}.",
                js(&previous),
                js(directory),
            )
        };
        if let Err(error) = agent.inject_user_message(&text, WORKING_DIRECTORY_SOURCE_KIND) {
            (self.warn)(&format!(
                "working-directory: committed {}, but could not queue its notice: {}",
                js(directory),
                error.js_string(),
            ));
        }
        Ok(())
    }

    /// Run the `working-directory/access` waterfall: listeners in registration
    /// order delegate through `next`; the innermost step validates and commits.
    async fn access_waterfall(
        &self,
        agent: Arc<dyn AgentFacade>,
        path: Option<String>,
        control: CancellationToken,
        terminal: impl FnOnce() -> BoxFuture<'static, Result<String, HarnessError>> + Send + 'static,
    ) -> Result<String, HarnessError> {
        let listeners = self
            .access_listeners
            .read()
            .expect("access listeners poisoned")
            .1
            .clone();
        let chain = AccessChain {
            listeners,
            index: 0,
            request: AccessRequest {
                agent,
                path,
                signal: control,
            },
            terminal: Some(Box::new(terminal)),
        };
        chain.next().await
    }

    /// Serialize one operation per Session, combining the caller's
    /// cancellation with the service lifecycle. Mirrors the oracle exactly:
    /// operations chain behind the previous one for the same Session even when
    /// it failed; the abort check and fiber check run after the chain
    /// position is acquired, so an operation cancelled while queued fails fast
    /// and the next queued change still proceeds; every operation is tracked
    /// for disposal drain.
    async fn serialize<Action, Fut>(
        &self,
        agent: Arc<dyn AgentFacade>,
        signal: Option<CancellationToken>,
        action: Action,
    ) -> Result<String, HarnessError>
    where
        Action: FnOnce(CancellationToken) -> Fut + Send,
        Fut: std::future::Future<Output = Result<String, HarnessError>> + Send,
    {
        let control = match signal {
            None => self.lifecycle.clone(),
            Some(signal) => CancellationToken::any(&[self.lifecycle.clone(), signal]),
        };
        let session_key = agent.session().id();
        let lock = {
            let mut pending = self.pending.lock().expect("pending operations poisoned");
            pending
                .entry(session_key)
                .or_insert_with(|| Arc::new(AsyncMutex::new(())))
                .clone()
        };
        let _inflight = self.operations.track();
        let _queue_position = lock.lock().await;
        control.check()?;
        agent.assert_active()?;
        action(control).await
    }
}
