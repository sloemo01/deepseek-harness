//! Host-read caches, native-open gestures, and route-level service behavior.
//! `HostTransport` is the narrow cross-lane replacement for browser `fetch`;
//! `HostServices` is the narrow replacement for Session/workspace desktop services.

use std::{
    collections::HashMap,
    sync::{Arc, RwLock},
};

use dsh_prelude::{async_trait, serde_json::Value, tokio::sync::Notify};

use super::{
    diff::ChangesDiffState,
    wire::{
        self, CHANGED_FILES_ROUTE, CHANGES_DIFF_ROUTE, CHANGES_OPEN_ROUTE, ChangesDiff,
        ChangesSummary, PRESENT_HOST_ROUTE, PRESENT_OPEN_ROUTE, PresentedAction, PresentedHost,
        changes_diff_from_json, changes_summary_from_json, presented_file_from_json,
        presented_host_from_json,
    },
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostResponse {
    pub status: u16,
    pub body: Vec<u8>,
}

impl HostResponse {
    pub fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }

    pub fn json(&self) -> Option<Value> {
        dsh_prelude::serde_json::from_slice(&self.body).ok()
    }
}

#[derive(Debug)]
pub struct TransportError(pub String);

impl std::fmt::Display for TransportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for TransportError {}

/// Browser-relative authenticated GET/POST seam. Relative URLs are exactly the
/// strings minted by `wire.rs`; the adapter owns deployment prefix and authentication.
#[async_trait]
pub trait HostTransport: Send + Sync {
    async fn get(&self, url: &str) -> Result<HostResponse, TransportError>;
    async fn post(&self, url: &str) -> Result<HostResponse, TransportError>;
}

struct StoreInner<T> {
    states: HashMap<String, T>,
    generation: u64,
    disposed: bool,
    listeners: Vec<Arc<dyn Fn() + Send + Sync>>,
}

pub struct ReadStore<T> {
    transport: Arc<dyn HostTransport>,
    inner: Arc<RwLock<StoreInner<T>>>,
}

impl<T> Clone for ReadStore<T> {
    fn clone(&self) -> Self {
        Self {
            transport: self.transport.clone(),
            inner: self.inner.clone(),
        }
    }
}

impl<T: Clone + Send + Sync + 'static> ReadStore<T> {
    fn new(transport: Arc<dyn HostTransport>) -> Self {
        Self {
            transport,
            inner: Arc::new(RwLock::new(StoreInner {
                states: HashMap::new(),
                generation: 0,
                disposed: false,
                listeners: Vec::new(),
            })),
        }
    }

    pub fn snapshot(&self) -> HashMap<String, T> {
        self.inner.read().expect("store lock").states.clone()
    }

    pub fn get(&self, url: &str) -> Option<T> {
        self.inner
            .read()
            .expect("store lock")
            .states
            .get(url)
            .cloned()
    }

    pub fn subscribe(&self, listener: Arc<dyn Fn() + Send + Sync>) {
        self.inner
            .write()
            .expect("store lock")
            .listeners
            .push(listener);
    }

    fn publish(&self, generation: u64, url: String, state: T) {
        let listeners = {
            let mut inner = self.inner.write().expect("store lock");
            if inner.disposed || inner.generation != generation {
                return;
            }
            inner.states.insert(url, state);
            inner.listeners.clone()
        };
        for listener in listeners {
            listener();
        }
    }

    pub fn reset(&self) {
        let mut inner = self.inner.write().expect("store lock");
        inner.generation = inner.generation.wrapping_add(1);
        inner.states.clear();
    }

    pub fn dispose(&self) {
        let mut inner = self.inner.write().expect("store lock");
        inner.disposed = true;
        inner.generation = inner.generation.wrapping_add(1);
    }

    fn begin(&self, url: &str, loading: T, retry: bool) -> Option<(u64, bool)> {
        let mut inner = self.inner.write().expect("store lock");
        if inner.disposed {
            return None;
        }
        if inner.states.contains_key(url) && !retry {
            return None;
        }
        inner.states.insert(url.to_owned(), loading);
        Some((inner.generation, true))
    }
}

