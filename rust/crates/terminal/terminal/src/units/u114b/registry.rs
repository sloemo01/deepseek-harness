use super::*;
use dsh_prelude::futures::future::join_all;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Mutex, Weak},
};
use tokio::sync::watch;

type Error = TerminalError;
type SendOutcome = Result<SendResult, Error>;
type CloseOutcome = Result<(), Error>;

#[derive(Default)]
struct State {
    disposing: bool,
    next_id: u64,
    owners: BTreeSet<OwnerId>,
    retired: BTreeSet<OwnerId>,
    backends: Vec<Arc<dyn Backend>>,
    pending: BTreeMap<SessionId, Arc<Pending>>,
    reserved_names: BTreeMap<OwnerId, BTreeSet<String>>,
    sessions: BTreeMap<SessionId, Arc<Session>>,
}

struct Pending {
    id: SessionId,
    owner: OwnerId,
    name: Option<String>,
    signal: TerminalAbortSignal,
    internal_abort: Mutex<Option<Error>>,
    cleanup_failure: Mutex<Option<Error>>,
    settled: watch::Sender<bool>,
}

impl Pending {
    fn abort(&self, reason: Error) {
        {
            let mut internal = self.internal_abort.lock().expect("terminal spawn abort");
            if internal.is_none() {
                *internal = Some(reason.clone());
            }
        }
        self.signal.abort(reason);
    }

    fn abort_from_caller(&self) {
        self.signal.abort(TerminalError::aborted());
    }

    fn internal_abort_reason(&self) -> Option<Error> {
        self.internal_abort
            .lock()
            .expect("terminal spawn abort")
            .clone()
    }

    fn set_cleanup_failure(&self, error: Error) {
        *self
            .cleanup_failure
            .lock()
            .expect("terminal spawn cleanup failure") = Some(error);
    }

    fn cleanup_failure(&self) -> Option<Error> {
        self.cleanup_failure
            .lock()
            .expect("terminal spawn cleanup failure")
            .clone()
    }

    fn settle(&self) {
        self.settled.send_replace(true);
    }

    async fn wait_settled(&self) {
        let mut settled = self.settled.subscribe();
        if *settled.borrow() {
            return;
        }
        let _ = settled.wait_for(|value| *value).await;
    }
}

/// The Rust async cancellation analogue of the service's unpublished-spawn
/// reservation. Dropping the caller's spawn future aborts unpublished backend
/// setup; completing the join disarms this guard because settlement is then
/// already guaranteed by the driver task.
struct SpawnAbortOnDrop {
    pending: Arc<Pending>,
    armed: bool,
}

impl SpawnAbortOnDrop {
    fn new(pending: Arc<Pending>) -> Self {
        Self {
            pending,
            armed: true,
        }
    }

    fn disarm(mut self) {
        self.armed = false;
    }
}

impl Drop for SpawnAbortOnDrop {
    fn drop(&mut self) {
        if self.armed {
            self.pending.abort(TerminalError::aborted());
        }
    }
}

struct SpawnSettlement {
    state: Arc<Mutex<State>>,
    pending: Arc<Pending>,
    cleanup_failure: Option<Error>,
}

impl SpawnSettlement {
    fn new(state: Arc<Mutex<State>>, pending: Arc<Pending>) -> Self {
        Self {
            state,
            pending,
            cleanup_failure: None,
        }
    }
}

impl Drop for SpawnSettlement {
    fn drop(&mut self) {
        {
            let mut state = self.state.lock().expect("terminal registry");
            if let Some(name) = &self.pending.name
                && let Some(names) = state.reserved_names.get_mut(&self.pending.owner)
            {
                names.remove(name);
                if names.is_empty() {
                    state.reserved_names.remove(&self.pending.owner);
                }
            }
            if let Some(error) = self.cleanup_failure.take() {
                self.pending.set_cleanup_failure(error);
            } else {
                state.pending.remove(&self.pending.id);
            }
        }
        self.pending.settle();
    }
}

struct Session {
    pending: Arc<Pending>,
    backend: String,
    session: Arc<dyn BackendSession>,
    operation: Mutex<Operation>,
}

#[derive(Default)]
struct Operation {
    active: Option<Arc<TrackedSend>>,
    close: Option<watch::Receiver<Option<CloseOutcome>>>,
    closed: bool,
}

impl Session {
    fn snapshot(&self) -> SessionSnapshot {
        SessionSnapshot {
            id: self.pending.id,
            name: self.pending.name.clone(),
            backend: self.backend.clone(),
            pid: self.session.pid(),
            status: self.session.status(),
        }
    }
}

struct TrackedSend {
    backend: Arc<dyn SendOperation>,
    result: watch::Receiver<Option<SendOutcome>>,
}

#[async_trait]
impl SendOperation for TrackedSend {
    async fn done(&self) -> SendOutcome {
        let mut result = self.result.clone();
        result
            .wait_for(Option::is_some)
            .await
            .ok()
            .and_then(|value| value.clone())
            .unwrap_or_else(|| {
                Err(Error::new(
                    error_codes::CLEANUP_FAILED,
                    "terminal send did not settle",
                ))
            })
    }

    fn read_output(&self) -> SendRead {
        self.backend.read_output()
    }

    fn cancel(&self) -> bool {
        self.backend.cancel()
    }
}

enum CloseInvocation {
    Started(watch::Receiver<Option<CloseOutcome>>),
    Joined(watch::Receiver<Option<CloseOutcome>>),
    AlreadyClosed,
}

/// In-process registry for replaceable PTY backends and owner-scoped sessions.
///
/// The service owns id minting, publication, authorization, pending-spawn
/// cancellation, exact-owner fencing, concurrent close joining, and awaited
/// cleanup. Backend implementations own PTY mechanics.
#[derive(Clone, Default)]
pub struct TerminalService(Arc<Mutex<State>>);

