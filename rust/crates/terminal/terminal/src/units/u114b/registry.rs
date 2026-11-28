use super::*;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Mutex, Weak},
};
use tokio::sync::{Mutex as AsyncMutex, watch};

type Error = TerminalError;
type SendOutcome = Result<SendResult, Error>;

#[derive(Default)]
struct State {
    disposing: bool,
    next_id: u64,
    owners: BTreeSet<OwnerId>,
    retired: BTreeSet<OwnerId>,
    backends: Vec<Arc<dyn Backend>>,
    pending: BTreeMap<SessionId, Arc<Pending>>,
    sessions: BTreeMap<SessionId, Arc<Session>>,
}

struct Pending {
    id: SessionId,
    owner: OwnerId,
    name: Option<String>,
    cancellation: CancellationToken,
    done: CancellationToken,
    failure: Mutex<Option<Error>>,
}

struct Reservation {
    state: Arc<Mutex<State>>,
    pending: Arc<Pending>,
}

impl Drop for Reservation {
    fn drop(&mut self) {
        self.state
            .lock()
            .expect("terminal registry")
            .pending
            .remove(&self.pending.id);
        self.pending.done.cancel();
    }
}

struct Session {
    pending: Arc<Pending>,
    backend: String,
    session: Arc<dyn BackendSession>,
    operation: Mutex<Operation>,
    close_lock: AsyncMutex<()>,
}