#[derive(Clone)]
pub struct ChangesSummaryStore {
    store: ReadStore<SummaryState>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum SummaryState {
    Summary(ChangesSummary),
    Missing,
    Loading,
}

impl ChangesSummaryStore {
    pub fn new(transport: Arc<dyn HostTransport>) -> Self {
        Self {
            store: ReadStore::new(transport),
        }
    }

    pub fn snapshot(&self) -> HashMap<String, SummaryState> {
        self.store.snapshot()
    }

    pub fn get(&self, session_id: &str, seq: i64) -> Option<SummaryState> {
        self.store.get(&wire::changes_summary_url(session_id, seq))
    }

    /// Read once. Even failures decode to `missing` and are retained until reset,
    /// matching the oracle's non-retryable summary policy.
    pub async fn load(&self, session_id: &str, seq: i64) {
        let url = wire::changes_summary_url(session_id, seq);
        let retry = matches!(self.store.get(&url), None);
        let Some((generation, _)) = self.store.begin(&url, SummaryState::Loading, retry) else {
            return;
        };
        let next = match self.store.transport.get(&url).await {
            Ok(response) if response.ok() => response
                .json()
                .and_then(|value| changes_summary_from_json(&value))
                .map_or(SummaryState::Missing, SummaryState::Summary),
            _ => SummaryState::Missing,
        };
        self.store.publish(generation, url, next);
    }

    pub fn reset(&self) {
        self.store.reset();
    }

    pub fn dispose(&self) {
        self.store.dispose();
    }
}

#[derive(Clone)]
pub struct ChangesDiffStore {
    store: ReadStore<ChangesDiffState>,
}

impl ChangesDiffStore {
    pub fn new(transport: Arc<dyn HostTransport>) -> Self {
        Self {
            store: ReadStore::new(transport),
        }
    }

    pub fn snapshot(&self) -> HashMap<String, ChangesDiffState> {
        self.store.snapshot()
    }

    pub fn get(&self, session_id: &str, seq: i64, index: i64) -> Option<ChangesDiffState> {
        self.store
            .get(&wire::changes_diff_url(session_id, seq, index))
    }

    /// Read once; only the published error state is retryable.
    pub async fn load(&self, session_id: &str, seq: i64, index: i64) {
        let url = wire::changes_diff_url(session_id, seq, index);
        let retry = matches!(self.store.get(&url), Some(ChangesDiffState::Error) | None);
        let Some((generation, _)) = self.store.begin(&url, ChangesDiffState::Loading, retry) else {
            return;
        };
        let next = match self.store.transport.get(&url).await {
            Ok(response) if response.status == 404 => ChangesDiffState::Missing,
            Ok(response) if response.ok() => response
                .json()
                .and_then(|value| changes_diff_from_json(&value))
                .map_or(ChangesDiffState::Error, ChangesDiffState::Diff),
            _ => ChangesDiffState::Error,
        };
        self.store.publish(generation, url, next);
    }

    pub fn reset(&self) {
        self.store.reset();
    }