pub struct BackendRegistration {
    state: Weak<Mutex<State>>,
    backend: Arc<dyn Backend>,
}

impl Drop for BackendRegistration {
    fn drop(&mut self) {
        if let Some(state) = self.state.upgrade() {
            state
                .lock()
                .expect("terminal registry")
                .backends
                .retain(|backend| !Arc::ptr_eq(backend, &self.backend));
        }
    }
}

impl TerminalService {
    /// Register one backend type. Dropping the returned registration removes
    /// exactly that contribution, even if another backend reused the type.
    pub fn register_backend(
        &self,
        backend: Arc<dyn Backend>,
    ) -> Result<BackendRegistration, Error> {
        let mut state = self.0.lock().expect("terminal registry");
        if backend.kind().is_empty() {
            return Err(Error::plain("pty backend type must be non-empty"));
        }
        if state
            .backends
            .iter()
            .any(|existing| existing.kind() == backend.kind())
        {
            return Err(Error::new(
                error_codes::DUPLICATE_BACKEND,
                format!(
                    "a PTY backend named \"{}\" is already registered",
                    backend.kind()
                ),
            ));
        }
        state.backends.push(backend.clone());
        Ok(BackendRegistration {
            state: Arc::downgrade(&self.0),
            backend,
        })
    }

    /// List registered backend types in registration order.
    pub fn list_backends(&self) -> Vec<String> {
        self.0
            .lock()
            .expect("terminal registry")
            .backends
            .iter()
            .map(|backend| backend.kind().to_owned())
            .collect()
    }

    /// Register the unique live owner identity. Integration calls this when
    /// the corresponding agent becomes live and `dispose_owner` when its
    /// scope is retired.
    pub fn register_owner(&self, owner: OwnerId) -> Result<(), Error> {
        let mut state = self.0.lock().expect("terminal registry");
        if state.disposing {
            return Err(disposing());
        }
        if state.retired.contains(&owner) {
            return Err(owner_not_registered(&owner));
        }
        state.owners.insert(owner);
        Ok(())
    }

    /// Create and publish one owner-scoped session after backend setup succeeds.
    pub async fn spawn(
        &self,
        owner: &OwnerId,
        request: SpawnRequest,
        cancellation: &CancellationToken,
    ) -> Result<SpawnResult, Error> {
        if self.0.lock().expect("terminal registry").disposing {
            return Err(disposing());
        }
        if cancellation.is_cancelled() {
            return Err(TerminalError::aborted());
        }

        let (backend, pending) = {
            let mut state = self.0.lock().expect("terminal registry");
            if state.disposing {
                return Err(disposing());
            }
            if !state.owners.contains(owner) {
                return Err(owner_not_registered(owner));
            }
            let backend = state
                .backends
                .iter()
                .find(|backend| backend.kind() == request.backend)
                .cloned()
                .ok_or_else(|| {
                    Error::new(
                        error_codes::NO_BACKEND,
                        format!("no PTY backend registered for \"{}\"", request.backend),
                    )
                })?;
            if request.name.as_deref() == Some("") {
                return Err(Error::plain("PTY session name must be non-empty"));
            }
            if let Some(name) = &request.name {
                if state.sessions.values().any(|session| {
                    &session.pending.owner == owner && session.pending.name.as_ref() == Some(name)
                }) {
                    return Err(Error::new(
                        error_codes::DUPLICATE_NAME,
                        format!("PTY session name \"{name}\" already exists for this owner"),
                    ));
                }
                if state
                    .reserved_names
                    .get(owner)
                    .is_some_and(|names| names.contains(name))
                {
                    return Err(Error::new(
                        error_codes::DUPLICATE_NAME,
                        format!("PTY session name \"{name}\" is already being created"),
                    ));
                }
                state
                    .reserved_names
                    .entry(owner.clone())
                    .or_default()
                    .insert(name.clone());
            }
            state.next_id += 1;
            let (settled, _) = watch::channel(false);
            let pending = Arc::new(Pending {
                id: SessionId::mint(state.next_id),
                owner: owner.clone(),
                name: request.name.clone(),
                signal: TerminalAbortSignal::new(),
                internal_abort: Mutex::new(None),
                cleanup_failure: Mutex::new(None),
                settled,
            });
            state.pending.insert(pending.id, pending.clone());
            (backend, pending)
        };

        if cancellation.is_cancelled() {
            pending.abort_from_caller();
        }
        tokio::spawn(forward_caller_cancellation(
            pending.clone(),
            cancellation.clone(),
        ));
        let abort_on_drop = SpawnAbortOnDrop::new(pending.clone());
        let caller = cancellation.clone();
        let driver_state = self.0.clone();
        let driver = tokio::spawn(async move {
            run_spawn(driver_state, backend, pending, request, caller).await
        });
        let result = match driver.await {
            Ok(result) => result,
            Err(error) if error.is_panic() => std::panic::resume_unwind(error.into_panic()),
            Err(error) => Err(Error::new(
                error_codes::CLEANUP_FAILED,
                format!("PTY spawn driver failed: {error}"),
            )),
        };
        abort_on_drop.disarm();
        result
    }

    /// Test whether an exact owner has a published session or unpublished spawn.
    pub fn has_owner_activity(&self, owner: &OwnerId) -> bool {
        let state = self.0.lock().expect("terminal registry");
        state
            .pending
            .values()
            .chain(state.sessions.values().map(|session| &session.pending))
            .any(|record| &record.owner == owner)
    }