#[derive(Default)]
struct Operation {
    active: Option<Arc<TrackedSend>>,
    closing: bool,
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
            .unwrap_or_else(|| Err(Error::new("CLEANUP_FAILED", "terminal send did not settle")))
    }
    fn read_output(&self) -> SendRead {
        self.backend.read_output()
    }
    fn cancel(&self) -> bool {
        self.backend.cancel()
    }
}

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
    pub fn register_backend(
        &self,
        backend: Arc<dyn Backend>,
    ) -> Result<BackendRegistration, Error> {
        let mut state = self.0.lock().expect("terminal registry");
        if backend.kind().is_empty()
            || state
                .backends
                .iter()
                .any(|existing| existing.kind() == backend.kind())
        {
            return Err(Error::new(
                "DUPLICATE_BACKEND",
                format!(
                    "a PTY backend named \"{}\" is already registered or invalid",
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

    pub fn list_backends(&self) -> Vec<String> {
        self.0
            .lock()
            .expect("terminal registry")
            .backends
            .iter()
            .map(|backend| backend.kind().to_owned())
            .collect()
    }

    pub fn register_owner(&self, owner: OwnerId) -> Result<(), Error> {
        let mut state = self.0.lock().expect("terminal registry");
        if state.disposing {
            return Err(disposing());
        }
        if state.retired.contains(&owner) {
            return Err(not_live(&owner));
        }
        state.owners.insert(owner);
        Ok(())
    }

    pub async fn spawn(
        &self,
        owner: &OwnerId,
        request: SpawnRequest,
        cancellation: &CancellationToken,
    ) -> Result<SpawnResult, Error> {
        if cancellation.is_cancelled() {
            return Err(aborted());
        }
        let (backend, pending) = {
            let mut state = self.0.lock().expect("terminal registry");
            if state.disposing {
                return Err(disposing());
            }
            if !state.owners.contains(owner) {
                return Err(not_live(owner));
            }
            let backend = state
                .backends
                .iter()
                .find(|backend| backend.kind() == request.backend)
                .cloned()
                .ok_or_else(|| {
                    Error::new(
                        "NO_BACKEND",
                        format!("no PTY backend registered for \"{}\"", request.backend),
                    )
                })?;
            if let Some(name) = &request.name
                && (name.is_empty()
                    || state
                        .pending
                        .values()
                        .chain(state.sessions.values().map(|session| &session.pending))
                        .any(|record| &record.owner == owner && record.name.as_ref() == Some(name)))
            {
                return Err(Error::new(
                    "DUPLICATE_NAME",
                    format!("PTY session name \"{name}\" is not available"),
                ));
            }
            state.next_id += 1;
            let pending = Arc::new(Pending {
                id: SessionId(state.next_id),
                owner: owner.clone(),
                name: request.name.clone(),
                cancellation: cancellation.child_token(),
                done: CancellationToken::new(),
                failure: Mutex::new(None),
            });
            state.pending.insert(pending.id, pending.clone());
            (backend, pending)
        };
        let cancel_abandoned = pending.cancellation.clone().drop_guard();
        let reservation = Reservation {
            state: self.0.clone(),
            pending: pending.clone(),
        };
        let result = tokio::spawn(async move {
            let spec = SpawnSpec {
                id: pending.id,
                owner: pending.owner.clone(),
                request,
            };
            let backend_kind = spec.request.backend.clone();
            let session = backend.spawn(spec, &pending.cancellation).await?;
            let record = Arc::new(Session {
                session,
                pending: pending.clone(),
                backend: backend_kind,
                operation: Mutex::new(Operation::default()),
                close_lock: AsyncMutex::new(()),
            });
            let result = {
                let mut state = reservation.state.lock().expect("terminal registry");
                if state.disposing {
                    Err(disposing())
                } else if !state.owners.contains(&pending.owner) {
                    Err(not_live(&pending.owner))
                } else if pending.cancellation.is_cancelled() {
                    Err(aborted())
                } else {
                    let output = SpawnResult {
                        session: record.snapshot(),
                        motd: record.session.motd().to_owned(),
                    };
                    state.sessions.insert(pending.id, record.clone());
                    Ok(output)
                }
            };
            if result.is_err()
                && let Err(error) = record.session.close("PTY spawn rolled back").await
            {
                *pending.failure.lock().expect("terminal rollback failure") = Some(error.clone());
                return Err(error);
            }
            result
        })
        .await
        .map_err(|error| Error::new("CLEANUP_FAILED", error.to_string()))?;
        cancel_abandoned.disarm();
        result
    }

    pub fn has_owner_activity(&self, owner: &OwnerId) -> bool {
        let state = self.0.lock().expect("terminal registry");
        state
            .pending
            .values()
            .chain(state.sessions.values().map(|session| &session.pending))
            .any(|record| &record.owner == owner)
    }

    pub fn list(&self, owner: &OwnerId) -> Vec<SessionSnapshot> {
        self.0
            .lock()
            .expect("terminal registry")
            .sessions
            .values()
            .filter(|session| &session.pending.owner == owner)
            .cloned()
            .collect::<Vec<_>>()
            .iter()
            .map(|session| session.snapshot())
            .collect()
    }

    fn owned(&self, owner: &OwnerId, id: SessionId) -> Result<Arc<Session>, Error> {
        let state = self.0.lock().expect("terminal registry");
        let session = state
            .sessions
            .get(&id)
            .ok_or_else(|| Error::new("NO_SESSION", format!("PTY session {id} does not exist")))?;
        if &session.pending.owner != owner {
            return Err(Error::new(
                "FOREIGN_SESSION",
                format!("PTY session {id} belongs to another owner"),
            ));
        }
        Ok(session.clone())
    }

    pub fn start_send(
        &self,
        owner: &OwnerId,
        id: SessionId,
        request: SendRequest,
    ) -> Result<Arc<dyn SendOperation>, Error> {
        let session = self.owned(owner, id)?;
        let mut operation = session.operation.lock().expect("terminal send");
        if operation.closing || operation.closed {
            return Err(Error::new(
                "SESSION_CLOSING",
                format!("PTY session {id} is closing"),
            ));
        }
        if operation.active.is_some() {
            return Err(Error::new(
                "SEND_ACTIVE",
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
        drop(operation);
        tokio::spawn(async move {
            let result = backend.done().await;
            let mut operation = session.operation.lock().expect("terminal send");
            operation.active = None;
            settled.send_replace(Some(result));
        });
        Ok(tracked)
    }

    pub fn read(
        &self,
        owner: &OwnerId,
        id: SessionId,
        request: ReadRequest,
    ) -> Result<ReadResult, Error> {
        Ok(self.owned(owner, id)?.session.read(request))
    }

    pub async fn signal(
        &self,
        owner: &OwnerId,
        id: SessionId,
        signal: Signal,
    ) -> Result<u32, Error> {
        self.owned(owner, id)?.session.signal(signal).await
    }

    pub async fn kill(&self, owner: &OwnerId, id: SessionId, reason: &str) -> Result<bool, Error> {
        self.close(self.owned(owner, id)?, reason).await
    }

    async fn close(&self, session: Arc<Session>, reason: &str) -> Result<bool, Error> {
        let _close = session.close_lock.lock().await;
        let active = {
            let mut operation = session.operation.lock().expect("terminal send");
            if operation.closed {
                return Ok(false);
            }
            operation.closing = true;
            operation.active.clone()
        };
        if let Some(active) = &active {
            active.cancel();
        }
        let result = session.session.close(reason).await;
        if result.is_ok()
            && let Some(active) = active
        {
            let _ = active.done().await;
        }
        let mut operation = session.operation.lock().expect("terminal send");
        operation.closing = false;
        if result.is_ok() {
            operation.closed = true;
            self.0
                .lock()
                .expect("terminal registry")
                .sessions
                .remove(&session.pending.id);
        }
        result.map(|_| true)
    }

    pub async fn dispose_owner(&self, owner: &OwnerId) -> Result<(), Error> {
        {
            let mut state = self.0.lock().expect("terminal registry");
            state.owners.remove(owner);
            state.retired.insert(owner.clone());
        }
        self.cleanup(Some(owner), "PTY owner disposed").await
    }

    pub async fn dispose(&self) -> Result<(), Error> {
        self.0.lock().expect("terminal registry").disposing = true;
        self.cleanup(None, "PTY service disposed").await
    }

    async fn cleanup(&self, owner: Option<&OwnerId>, reason: &str) -> Result<(), Error> {
        let (pending, sessions) = {
            let state = self.0.lock().expect("terminal registry");
            let owned = |record: &Pending| owner.is_none_or(|owner| owner == &record.owner);
            (
                state
                    .pending
                    .values()
                    .filter(|record| owned(record))
                    .cloned()
                    .collect::<Vec<_>>(),
                state
                    .sessions
                    .values()
                    .filter(|session| owned(&session.pending))
                    .cloned()
                    .collect::<Vec<_>>(),
            )
        };
        for spawn in &pending {
            spawn.cancellation.cancel();
        }
        let mut failure = None;
        for session in sessions {
            if let Err(error) = self.close(session, reason).await {
                failure.get_or_insert(error);
            }
        }
        for spawn in pending {
            spawn.done.cancelled().await;
            if let Some(error) = spawn
                .failure
                .lock()
                .expect("terminal rollback failure")
                .clone()
            {
                failure.get_or_insert(error);
            }
        }
        failure.map_or(Ok(()), Err)
    }
}

fn disposing() -> Error {
    Error::new("SERVICE_DISPOSING", "PTY service is disposing")
}
fn not_live(owner: &OwnerId) -> Error {
    Error::new(
        "OWNER_NOT_LIVE",
        format!("agent \"{}\" is not the registered PTY owner", owner.0),
    )
}
fn aborted() -> Error {
    Error::new("ABORTED", "tool call aborted")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};

    #[derive(Default)]
    struct Fixture {
        started: CancellationToken,
        closed: AtomicBool,
    }
    struct BackendFixture(Arc<Fixture>);
    #[async_trait]
    impl Backend for BackendFixture {
        fn kind(&self) -> &str {
            "fixture"
        }
        async fn spawn(
            &self,
            spec: SpawnSpec,
            token: &CancellationToken,
        ) -> Result<Arc<dyn BackendSession>, Error> {
            if spec.request.name.as_deref() == Some("pending") {
                self.0.started.cancel();
                token.cancelled().await;
            }
            Ok(self.0.clone())
        }
    }
    #[async_trait]
    impl BackendSession for Fixture {
        fn motd(&self) -> &str {
            "ready"
        }
        fn pid(&self) -> Option<u32> {
            None
        }
        fn start_send(&self, _: SendRequest) -> Result<Arc<dyn SendOperation>, Error> {
            Ok(Arc::new(Blocking(CancellationToken::new())))
        }
        fn read(&self, _: ReadRequest) -> ReadResult {
            ReadResult::default()
        }
        async fn signal(&self, _: Signal) -> Result<u32, Error> {
            Ok(42)
        }
        fn status(&self) -> Status {
            Status::Running
        }
        async fn close(&self, _: &str) -> Result<(), Error> {
            self.closed.store(true, Ordering::Release);
            Ok(())
        }
    }
    struct Blocking(CancellationToken);
    #[async_trait]
    impl SendOperation for Blocking {
        async fn done(&self) -> SendOutcome {
            self.0.cancelled().await;
            Ok(SendResult {
                viewport: String::new(),
                truncated: false,
                wait_reason: WaitReason::InferredIdle,
                session_status: Status::Running,
            })
        }
        fn read_output(&self) -> SendRead {
            SendRead::default()
        }
        fn cancel(&self) -> bool {
            self.0.cancel();
            true
        }
    }

    #[tokio::test]
    async fn owns_sessions_and_awaits_spawn_rollback_and_send_close() {
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            let service = TerminalService::default();
            let fixture = Arc::new(Fixture::default());
            let registration = service
                .register_backend(Arc::new(BackendFixture(fixture.clone())))
                .ok()
                .unwrap();
            let owner = OwnerId("agent".into());
            let foreign = OwnerId("foreign".into());
            service.register_owner(owner.clone()).unwrap();
            assert!(service.list(&owner).is_empty());
            let token = CancellationToken::new();
            let spawn = |name| SpawnRequest {
                backend: "fixture".into(),
                cwd: None,
                name: Some(String::from(name)),
            };
            let result = service.spawn(&owner, spawn("one"), &token).await.unwrap();
            assert_eq!(result.motd, "ready");
            let id = result.session.id;
            assert_eq!(
                service
                    .read(&foreign, id, ReadRequest::default())
                    .err()
                    .unwrap()
                    .code,
                "FOREIGN_SESSION"
            );
            let send = || SendRequest {
                text: "test".into(),
                submit: true,
                cancellation: token.clone(),
            };
            let operation = service.start_send(&owner, id, send()).unwrap();
            assert_eq!(
                service.start_send(&owner, id, send()).err().unwrap().code,
                "SEND_ACTIVE"
            );
            assert!(service.kill(&owner, id, "test").await.unwrap());
            assert!(operation.done().await.is_ok());
            fixture.closed.store(false, Ordering::Release);
            let (spawn, ()) =
                tokio::join!(service.spawn(&owner, spawn("pending"), &token), async {
                    fixture.started.cancelled().await;
                    assert!(service.has_owner_activity(&owner));
                    assert!(service.list(&owner).is_empty());
                    service.dispose_owner(&owner).await.unwrap();
                });
            assert_eq!(spawn.err().unwrap().code, "OWNER_NOT_LIVE");
            assert!(fixture.closed.load(Ordering::Acquire));
            assert!(!service.has_owner_activity(&owner));
            drop(registration);
            assert!(service.list_backends().is_empty());
        })
        .await
        .unwrap();
    }
}