    pub fn dispose(&self) {
        self.store.dispose();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PresentedOpenFailure {
    OpenError,
    RevealError,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PresentedOpenOutcome {
    Opened,
    Revealed,
    Failed(PresentedOpenFailure),
    Skipped,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PresentedOpenPhase {
    Opening,
    Revealing,
    Error,
    RevealError,
    NativeUnavailable,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PresentedHostState {
    Unknown,
    Error,
    Host(PresentedHost),
}

struct OpenInner {
    states: HashMap<String, PresentedOpenPhase>,
    host: PresentedHostState,
    generation: u64,
    host_loading: bool,
    disposed: bool,
    host_notify: Arc<Notify>,
}

#[derive(Clone)]
pub struct PresentedOpenController {
    transport: Arc<dyn HostTransport>,
    inner: Arc<RwLock<OpenInner>>,
}

impl PresentedOpenController {
    pub fn new(transport: Arc<dyn HostTransport>) -> Self {
        Self {
            transport,
            inner: Arc::new(RwLock::new(OpenInner {
                states: HashMap::new(),
                host: PresentedHostState::Unknown,
                generation: 0,
                host_loading: false,
                disposed: false,
                host_notify: Arc::new(Notify::new()),
            })),
        }
    }

    pub fn phases(&self) -> HashMap<String, PresentedOpenPhase> {
        self.inner.read().expect("open lock").states.clone()
    }

    pub fn host(&self) -> PresentedHostState {
        self.inner.read().expect("open lock").host.clone()
    }

    pub async fn open(
        &self,
        session_id: &str,
        seq: i64,
        index: i64,
        action: PresentedAction,
        application: Option<&str>,
    ) -> PresentedOpenOutcome {
        self.open_url(
            wire::presented_file_url(session_id, seq, index),
            action,
            application,
        )
        .await
    }

    pub async fn open_changed(
        &self,
        session_id: &str,
        seq: i64,
        index: i64,
        action: PresentedAction,
        application: Option<&str>,
    ) -> PresentedOpenOutcome {
        self.open_url(
            wire::changed_file_url(session_id, seq, index),
            action,
            application,
        )
        .await
    }

    async fn open_url(
        &self,
        url: String,
        action: PresentedAction,
        application: Option<&str>,
    ) -> PresentedOpenOutcome {
        {
            let mut inner = self.inner.write().expect("open lock");
            if inner.disposed
                || matches!(
                    inner.states.get(&url),
                    Some(PresentedOpenPhase::Opening | PresentedOpenPhase::Revealing)
                )
            {
                return PresentedOpenOutcome::Skipped;
            }
            inner.states.insert(
                url.clone(),
                if action == PresentedAction::Open {
                    PresentedOpenPhase::Opening
                } else {
                    PresentedOpenPhase::Revealing
                },
            );
        }
        let target = if action == PresentedAction::Reveal {
            format!("{url}&action=reveal")
        } else if let Some(application) = application {
            format!("{url}&application={}", application_escape(application))
        } else {
            url.clone()
        };
        let phase = match self.transport.post(&target).await {
            Ok(response) if response.ok() => None,
            Ok(response) if response.status == 422 => Some(PresentedOpenPhase::NativeUnavailable),
            _ => Some(if action == PresentedAction::Open {
                PresentedOpenPhase::Error
            } else {
                PresentedOpenPhase::RevealError
            }),
        };
        let disposed = {
            let mut inner = self.inner.write().expect("open lock");
            if !inner.disposed {
                if let Some(phase) = phase {
                    inner.states.insert(url, phase);
                } else {
                    inner.states.remove(&url);
                }
            }
            inner.disposed
        };
        if disposed {
            PresentedOpenOutcome::Skipped
        } else if phase.is_none() {
            if action == PresentedAction::Open {
                PresentedOpenOutcome::Opened
            } else {
                PresentedOpenOutcome::Revealed
            }
        } else {
            PresentedOpenOutcome::Failed(if action == PresentedAction::Reveal {
                PresentedOpenFailure::RevealError
            } else {
                PresentedOpenFailure::OpenError
            })
        }
    }

    /// Coalesce concurrent host metadata reads and retry failures on a later call.
    pub async fn load_host(&self) {
        let (generation, notify, leader) = {
            let mut inner = self.inner.write().expect("open lock");
            if inner.disposed {
                return;
            }
            if inner.host_loading {
                (inner.generation, inner.host_notify.clone(), false)
            } else {
                inner.host_loading = true;
                inner.host = PresentedHostState::Unknown;
                (inner.generation, inner.host_notify.clone(), true)
            }
        };
        if !leader {
            notify.notified().await;
            return;
        }
        let next = match self.transport.get(PRESENT_HOST_ROUTE).await {
            Ok(response) if response.ok() => response
                .json()
                .and_then(|value| presented_host_from_json(&value))
                .map_or(PresentedHostState::Error, PresentedHostState::Host),
            _ => PresentedHostState::Error,
        };
        let notify = {
            let mut inner = self.inner.write().expect("open lock");
            if !inner.disposed && inner.generation == generation {
                inner.host = next;
            }
            inner.host_loading = false;
            inner.host_notify.clone()
        };
        notify.notify_waiters();
    }

    pub fn reset_host(&self) {
        let was_loading = {
            let mut inner = self.inner.write().expect("open lock");
            let was_loading = inner.host_loading;
            inner.generation = inner.generation.wrapping_add(1);
            inner.host = PresentedHostState::Unknown;
            inner.host_notify = Arc::new(Notify::new());
            inner.host_loading = false;
            was_loading
        };
        // The browser controller immediately re-requested when a reset interrupted loading.
        // Rust callers observe the same public state and can restart the read from their shell;
        // no hidden task is spawned here because GPUI owns task lifetime.
        let _ = was_loading;
    }

    pub fn dispose(&self) {
        self.inner.write().expect("open lock").disposed = true;
    }
}

fn application_escape(value: &str) -> String {
    let mut out = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(byte as char);
        } else if byte == b' ' {
            out.push('+');
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Host-side service seam used by the route handlers. Every method mirrors the
/// TypeScript Context services named in comments at each use site.
#[async_trait]
pub trait HostServices: Send + Sync {
    fn workspace_desktop(&self) -> PresentedHost;
    async fn read_event(&self, session_id: &str, seq: i64) -> Result<Value, u16>;
    async fn presented_stat(&self, session_id: &str, path: &str) -> Result<String, u16>;
    async fn changed_stat(&self, session_id: &str, root: &str, path: &str) -> Result<String, u16>;
    fn changes_summary(&self, session_id: &str, seq: i64) -> Option<ChangesSummary>;
    async fn changes_diff(
        &self,
        session_id: &str,
        seq: i64,
        index: i64,
    ) -> Result<Option<ChangesDiff>, u16>;
    async fn verify_host_path(&self, path: &str) -> bool;
    async fn applications(&self, path: &str) -> Result<Value, u16>;
    async fn open_path(
        &self,
        path: &str,
        action: PresentedAction,
        application: Option<String>,
    ) -> Result<(), u16>;
}

fn coordinate(value: Option<&str>) -> Option<i64> {
    let value = value?;
    (!value.is_empty()
        && value.bytes().all(|b| b.is_ascii_digit())
        && value.parse::<i64>().is_ok_and(|v| v >= 0))
    .then(|| value.parse().expect("checked integer"))
}

fn query_pairs(query: &str) -> HashMap<String, String> {
    query
        .split('&')
        .filter_map(|part| {
            let (key, value) = part.split_once('=').unwrap_or((part, ""));
            Some((percent_decode_query(key)?, percent_decode_query(value)?))
        })
        .collect()
}

fn percent_decode_query(value: &str) -> Option<String> {
    let bytes = value.as_bytes();
    let mut out = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        match bytes[at] {
            b'+' => {
                out.push(b' ');
                at += 1;
            }
            b'%' if at + 2 < bytes.len() => {
                let hex = |b: u8| match b {
                    b'0'..=b'9' => Some(b - b'0'),
                    b'a'..=b'f' => Some(b - b'a' + 10),
                    b'A'..=b'F' => Some(b - b'A' + 10),
                    _ => None,
                };
                out.push(hex(bytes[at + 1])? * 16 + hex(bytes[at + 2])?);
                at += 3;
            }
            b => {
                out.push(b);
                at += 1;
            }
        }
    }
    String::from_utf8(out).ok()
}

fn route_query(url: &str) -> (&str, HashMap<String, String>) {
    let (path, query) = url.split_once('?').unwrap_or((url, ""));
    (path, query_pairs(query))
}

fn json_response(status: u16, value: Value) -> HostResponse {
    HostResponse {
        status,
        body: dsh_prelude::serde_json::to_vec(&value).unwrap_or_else(|_| b"null".to_vec()),
    }
}

fn text_response(status: u16, text: &str) -> HostResponse {
    HostResponse {
        status,
        body: text.as_bytes().to_vec(),
    }
}

async fn open_verified<S: HostServices + ?Sized>(
    services: &S,
    method: &str,
    query: &HashMap<String, String>,
    path: String,
    action: PresentedAction,
) -> HostResponse {
    if !services.verify_host_path(&path).await {
        return text_response(422, "Path has no verified Host path.");
    }
    if method == "GET" {
        return match services.applications(&path).await {
            Ok(value) => json_response(200, value),
            Err(status) => text_response(status, "File applications unavailable."),
        };
    }
    match services
        .open_path(
            &path,
            action,
            query
                .get("application")
                .filter(|_| action == PresentedAction::Open)
                .cloned(),
        )
        .await
    {
        Ok(()) => HostResponse {
            status: 204,
            body: Vec::new(),
        },
        Err(status) => text_response(status, "File unavailable."),
    }
}

/// Dispatch one authenticated Host route. `url` may be document-relative or absolute-path
/// shaped; the route table and statuses are the oracle's externally visible contract.
pub async fn handle_route<S: HostServices + ?Sized>(
    services: &S,
    method: &str,
    url: &str,
) -> Option<HostResponse> {
    let (path, query) = route_query(url);
    match path {
        PRESENT_HOST_ROUTE | "api/present.host" if method == "GET" => {
            let host = services.workspace_desktop();
            Some(json_response(
                200,
                dsh_prelude::serde_json::json!({
                    "name": host.name,
                    "available": host.available,
                    "fileManager": host.file_manager.map(|m| match m {
                        wire::FileManager::Finder => "finder",
                        wire::FileManager::Explorer => "explorer",
                        wire::FileManager::Directory => "directory",
                    }),
                }),
            ))
        }
        CHANGED_FILES_ROUTE | "api/changes.summary" if method == "GET" => {
            let id = query.get("sessionId");
            let seq = coordinate(query.get("seq").map(String::as_str));
            let (Some(id), Some(seq)) = (id, seq) else {
                return Some(text_response(400, "Invalid change summary coordinates."));
            };
            let Some(summary) = services.changes_summary(id, seq) else {
                return Some(text_response(404, "Change summary unavailable."));
            };
            Some(json_response(
                200,
                dsh_prelude::serde_json::json!({
                    "turn": summary.turn,
                    "cwd": summary.cwd,
                    "files": summary.files.iter().map(|file| dsh_prelude::serde_json::json!({
                        "path": file.path,
                        "display": file.display,
                        "added": file.added,
                        "deleted": file.deleted,
                        "binary": file.binary,
                        "oversized": file.oversized,
                    })).collect::<Vec<_>>(),
                    "total": summary.total,
                    "added": summary.added,
                    "deleted": summary.deleted,
                }),
            ))
        }
        CHANGES_DIFF_ROUTE | "api/changes.diff" if method == "GET" => {
            let (id, seq, index) = match changed_coordinates(&query) {
                Ok(coordinates) => coordinates,
                Err(response) => return Some(response),
            };
            match services.changes_diff(&id, seq, index).await {
                Ok(Some(diff)) => Some(json_response(200, diff_to_json(&diff))),
                Ok(None) => Some(text_response(404, "Change comparison unavailable.")),
                Err(status) => Some(text_response(status, "Change comparison unavailable.")),
            }
        }
        PRESENT_OPEN_ROUTE | "api/present.open" if matches!(method, "GET" | "POST") => {
            let action = query.get("action").map_or("open", String::as_str);
            let Some(action) = PresentedAction::parse(action) else {
                return Some(text_response(400, "Invalid file action."));
            };
            let (id, seq, index) = match changed_coordinates(&query) {
                Ok(coordinates) => coordinates,
                Err(response) => return Some(response),
            };
            if !services.workspace_desktop().available {
                return Some(text_response(409, "Host desktop unavailable."));
            }
            let data = match services.read_event(&id, seq).await {
                Ok(data) => data,
                Err(status) => return Some(text_response(status, "Presented file unavailable.")),
            };
            let file = data
                .get("files")
                .and_then(Value::as_array)
                .and_then(|files| files.get(usize::try_from(index).ok()?))
                .and_then(presented_file_from_json);
            let Some(file) = file else {
                return Some(text_response(
                    404,
                    "Presented file not found in this Session result.",
                ));
            };
            match services.presented_stat(&id, &file.path).await {
                Ok(path) => Some(open_verified(services, method, &query, path, action).await),
                Err(status) => Some(text_response(status, "Presented file unavailable.")),
            }
        }
        CHANGES_OPEN_ROUTE | "api/changes.open" if matches!(method, "GET" | "POST") => {
            let action = query.get("action").map_or("open", String::as_str);
            let Some(action) = PresentedAction::parse(action) else {
                return Some(text_response(400, "Invalid file action."));
            };
            let (id, seq, index) = match changed_coordinates(&query) {
                Ok(coordinates) => coordinates,
                Err(response) => return Some(response),
            };
            if !services.workspace_desktop().available {
                return Some(text_response(409, "Host desktop unavailable."));
            }
            let Some(changes) = services.changes_summary(&id, seq) else {
                return Some(text_response(404, "Change summary unavailable."));
            };
            let Some(file) = changes.files.get(usize::try_from(index).ok()?) else {
                return Some(text_response(
                    404,
                    "Changed file not found in this summary.",
                ));
            };
            match services.changed_stat(&id, &changes.cwd, &file.path).await {
                Ok(path) => Some(open_verified(services, method, &query, path, action).await),
                Err(status) => Some(text_response(status, "Changed file unavailable.")),
            }
        }
        _ => None,
    }
}

fn changed_coordinates(
    query: &HashMap<String, String>,
) -> Result<(String, i64, i64), HostResponse> {
    let id = query.get("sessionId").cloned();
    let seq = coordinate(query.get("seq").map(String::as_str));
    let index = coordinate(query.get("index").map(String::as_str));
    match (id, seq, index) {
        (Some(id), Some(seq), Some(index)) if !id.is_empty() => Ok((id, seq, index)),
        _ => Err(text_response(400, "Invalid changed file coordinates.")),
    }
}

fn diff_to_json(diff: &ChangesDiff) -> Value {
    match diff {
        ChangesDiff::Binary { path, display } => dsh_prelude::serde_json::json!({
            "kind": "binary", "path": path, "display": display,
        }),
        ChangesDiff::Oversized { path, display } => dsh_prelude::serde_json::json!({
            "kind": "oversized", "path": path, "display": display,
        }),
        ChangesDiff::Text {
            path,
            display,
            before,
            after,
            hunks,
            coarse,
        } => dsh_prelude::serde_json::json!({
            "kind": "text", "path": path, "display": display,
            "before": before, "after": after, "coarse": coarse,
            "hunks": hunks.iter().map(|hunk| dsh_prelude::serde_json::json!({
                "oldStart": hunk.old_start,
                "oldLines": hunk.old_lines,
                "newStart": hunk.new_start,
                "newLines": hunk.new_lines,
                "lines": hunk.lines,
            })).collect::<Vec<_>>(),
        }),
    }
}