    /// List fresh snapshots for exactly one owner in publication order.
    pub fn list(&self, owner: &OwnerId) -> Vec<SessionSnapshot> {
        self.0
            .lock()
            .expect("terminal registry")
            .sessions
            .values()
            .filter(|session| &session.pending.owner == owner)
            .map(|session| session.snapshot())
            .collect()
    }

    fn owned(&self, owner: &OwnerId, id: SessionId) -> Result<Arc<Session>, Error> {
        let state = self.0.lock().expect("terminal registry");
        let session = state.sessions.get(&id).ok_or_else(|| {
            Error::new(error_codes::NO_SESSION, format!("unknown PTY session {id}"))
        })?;
        if &session.pending.owner != owner {
            return Err(Error::new(
                error_codes::FOREIGN_SESSION,
                format!("PTY session {id} belongs to another agent"),
            ));
        }
        Ok(session.clone())
    }

    /// Start one exclusive interactive send.
    pub fn start_send(
        &self,
        owner: &OwnerId,
        id: SessionId,
        request: SendRequest,
    ) -> Result<Arc<dyn SendOperation>, Error> {
        let session = self.owned(owner, id)?;
        let backend = {
            let mut operation = session.operation.lock().expect("terminal send");
            if operation.close.is_some() || operation.closed {
                return Err(Error::new(
                    error_codes::SESSION_CLOSING,
                    format!("PTY session {id} is closing"),
                ));
            }
            if operation.active.is_some() {
                return Err(Error::new(
                    error_codes::SEND_ACTIVE,
                    format!("PTY session {id} already has an active send"),
                ));
            }
            let backend = session.session.start_send(request)?;
            let (settled, result) = watch::channel(None);
            let tracked = Arc::new(TrackedSend {
                backend: backend.clone(),
                result,
            });
            operation.active = Some(tracked.clone());
            (backend, tracked, settled)
        };
        let (backend, tracked, settled) = backend;
        tokio::spawn(async move {
            let result = backend.done().await;
            let mut operation = session.operation.lock().expect("terminal send");
            operation.active = None;
            drop(operation);
            settled.send_replace(Some(result));
        });
        Ok(tracked)
    }

    /// Read one bounded scrollback page from an owned session.
    pub fn read(
        &self,
        owner: &OwnerId,
        id: SessionId,
        request: ReadRequest,
    ) -> Result<ReadResult, Error> {
        Ok(self.owned(owner, id)?.session.read(request))
    }

    /// Deliver an allowed signal through an owned backend session.
    pub async fn signal(
        &self,
        owner: &OwnerId,
        id: SessionId,
        signal: Signal,
    ) -> Result<u32, Error> {
        self.owned(owner, id)?.session.signal(signal).await
    }

    /// Deliver a signal and return the source-compatible result object.
    ///
    /// `signal` keeps the legacy compact Rust return; this adapter is the exact
    /// integration representation with `delivered: true` and `targetPgid`.
    pub async fn signal_result(
        &self,
        owner: &OwnerId,
        id: SessionId,
        signal: Signal,
    ) -> Result<TerminalSignalResult, Error> {
        self.signal(owner, id, signal)
            .await
            .map(TerminalSignalResult::delivered)
    }

    /// Close one owned session and remove it only after quiescent backend cleanup.
    pub async fn kill(&self, owner: &OwnerId, id: SessionId, reason: &str) -> Result<bool, Error> {
        let session = self.owned(owner, id)?;
        self.close(session, reason).await
    }

    fn begin_close(&self, session: &Arc<Session>, reason: &str) -> CloseInvocation {
        let mut operation = session.operation.lock().expect("terminal close");
        if operation.closed {
            return CloseInvocation::AlreadyClosed;
        }
        if let Some(close) = &operation.close {
            return CloseInvocation::Joined(close.clone());
        }
        let (settled, result) = watch::channel(None);
        operation.close = Some(result.clone());
        drop(operation);

        let driver_session = session.clone();
        let backend_session = session.session.clone();
        let state = self.0.clone();
        let reason = reason.to_owned();
        tokio::spawn(async move {
            let close_result = backend_session.close(&reason).await;
            let succeeded = close_result.is_ok();
            {
                let mut operation = driver_session.operation.lock().expect("terminal close");
                if succeeded {
                    operation.closed = true;
                } else {
                    operation.close = None;
                }
            }
            if succeeded {
                state
                    .lock()
                    .expect("terminal registry")
                    .sessions
                    .remove(&driver_session.pending.id);
            }
            settled.send_replace(Some(close_result));
        });
        CloseInvocation::Started(result)
    }

    async fn wait_close(mut close: watch::Receiver<Option<CloseOutcome>>) -> Result<(), Error> {
        close
            .wait_for(Option::is_some)
            .await
            .ok()
            .and_then(|value| value.clone())
            .unwrap_or_else(|| {
                Err(Error::new(
                    error_codes::CLEANUP_FAILED,
                    "PTY session close did not settle",
                ))
            })
    }

    async fn close(&self, session: Arc<Session>, reason: &str) -> Result<bool, Error> {
        match self.begin_close(&session, reason) {
            CloseInvocation::Started(close) => Self::wait_close(close).await.map(|_| true),
            CloseInvocation::Joined(close) => Self::wait_close(close).await.map(|_| false),
            CloseInvocation::AlreadyClosed => Ok(false),
        }
    }

    /// Retire one owner, abort unpublished setup, close published sessions, and
    /// await every owned lifecycle operation before returning.
    pub async fn dispose_owner(&self, owner: &OwnerId) -> Result<(), Error> {
        {
            let mut state = self.0.lock().expect("terminal registry");
            state.owners.remove(owner);
            state.retired.insert(owner.clone());
        }
        let result = self
            .abort_and_close(
                Some(owner),
                Error::new(error_codes::OWNER_NOT_LIVE, "PTY owner is no longer live"),
                "PTY owner disposed",
            )
            .await;
        self.0
            .lock()
            .expect("terminal registry")
            .reserved_names
            .remove(owner);
        result
    }

    /// Dispose the service. Cleanup is best-effort: all sessions are attempted,
    /// backend registrations and pending reservations are cleared even when a
    /// close fails, and every collected failure is aggregated.
    pub async fn dispose(&self) -> Result<(), Error> {
        self.0.lock().expect("terminal registry").disposing = true;
        let result = self
            .abort_and_close(
                None,
                Error::new(error_codes::SERVICE_DISPOSING, "PTY service is disposing"),
                "PTY service disposed",
            )
            .await;
        {
            let mut state = self.0.lock().expect("terminal registry");
            state.backends.clear();
            state.pending.clear();
            state.reserved_names.clear();
            let owners = state.owners.iter().cloned().collect::<Vec<_>>();
            state.retired.extend(owners);
            state.owners.clear();
        }
        result
    }

    async fn abort_pending_spawns(
        &self,
        owner: Option<&OwnerId>,
        reason: Error,
    ) -> Result<(), Error> {
        let pending = {
            let state = self.0.lock().expect("terminal registry");
            state
                .pending
                .values()
                .filter(|pending| owner.is_none_or(|owner| owner == &pending.owner))
                .cloned()
                .collect::<Vec<_>>()
        };
        for spawn in &pending {
            spawn.abort(reason.clone());
        }
        for spawn in &pending {
            spawn.wait_settled().await;
        }
        let mut failures = Vec::new();
        {
            let mut state = self.0.lock().expect("terminal registry");
            for spawn in pending {
                if let Some(error) = spawn.cleanup_failure() {
                    failures.push(error);
                }
                state.pending.remove(&spawn.id);
            }
        }
        if failures.is_empty() {
            Ok(())
        } else {
            Err(Error::aggregate(
                failures,
                "failed to roll back unpublished PTY setup",
            ))
        }
    }

    async fn close_records(&self, records: Vec<Arc<Session>>, reason: &str) -> Result<(), Error> {
        let results = join_all(records.into_iter().map(|record| {
            let reason = reason.to_owned();
            async move { self.close(record, &reason).await }
        }))
        .await;
        let failures = results
            .into_iter()
            .filter_map(Result::err)
            .collect::<Vec<_>>();
        if failures.is_empty() {
            Ok(())
        } else {
            let count = failures.len();
            Err(Error::aggregate(
                failures,
                format!("failed to close {count} PTY session(s)"),
            ))
        }
    }

    async fn abort_and_close(
        &self,
        owner: Option<&OwnerId>,
        abort_reason: Error,
        close_reason: &str,
    ) -> Result<(), Error> {
        let mut failures = Vec::new();
        if let Err(error) = self.abort_pending_spawns(owner, abort_reason).await {
            failures.push(error);
        }
        let records = {
            let state = self.0.lock().expect("terminal registry");
            state
                .sessions
                .values()
                .filter(|session| owner.is_none_or(|owner| owner == &session.pending.owner))
                .cloned()
                .collect::<Vec<_>>()
        };
        if let Err(error) = self.close_records(records, close_reason).await {
            failures.push(error);
        }
        if failures.is_empty() {
            Ok(())
        } else {
            Err(Error::aggregate(
                failures,
                "failed to clean up PTY lifecycle",
            ))
        }
    }
}

async fn forward_caller_cancellation(pending: Arc<Pending>, caller: CancellationToken) {
    tokio::select! {
        biased;
        () = caller.cancelled() => pending.abort_from_caller(),
        () = pending.wait_settled() => {},
    }
}

async fn run_spawn(
    state: Arc<Mutex<State>>,
    backend: Arc<dyn Backend>,
    pending: Arc<Pending>,
    request: SpawnRequest,
    caller: CancellationToken,
) -> Result<SpawnResult, Error> {
    let mut settlement = SpawnSettlement::new(state.clone(), pending.clone());
    let backend_kind = request.backend.clone();
    let spec = SpawnSpec {
        session_id: pending.id,
        owner: pending.owner.clone(),
        r#type: request.backend,
        name: request.name,
        cwd: request.cwd,
        signal: pending.signal.clone(),
    };
    match backend.spawn(spec, pending.signal.token()).await {
        Ok(session) => {
            let publication = {
                let mut state = state.lock().expect("terminal registry");
                if caller.is_cancelled() {
                    Err(TerminalError::aborted())
                } else if state.disposing {
                    Err(disposing())
                } else if !state.owners.contains(&pending.owner) {
                    Err(Error::new(
                        error_codes::OWNER_NOT_LIVE,
                        "PTY owner is no longer live",
                    ))
                } else {
                    let record = Arc::new(Session {
                        session: session.clone(),
                        pending: pending.clone(),
                        backend: backend_kind,
                        operation: Mutex::new(Operation::default()),
                    });
                    let result = SpawnResult {
                        session: record.snapshot(),
                        motd: record.session.motd().to_owned(),
                    };
                    state.sessions.insert(pending.id, record);
                    Ok(result)
                }
            };
            match publication {
                Ok(result) => Ok(result),
                Err(error) => {
                    let rollback = match session.close("PTY spawn rolled back").await {
                        Ok(()) => None,
                        Err(close_error) => Some(close_error),
                    };
                    if let Some(close_error) = &rollback {
                        settlement.cleanup_failure = Some(close_error.clone());
                    }
                    Err(final_spawn_failure(error, &caller, &pending, rollback))
                }
            }
        }
        Err(error) => {
            if error.is_backend_cleanup()
                && let Some(cleanup_error) = error.cleanup_error()
            {
                settlement.cleanup_failure = Some(cleanup_error.clone());
            }
            Err(final_spawn_failure(error, &caller, &pending, None))
        }
    }
}

fn final_spawn_failure(
    mut failure: Error,
    caller: &CancellationToken,
    pending: &Pending,
    rollback: Option<Error>,
) -> Error {
    if caller.is_cancelled() {
        failure = TerminalError::aborted();
    } else if let Some(reason) = pending.internal_abort_reason() {
        failure = reason;
    }
    if let Some(rollback_failure) = rollback
        && !caller.is_cancelled()
    {
        return Error::aggregate(
            vec![failure, rollback_failure],
            "PTY spawn and rollback both failed",
        );
    }
    failure
}

fn disposing() -> Error {
    Error::new(error_codes::SERVICE_DISPOSING, "PTY service is disposing")
}

fn owner_not_registered(owner: &OwnerId) -> Error {
    Error::new(
        error_codes::OWNER_NOT_LIVE,
        format!("agent \"{}\" is not the registered PTY owner", owner.0),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use tokio::sync::Notify;

    #[derive(Default)]
    struct Fixture {
        closed: Mutex<Vec<String>>,
        close_gate: Mutex<Option<Arc<Notify>>>,
        reject_close: AtomicBool,
        reject_send: AtomicBool,
        send_tokens: Mutex<Vec<CancellationToken>>,
        spawns: AtomicUsize,
    }

    struct BackendFixture {
        fixture: Arc<Fixture>,
        kind: &'static str,
    }

    #[async_trait]
    impl Backend for BackendFixture {
        fn kind(&self) -> &str {
            self.kind
        }

        async fn spawn(
            &self,
            _: SpawnSpec,
            _: &CancellationToken,
        ) -> Result<Arc<dyn BackendSession>, Error> {
            self.fixture.spawns.fetch_add(1, Ordering::Relaxed);
            Ok(self.fixture.clone())
        }
    }

    #[async_trait]
    impl BackendSession for Fixture {
        fn motd(&self) -> &str {
            "stub ready"
        }

        fn pid(&self) -> Option<u32> {
            Some(123)
        }

        fn start_send(&self, _: SendRequest) -> Result<Arc<dyn SendOperation>, Error> {
            if self.reject_send.load(Ordering::Acquire) {
                return Ok(Arc::new(FailedSend));
            }
            let token = CancellationToken::new();
            self.send_tokens
                .lock()
                .expect("fixture sends")
                .push(token.clone());
            Ok(Arc::new(BlockingSend(token)))
        }

        fn read(&self, request: ReadRequest) -> ReadResult {
            ReadResult {
                text: format!(
                    "{}:{}",
                    request.offset.unwrap_or(0),
                    request.count.unwrap_or(0)
                ),
                total_lines: 1,
                line_begin: 0,
                line_end: 1,
                truncated: false,
            }
        }

        async fn signal(&self, signal: Signal) -> Result<u32, Error> {
            Ok(if signal == Signal::Int { 12 } else { 13 })
        }

        fn status(&self) -> Status {
            if self.closed.lock().expect("fixture close").is_empty() {
                Status::Running
            } else {
                Status::Exited {
                    exit_code: Some(0),
                    signal: None,
                }
            }
        }

        async fn close(&self, reason: &str) -> Result<(), Error> {
            self.closed
                .lock()
                .expect("fixture close")
                .push(reason.to_owned());
            if self.reject_close.load(Ordering::Acquire) {
                return Err(Error::plain("close failed"));
            }
            let gate = self.close_gate.lock().expect("fixture gate").clone();
            if let Some(gate) = gate {
                gate.notified().await;
            }
            for token in self.send_tokens.lock().expect("fixture sends").drain(..) {
                token.cancel();
            }
            Ok(())
        }
    }

    struct FailedSend;

    #[async_trait]
    impl SendOperation for FailedSend {
        async fn done(&self) -> SendOutcome {
            Err(TerminalError::plain("send failed"))
        }

        fn read_output(&self) -> SendRead {
            SendRead::default()
        }

        fn cancel(&self) -> bool {
            false
        }
    }

    struct BlockingSend(CancellationToken);

    #[async_trait]
    impl SendOperation for BlockingSend {
        async fn done(&self) -> SendOutcome {
            self.0.cancelled().await;
            Ok(SendResult {
                viewport: "done".into(),
                wait_reason: WaitReason::StdinRead,
                session_status: Status::Running,
                truncated: false,
            })
        }

        fn read_output(&self) -> SendRead {
            SendRead {
                delta: "delta".into(),
                truncated: false,
            }
        }

        fn cancel(&self) -> bool {
            self.0.cancel();
            true
        }
    }

    fn fixture(kind: &'static str) -> (Arc<BackendFixture>, Arc<Fixture>) {
        let fixture = Arc::new(Fixture::default());
        (
            Arc::new(BackendFixture {
                fixture: fixture.clone(),
                kind,
            }),
            fixture,
        )
    }

    fn owner() -> OwnerId {
        OwnerId("owner".into())
    }

    fn spawn_request(name: Option<&str>) -> SpawnRequest {
        SpawnRequest {
            backend: "stub".into(),
            name: name.map(str::to_owned),
            cwd: None,
        }
    }

    #[tokio::test]
    async fn publishes_only_after_spawn_and_fences_operations_to_owner() {
        let service = TerminalService::default();
        let (backend, _fixture) = fixture("stub");
        let registration = service.register_backend(backend).unwrap();
        let owner = owner();
        let foreign = OwnerId("foreign".into());
        service.register_owner(owner.clone()).unwrap();
        let token = CancellationToken::new();

        let created = service
            .spawn(&owner, spawn_request(Some("main")), &token)
            .await
            .unwrap();
        assert_eq!(created.session.id.to_string(), "pty-1");
        assert_eq!(created.session.name.as_deref(), Some("main"));
        assert_eq!(created.session.backend, "stub");
        assert_eq!(created.session.pid, Some(123));
        assert_eq!(created.session.status, Status::Running);
        assert_eq!(created.motd, "stub ready");
        assert!(service.has_owner_activity(&owner));
        assert_eq!(service.list(&owner).len(), 1);
        assert!(service.list(&foreign).is_empty());
        assert_eq!(
            service
                .read(&foreign, created.session.id, ReadRequest::default())
                .unwrap_err()
                .code,
            error_codes::FOREIGN_SESSION
        );
        assert_eq!(
            service
                .read(
                    &owner,
                    created.session.id,
                    ReadRequest {
                        offset: Some(2),
                        count: Some(3),
                    },
                )
                .unwrap()
                .text,
            "2:3"
        );
        assert_eq!(
            service
                .signal(&owner, created.session.id, Signal::Int)
                .await
                .unwrap(),
            12
        );
        drop(registration);
        assert!(service.list_backends().is_empty());
    }

    #[tokio::test]
    async fn rejects_unknown_backend_inactive_owner_duplicate_names_and_active_sends() {
        let service = TerminalService::default();
        let owner = owner();
        let token = CancellationToken::new();
        assert_eq!(
            service
                .spawn(&owner, spawn_request(None), &token)
                .await
                .unwrap_err()
                .code,
            error_codes::OWNER_NOT_LIVE
        );
        service.register_owner(owner.clone()).unwrap();
        assert_eq!(
            service
                .spawn(&owner, spawn_request(None), &token)
                .await
                .unwrap_err()
                .code,
            error_codes::NO_BACKEND
        );
        let (backend, fixture) = fixture("stub");
        let _registration = service.register_backend(backend).unwrap();
        let created = service
            .spawn(&owner, spawn_request(Some("main")), &token)
            .await
            .unwrap();
        let empty = service
            .spawn(&owner, spawn_request(Some("")), &token)
            .await
            .unwrap_err();
        assert_eq!(empty.name, "Error");
        assert_eq!(empty.message, "PTY session name must be non-empty");
        assert_eq!(
            service
                .spawn(&owner, spawn_request(Some("main")), &token)
                .await
                .unwrap_err()
                .message,
            "PTY session name \"main\" already exists for this owner"
        );

        let send = || SendRequest {
            text: "echo hi".into(),
            submit: true,
            cancellation: token.clone(),
        };
        let operation = service
            .start_send(&owner, created.session.id, send())
            .unwrap();
        assert_eq!(
            service
                .start_send(&owner, created.session.id, send())
                .err()
                .expect("active send is rejected")
                .code,
            error_codes::SEND_ACTIVE
        );
        assert_eq!(
            operation.read_output(),
            SendRead {
                delta: "delta".into(),
                truncated: false,
            }
        );
        assert!(operation.cancel());
        operation.done().await.unwrap();
        tokio::task::yield_now().await;
        let next = service
            .start_send(&owner, created.session.id, send())
            .unwrap();
        next.cancel();
        next.done().await.unwrap();

        fixture.reject_send.store(true, Ordering::Release);
        let failed = service
            .start_send(&owner, created.session.id, send())
            .unwrap();
        assert_eq!(failed.done().await.unwrap_err().message, "send failed");
        fixture.reject_send.store(false, Ordering::Release);
        let recovered = service
            .start_send(&owner, created.session.id, send())
            .unwrap();
        recovered.cancel();
        recovered.done().await.unwrap();
    }

    #[tokio::test]
    async fn joins_running_close_refuses_sends_and_allows_retry_after_failure() {
        let service = TerminalService::default();
        let (backend, fixture) = fixture("stub");
        let _registration = service.register_backend(backend).unwrap();
        let owner = owner();
        service.register_owner(owner.clone()).unwrap();
        let token = CancellationToken::new();
        let created = service
            .spawn(&owner, spawn_request(None), &token)
            .await
            .unwrap();

        let gate = Arc::new(Notify::new());
        *fixture.close_gate.lock().expect("fixture gate") = Some(gate.clone());
        let first = tokio::spawn({
            let service = service.clone();
            let owner = owner.clone();
            let id = created.session.id;
            async move { service.kill(&owner, id, "first close").await }
        });
        tokio::task::yield_now().await;
        assert_eq!(
            service
                .start_send(
                    &owner,
                    created.session.id,
                    SendRequest {
                        text: String::new(),
                        submit: false,
                        cancellation: token.clone(),
                    },
                )
                .err()
                .expect("send during close is rejected")
                .code,
            error_codes::SESSION_CLOSING
        );
        let second = tokio::spawn({
            let service = service.clone();
            let owner = owner.clone();
            let id = created.session.id;
            async move { service.kill(&owner, id, "second close").await }
        });
        tokio::task::yield_now().await;
        gate.notify_one();
        assert!(first.await.unwrap().unwrap());
        assert!(!second.await.unwrap().unwrap());
        assert_eq!(
            service
                .read(&owner, created.session.id, ReadRequest::default())
                .unwrap_err()
                .code,
            error_codes::NO_SESSION
        );
        assert_eq!(
            fixture.closed.lock().expect("fixture close").as_slice(),
            ["first close"]
        );
        *fixture.close_gate.lock().expect("fixture gate") = None;

        let created = service
            .spawn(&owner, spawn_request(None), &token)
            .await
            .unwrap();
        fixture.reject_close.store(true, Ordering::Release);
        let error = service
            .kill(&owner, created.session.id, "failing close")
            .await
            .unwrap_err();
        assert_eq!(error.message, "close failed");
        assert_eq!(service.list(&owner).len(), 1);
        fixture.reject_close.store(false, Ordering::Release);
        assert!(
            service
                .kill(&owner, created.session.id, "retry")
                .await
                .unwrap()
        );
        assert_eq!(
            fixture.closed.lock().expect("fixture close").as_slice(),
            ["first close", "failing close", "retry"]
        );
    }

    #[tokio::test]
    async fn owner_disposal_aborts_and_awaits_unpublished_setup_then_rolls_back() {
        let service = TerminalService::default();
        let started = Arc::new(Notify::new());
        let release = Arc::new(Notify::new());
        let fixture = Arc::new(Fixture::default());
        let signal_slot = Arc::new(Mutex::new(None));
        struct Slow {
            started: Arc<Notify>,
            release: Arc<Notify>,
            fixture: Arc<Fixture>,
            signal_slot: Arc<Mutex<Option<TerminalAbortSignal>>>,
        }
        #[async_trait]
        impl Backend for Slow {
            fn kind(&self) -> &str {
                "slow"
            }

            async fn spawn(
                &self,
                spec: SpawnSpec,
                _: &CancellationToken,
            ) -> Result<Arc<dyn BackendSession>, Error> {
                *self.signal_slot.lock().expect("slow signal") = Some(spec.signal);
                self.started.notify_one();
                self.release.notified().await;
                Ok(self.fixture.clone())
            }
        }
        let _registration = service
            .register_backend(Arc::new(Slow {
                started: started.clone(),
                release: release.clone(),
                fixture: fixture.clone(),
                signal_slot: signal_slot.clone(),
            }))
            .unwrap();
        let owner = owner();
        service.register_owner(owner.clone()).unwrap();
        let token = CancellationToken::new();
        let pending = tokio::spawn({
            let service = service.clone();
            let owner = owner.clone();
            let token = token.clone();
            async move {
                service
                    .spawn(
                        &owner,
                        SpawnRequest {
                            backend: "slow".into(),
                            name: Some("main".into()),
                            cwd: None,
                        },
                        &token,
                    )
                    .await
            }
        });
        started.notified().await;
        assert!(
            service
                .spawn(
                    &owner,
                    SpawnRequest {
                        backend: "slow".into(),
                        name: Some("main".into()),
                        cwd: None,
                    },
                    &token,
                )
                .await
                .unwrap_err()
                .message
                .contains("already being created")
        );
        let disposal = tokio::spawn({
            let service = service.clone();
            let owner = owner.clone();
            async move { service.dispose_owner(&owner).await }
        });
        tokio::task::yield_now().await;
        let signal = signal_slot
            .lock()
            .expect("slow signal")
            .clone()
            .expect("backend received a spawn signal");
        tokio::time::timeout(std::time::Duration::from_secs(1), signal.cancelled())
            .await
            .expect("owner disposal cancels unpublished setup");
        assert_eq!(
            signal.reason().expect("cancelled signal has a reason").code,
            error_codes::OWNER_NOT_LIVE
        );
        release.notify_one();
        let error = pending.await.unwrap().unwrap_err();
        assert_eq!(error.code, error_codes::OWNER_NOT_LIVE);
        disposal.await.unwrap().unwrap();
        assert_eq!(
            fixture.closed.lock().expect("fixture close").as_slice(),
            ["PTY spawn rolled back"]
        );
        assert!(!service.has_owner_activity(&owner));
    }

    #[tokio::test]
    async fn caller_cancellation_wins_and_rollback_failure_is_reported_on_disposal() {
        let service = TerminalService::default();
        let started = Arc::new(Notify::new());
        let release = Arc::new(Notify::new());
        let fixture = Arc::new(Fixture::default());
        fixture.reject_close.store(true, Ordering::Release);
        struct Slow {
            started: Arc<Notify>,
            release: Arc<Notify>,
            fixture: Arc<Fixture>,
        }
        #[async_trait]
        impl Backend for Slow {
            fn kind(&self) -> &str {
                "slow"
            }

            async fn spawn(
                &self,
                _: SpawnSpec,
                _: &CancellationToken,
            ) -> Result<Arc<dyn BackendSession>, Error> {
                self.started.notify_one();
                self.release.notified().await;
                Ok(self.fixture.clone())
            }
        }
        let _registration = service
            .register_backend(Arc::new(Slow {
                started,
                release: release.clone(),
                fixture: fixture.clone(),
            }))
            .unwrap();
        let owner = owner();
        service.register_owner(owner.clone()).unwrap();
        let caller = CancellationToken::new();
        let pending = tokio::spawn({
            let service = service.clone();
            let owner = owner.clone();
            let caller = caller.clone();
            async move {
                service
                    .spawn(
                        &owner,
                        SpawnRequest {
                            backend: "slow".into(),
                            name: None,
                            cwd: None,
                        },
                        &caller,
                    )
                    .await
            }
        });
        tokio::task::yield_now().await;
        caller.cancel();
        release.notify_one();
        let error = pending.await.unwrap().unwrap_err();
        assert_eq!(error.name, "AbortError");
        assert_eq!(error.code, error_codes::ABORTED);
        assert!(service.has_owner_activity(&owner));
        let disposal = service.dispose().await.unwrap_err();
        assert_eq!(disposal.message, "failed to clean up PTY lifecycle");
        assert!(!service.has_owner_activity(&owner));
        assert_eq!(
            fixture.closed.lock().expect("fixture close").as_slice(),
            ["PTY spawn rolled back"]
        );
    }

    #[tokio::test]
    async fn backend_cleanup_error_shape_and_disposal_close_aggregation() {
        let service = TerminalService::default();
        let (backend, fixture) = fixture("stub");
        let _registration = service.register_backend(backend).unwrap();
        let owner = owner();
        service.register_owner(owner.clone()).unwrap();
        let token = CancellationToken::new();
        service
            .spawn(&owner, spawn_request(None), &token)
            .await
            .unwrap();

        let cleanup = TerminalError::backend_cleanup(
            TerminalError::plain("setup failed"),
            TerminalError::plain("backend cleanup failed"),
        );
        assert_eq!(cleanup.name, "TerminalBackendCleanupError");
        assert_eq!(cleanup.code, error_codes::CLEANUP_FAILED);
        assert_eq!(cleanup.errors().len(), 2);
        assert_eq!(
            cleanup.cleanup_error().unwrap().message,
            "backend cleanup failed"
        );

        fixture.reject_close.store(true, Ordering::Release);
        let error = service.dispose().await.unwrap_err();
        assert_eq!(error.name, "AggregateError");
        assert_eq!(error.message, "failed to clean up PTY lifecycle");
        assert!(service.list_backends().is_empty());
        assert_eq!(
            service
                .spawn(&owner, spawn_request(None), &token)
                .await
                .unwrap_err()
                .code,
            error_codes::SERVICE_DISPOSING
        );
    }

    #[tokio::test]
    async fn backend_cleanup_failures_retain_activity_without_reserving_the_name() {
        struct CleanupFailing {
            spawns: AtomicUsize,
        }
        #[async_trait]
        impl Backend for CleanupFailing {
            fn kind(&self) -> &str {
                "cleanup-failing"
            }

            async fn spawn(
                &self,
                _: SpawnSpec,
                _: &CancellationToken,
            ) -> Result<Arc<dyn BackendSession>, Error> {
                self.spawns.fetch_add(1, Ordering::Relaxed);
                Err(TerminalBackendCleanupError::new(
                    TerminalError::plain("startup failed"),
                    TerminalError::plain("backend cleanup failed"),
                )
                .into())
            }
        }

        let service = TerminalService::default();
        let backend = Arc::new(CleanupFailing {
            spawns: AtomicUsize::new(0),
        });
        let spawn_count = backend.spawns.load(Ordering::Relaxed);
        assert_eq!(spawn_count, 0);
        let _registration = service.register_backend(backend.clone()).unwrap();
        let owner = owner();
        service.register_owner(owner.clone()).unwrap();
        let token = CancellationToken::new();
        let request = || SpawnRequest {
            backend: "cleanup-failing".into(),
            name: Some("reused".into()),
            cwd: None,
        };

        let first = service.spawn(&owner, request(), &token).await.unwrap_err();
        assert_eq!(first.name, "TerminalBackendCleanupError");
        assert_eq!(first.code, error_codes::CLEANUP_FAILED);
        assert!(service.has_owner_activity(&owner));
        let second = service.spawn(&owner, request(), &token).await.unwrap_err();
        assert_eq!(second.code, error_codes::CLEANUP_FAILED);
        assert_eq!(backend.spawns.load(Ordering::Relaxed), 2);

        let disposal = service.dispose().await.unwrap_err();
        assert_eq!(disposal.message, "failed to clean up PTY lifecycle");
        let rollback = &disposal.errors()[0];
        assert_eq!(
            rollback.message,
            "failed to roll back unpublished PTY setup"
        );
        assert_eq!(rollback.errors().len(), 2);
        assert!(
            rollback
                .errors()
                .iter()
                .all(|error| error.message == "backend cleanup failed")
        );
        assert!(!service.has_owner_activity(&owner));
    }

    #[test]
    fn source_wire_names_and_session_id_format_are_preserved() {
        use dsh_prelude::serde_json::{json, to_value};

        let id = terminal_session_id("pty-7").unwrap();
        assert_eq!(id.to_string(), "pty-7");
        assert_eq!(to_value(id).unwrap(), json!("pty-7"));
        assert_eq!(
            to_value(WaitReason::StdinRead).unwrap(),
            json!("stdin_read")
        );
        assert_eq!(to_value(Signal::Tstp).unwrap(), json!("SIGTSTP"));
        assert_eq!(
            to_value(Status::Running).unwrap(),
            json!({"kind":"running"})
        );
        assert_eq!(
            to_value(Status::Exited {
                exit_code: None,
                signal: Some("SIGTERM".into()),
            })
            .unwrap(),
            json!({"kind":"exited","exitCode":null,"signal":"SIGTERM"})
        );
        assert_eq!(
            to_value(TerminalSignalResult::delivered(42)).unwrap(),
            json!({"delivered":true,"targetPgid":42})
        );

        let snapshot = SessionSnapshot {
            id,
            name: Some("main".into()),
            backend: "stub".into(),
            pid: None,
            status: Status::Running,
        };
        assert_eq!(
            to_value(snapshot.clone()).unwrap(),
            json!({
                "sessionId":"pty-7",
                "name":"main",
                "type":"stub",
                "status":{"kind":"running"},
            })
        );
        assert_eq!(
            to_value(SpawnResult {
                session: snapshot,
                motd: "ready".into(),
            })
            .unwrap(),
            json!({
                "sessionId":"pty-7",
                "name":"main",
                "type":"stub",
                "status":{"kind":"running"},
                "motd":"ready",
            })
        );

        let cleanup = TerminalBackendCleanupError::new(
            TerminalError::plain("setup failed"),
            TerminalError::plain("cleanup failed"),
        );
        assert_eq!(cleanup.spawn_error().message, "setup failed");
        assert_eq!(cleanup.cleanup_error().message, "cleanup failed");
        let error: TerminalError = cleanup.into();
        assert_eq!(error.name, "TerminalBackendCleanupError");
    }
}
