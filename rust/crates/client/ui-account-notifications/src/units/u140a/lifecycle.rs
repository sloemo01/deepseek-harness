//! Account notification domain data and asynchronous polling lifecycle.
//!
//! This is the native counterpart of `notification-controller.ts`: one active
//! account scope, one replaceable polling cycle, serialized reads, one-shot
//! interaction reports, and locale-content refreshes that cannot restore stale
//! copy after dismissal, sign-out, or credential replacement.

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use dsh_ui_prelude::anyhow;
use dsh_ui_prelude::async_trait;
use dsh_ui_prelude::chrono::{DateTime, Utc};
use dsh_ui_prelude::futures::future::join_all;
use dsh_ui_prelude::serde::{Deserialize, Serialize};
use dsh_ui_prelude::serde_json::Value;
use dsh_ui_prelude::tokio::{self, task::AbortHandle, time::sleep};

/// Initial polling delay used when the Host-synced volatile value is absent.
pub const ABSENT_POLL_INTERVAL_MS: u64 = 600_000;
/// Browser timer upper bound mirrored by the Host schema.
pub const MAX_POLL_INTERVAL_MS: u64 = 2_147_483_647;

pub const READ_FAILED: &str =
    "[deepseek-account] notification read failed; retaining cards and retrying on the next poll";
pub const CONTENT_READ_FAILED: &str = "[deepseek-account] notification content read failed";
pub const EVENT_REPORT_FAILED: &str =
    "[deepseek-account] notification event report failed; keeping local state without retry";

/// Opaque notification identity. Its transparent representation remains the
/// server-supplied string at serialization boundaries.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(crate = "dsh_ui_prelude::serde", transparent)]
pub struct AccountNotificationId(String);

impl AccountNotificationId {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<&str> for AccountNotificationId {
    fn from(value: &str) -> Self {
        Self::new(value)
    }
}

impl From<String> for AccountNotificationId {
    fn from(value: String) -> Self {
        Self::new(value)
    }
}

impl std::fmt::Display for AccountNotificationId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Presentation, any non-dismiss action click, or explicit dismissal.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(crate = "dsh_ui_prelude::serde", rename_all = "snake_case")]
pub enum AccountNotificationEvent {
    Displayed,
    CtaClicked,
    Dismissed,
}

/// Button visual family supplied by the server.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(crate = "dsh_ui_prelude::serde", rename_all = "lowercase")]
pub enum AccountNotificationActionStyle {
    Primary,
    Secondary,
}

/// Account route target; only Account settings is supported by the protocol.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(crate = "dsh_ui_prelude::serde", rename_all = "lowercase")]
pub enum AccountRouteName {
    Account,
}

/// Client action supported by the notification presentation.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(
    crate = "dsh_ui_prelude::serde",
    tag = "type",
    rename_all = "snake_case"
)]
pub enum AccountNotificationTarget {
    #[serde(rename = "app_route")]
    AppRoute { name: AccountRouteName },
    #[serde(rename = "dismiss")]
    Dismiss,
}

/// One server-authored notification action.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(crate = "dsh_ui_prelude::serde", rename_all = "camelCase")]
pub struct AccountNotificationAction {
    pub label: String,
    pub style: AccountNotificationActionStyle,
    pub target: AccountNotificationTarget,
}

/// One account notification with server-localized plain text and actions.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_ui_prelude::serde", rename_all = "camelCase")]
pub struct AccountNotification {
    pub id: AccountNotificationId,
    pub created_at: String,
    /// Display deadline; `None` means the notification never expires. Invalid
    /// timestamps are treated as live, matching `Date.parse` fallback behavior.
    pub display_until: Option<String>,
    pub title: String,
    pub body: String,
    pub actions: Vec<AccountNotificationAction>,
    /// Optional business data, retained independently of localized copy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

/// Unconsumed notifications in server order and the next query delay in seconds.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_ui_prelude::serde", rename_all = "camelCase")]
pub struct AccountNotificationBatch {
    pub next_poll_after_seconds: f64,
    pub notifications: Vec<AccountNotification>,
}

/// Collaborator boundary used by the lifecycle. Errors are intentionally
/// opaque here; diagnostics never expose credential or response details.
#[async_trait]
pub trait NotificationAdapter: Send + Sync {
    /// Read the signed-in account's unconsumed notifications. `Ok(None)` means
    /// no account is signed in for the captured credential.
    async fn read(&self, locale: &str) -> anyhow::Result<Option<AccountNotificationBatch>>;

    /// Query localized content for an existing card without changing consumption.
    async fn read_content(
        &self,
        id: &AccountNotificationId,
        locale: &str,
    ) -> anyhow::Result<Option<AccountNotification>>;

    /// Report one interaction. `Ok(false)` means the account changed or signed out.
    async fn report_event(
        &self,
        id: &AccountNotificationId,
        event: AccountNotificationEvent,
    ) -> anyhow::Result<bool>;

    /// Publish front-to-back notices. Implementations must not retain a mutable reference.
    fn publish(&self, notices: Vec<AccountNotification>);

    /// Report a sanitized diagnostic. `event` is present for interaction-report failures.
    fn diagnostic(&self, message: &'static str, event: Option<AccountNotificationEvent>);

    /// Current milliseconds since the Unix epoch.
    fn now_ms(&self) -> i64;
}

struct PollState {
    id: u64,
    interval_ms: Option<f64>,
    timer: Option<AbortHandle>,
}

struct LifecycleState {
    scope: u64,
    next_scope: u64,
    locale: String,
    content_generation: u64,
    current: Vec<AccountNotification>,
    reported: BTreeSet<AccountNotificationId>,
    poll: Option<PollState>,
    next_poll: u64,
}

impl LifecycleState {
    fn new(locale: String) -> Self {
        Self {
            scope: 0,
            next_scope: 0,
            locale,
            content_generation: 0,
            current: Vec::new(),
            reported: BTreeSet::new(),
            poll: None,
            next_poll: 0,
        }
    }
}

type IntervalSource = Arc<dyn Fn() -> u64 + Send + Sync>;

/// Native account-notification lifecycle. Clone the handle freely; every clone
/// addresses the same scope and roster.
pub struct NotificationLifecycle {
    state: Arc<Mutex<LifecycleState>>,
    adapter: Arc<dyn NotificationAdapter>,
    poll_interval_ms: IntervalSource,
    runtime: tokio::runtime::Handle,
}

impl Clone for NotificationLifecycle {
    fn clone(&self) -> Self {
        Self {
            state: Arc::clone(&self.state),
            adapter: Arc::clone(&self.adapter),
            poll_interval_ms: Arc::clone(&self.poll_interval_ms),
            runtime: self.runtime.clone(),
        }
    }
}

impl NotificationLifecycle {
    /// Create the controller. `poll_interval_ms` is read every time a read is
    /// scheduled before a server-provided delay, matching the volatile Config field.
    pub fn new(
        adapter: Arc<dyn NotificationAdapter>,
        locale: impl Into<String>,
        poll_interval_ms: IntervalSource,
        runtime: tokio::runtime::Handle,
    ) -> Self {
        Self {
            state: Arc::new(Mutex::new(LifecycleState::new(locale.into()))),
            adapter,
            poll_interval_ms,
            runtime,
        }
    }

    /// Start or re-enter the signed-in lifecycle and restart polling with an
    /// immediate read. Re-entry while active retains the account scope and cards.
    pub fn begin(&self) {
        {
            let mut state = self.state.lock().unwrap();
            if state.scope == 0 {
                state.next_scope += 1;
                state.scope = state.next_scope;
            }
        }
        if let Some(poll) = self.replace_poll() {
            let this = self.clone();
            self.runtime.spawn(async move {
                this.run_read_then_schedule(poll).await;
            });
        }
    }

    /// Stop the lifecycle, drop displayed notices, and ignore late replies.
    pub fn end(&self) {
        let publish = {
            let mut state = self.state.lock().unwrap();
            if state.scope == 0 {
                return;
            }
            if let Some(poll) = state.poll.take() {
                if let Some(timer) = poll.timer {
                    timer.abort();
                }
            }
            state.scope = 0;
            state.content_generation += 1;
            state.reported.clear();
            let had_cards = !state.current.is_empty();
            state.current.clear();
            had_cards
        };
        if publish {
            self.adapter.publish(Vec::new());
        }
    }

    /// Restart polling with an immediate read and resolve after that read settles.
    pub async fn refresh(&self) {
        let Some(poll) = self.replace_poll() else {
            return;
        };
        self.run_read_then_schedule(poll).await;
    }

    /// Refresh current cards in a new UI language without another list query.
    pub async fn set_locale(&self, locale: impl Into<String>) {
        let locale = locale.into();
        let changed = {
            let mut state = self.state.lock().unwrap();
            if state.locale == locale {
                false
            } else {
                state.locale = locale;
                state.content_generation += 1;
                true
            }
        };
        if changed {
            self.refresh_content().await;
        }
    }

    /// Report a presented foreground frame once per card mount.
    pub fn shown(&self, id: &AccountNotificationId) {
        self.drop_expired();
        self.begin_report(id, AccountNotificationEvent::Displayed);
    }

    /// Report a non-dismiss foreground action without removing the card.
    pub fn cta_clicked(&self, id: &AccountNotificationId) {
        self.drop_expired();
        self.begin_report(id, AccountNotificationEvent::CtaClicked);
    }

    /// Report explicit foreground dismissal and remove the card immediately.
    pub fn dismiss(&self, id: &AccountNotificationId) {
        self.drop_expired();
        let now = self.adapter.now_ms();
        let mut publish = None;
        let report = {
            let mut state = self.state.lock().unwrap();
            let valid =
                state.scope != 0 && state.current.first().is_some_and(|notice| &notice.id == id);
            if !valid {
                None
            } else {
                let scope = state.scope;
                let mut remaining = state.current.clone();
                remaining.remove(0);
                remaining.retain(|notice| !expired(&notice.display_until, now));
                if remaining != state.current {
                    let retained: BTreeSet<_> =
                        remaining.iter().map(|notice| notice.id.clone()).collect();
                    state.reported.retain(|id| retained.contains(id));
                    state.current = remaining.clone();
                    publish = Some(remaining);
                }
                Some(scope)
            }
        };
        let Some(scope) = report else {
            return;
        };
        self.spawn_report(id.clone(), AccountNotificationEvent::Dismissed, scope);
        if let Some(notices) = publish {
            self.adapter.publish(notices);
        }
    }

    /// Current front-to-back snapshot owned by the controller.
    pub fn snapshot(&self) -> Vec<AccountNotification> {
        self.state.lock().unwrap().current.clone()
    }

    /// Whether a signed-in lifecycle is active.
    pub fn active(&self) -> bool {
        self.state.lock().unwrap().scope != 0
    }

    fn replace_poll(&self) -> Option<u64> {
        let mut state = self.state.lock().unwrap();
        if state.scope == 0 {
            return None;
        }
        if let Some(poll) = state.poll.take() {
            if let Some(timer) = poll.timer {
                timer.abort();
            }
        }
        state.next_poll += 1;
        let id = state.next_poll;
        state.poll = Some(PollState {
            id,
            interval_ms: None,
            timer: None,
        });
        Some(id)
    }

    fn current_poll(&self, poll: u64) -> bool {
        self.state
            .lock()
            .unwrap()
            .poll
            .as_ref()
            .is_some_and(|current| current.id == poll)
    }

    fn scope_is(&self, scope: u64) -> bool {
        self.state.lock().unwrap().scope == scope
    }

    async fn run_read_then_schedule(&self, poll: u64) {
        let requested_locale = self.state.lock().unwrap().locale.clone();
        let response = self.adapter.read(&requested_locale).await;
        if !self.current_poll(poll) {
            return;
        }
        let batch = match response {
            Ok(batch) => batch,
            Err(_) => {
                self.adapter.diagnostic(READ_FAILED, None);
                None
            }
        };
        if let Some(batch) = batch {
            let interval_ms = batch.next_poll_after_seconds * 1_000.0;
            let stale_locale = {
                let mut state = self.state.lock().unwrap();
                if state.poll.as_ref().is_none_or(|current| current.id != poll) {
                    return;
                }
                if let Some(current) = state.poll.as_mut() {
                    current.interval_ms = Some(interval_ms);
                }
                let stale = requested_locale != state.locale;
                let notices = apply_batch(
                    &state.current,
                    &state.reported,
                    &batch,
                    stale,
                    self.adapter.now_ms(),
                );
                if notices != state.current {
                    let retained: BTreeSet<_> =
                        notices.iter().map(|notice| notice.id.clone()).collect();
                    state.reported.retain(|id| retained.contains(id));
                    state.current = notices.clone();
                    drop(state);
                    self.adapter.publish(notices);
                }
                stale
            };
            if stale_locale {
                self.refresh_content().await;
            }
        }
        if self.current_poll(poll) {
            self.schedule_next(poll);
        }
    }

    fn schedule_next(&self, poll: u64) {
        let delay_ms = {
            let state = self.state.lock().unwrap();
            if state.poll.as_ref().is_none_or(|current| current.id != poll) {
                return;
            }
            state
                .poll
                .as_ref()
                .and_then(|current| current.interval_ms)
                .unwrap_or_else(|| (self.poll_interval_ms)() as f64)
        };
        let this = self.clone();
        let handle = self.runtime.spawn(async move {
            sleep(duration_ms(delay_ms)).await;
            if this.current_poll(poll) {
                this.run_read_then_schedule(poll).await;
            }
        });
        let abort = handle.abort_handle();
        let mut state = self.state.lock().unwrap();
        if state
            .poll
            .as_ref()
            .is_some_and(|current| current.id == poll)
        {
            if let Some(current) = state.poll.as_mut() {
                current.timer = Some(abort);
            }
        } else {
            abort.abort();
        }
    }

    async fn refresh_content(&self) {
        let (scope, generation, requested_locale, requested) = {
            let mut state = self.state.lock().unwrap();
            if state.scope == 0 || state.current.is_empty() {
                return;
            }
            state.content_generation += 1;
            (
                state.scope,
                state.content_generation,
                state.locale.clone(),
                state.current.clone(),
            )
        };
        let responses = join_all(requested.iter().map(|notice| {
            let adapter = Arc::clone(&self.adapter);
            let id = notice.id.clone();
            let locale = requested_locale.clone();
            async move { adapter.read_content(&id, &locale).await }
        }))
        .await;
        let failed = responses.iter().any(Result::is_err);
        let updates: HashMap<_, _> = responses
            .into_iter()
            .filter_map(|response| response.ok().flatten())
            .map(|notice| (notice.id.clone(), notice))
            .collect();
        let mut publish = None;
        {
            let mut state = self.state.lock().unwrap();
            if state.scope != scope || state.content_generation != generation {
                return;
            }
            let next: Vec<_> = state
                .current
                .iter()
                .map(|notice| {
                    updates
                        .get(&notice.id)
                        .map(|update| localized_copy(notice, update))
                        .unwrap_or_else(|| notice.clone())
                })
                .collect();
            if next != state.current {
                state.current = next.clone();
                publish = Some(next);
            }
        }
        if failed {
            self.adapter.diagnostic(CONTENT_READ_FAILED, None);
        }
        if let Some(notices) = publish {
            self.adapter.publish(notices);
        }
    }

    fn begin_report(&self, id: &AccountNotificationId, event: AccountNotificationEvent) {
        let scope = {
            let mut state = self.state.lock().unwrap();
            if state.scope == 0 || state.current.first().is_none_or(|notice| &notice.id != id) {
                return;
            }
            if event == AccountNotificationEvent::Displayed {
                if !state.reported.insert(id.clone()) {
                    return;
                }
            }
            state.scope
        };
        self.spawn_report(id.clone(), event, scope);
    }

    fn spawn_report(&self, id: AccountNotificationId, event: AccountNotificationEvent, scope: u64) {
        let this = self.clone();
        self.runtime.spawn(async move {
            let result = this.adapter.report_event(&id, event).await;
            if result.is_err() && this.scope_is(scope) {
                this.adapter.diagnostic(EVENT_REPORT_FAILED, Some(event));
            }
        });
    }

    fn drop_expired(&self) {
        let now = self.adapter.now_ms();
        let publish = {
            let mut state = self.state.lock().unwrap();
            let remaining: Vec<_> = state
                .current
                .iter()
                .filter(|notice| !expired(&notice.display_until, now))
                .cloned()
                .collect();
            if remaining == state.current {
                None
            } else {
                let retained: BTreeSet<_> =
                    remaining.iter().map(|notice| notice.id.clone()).collect();
                state.reported.retain(|id| retained.contains(id));
                state.current = remaining.clone();
                Some(remaining)
            }
        };
        if let Some(notices) = publish {
            self.adapter.publish(notices);
        }
    }
}

/// `Date.parse` expiry behavior: unparsable input is not evidence of expiry.
pub fn expired(display_until: &Option<String>, at_ms: i64) -> bool {
    parse_timestamp_ms(display_until).is_some_and(|expires| expires <= at_ms)
}

/// Parse the ISO timestamp wire format. Invalid or absent timestamps have no deadline.
pub fn parse_timestamp_ms(value: &Option<String>) -> Option<i64> {
    let value = value.as_deref()?;
    DateTime::parse_from_rfc3339(value)
        .ok()
        .map(|parsed| parsed.with_timezone(&Utc).timestamp_millis())
}

fn duration_ms(value: f64) -> Duration {
    if !value.is_finite() || value <= 0.0 {
        return Duration::ZERO;
    }
    Duration::from_secs_f64(value / 1_000.0)
}

fn localized_copy(
    notice: &AccountNotification,
    localized: &AccountNotification,
) -> AccountNotification {
    AccountNotification {
        title: localized.title.clone(),
        body: localized.body.clone(),
        actions: localized.actions.clone(),
        ..notice.clone()
    }
}

/// Apply one successful roster read exactly as the TypeScript controller does:
/// a reported foreground card remains in front until dismissal or expiry, while
/// other live candidates follow server order. `preserve_copy` retains localized
/// title/body/actions when the roster answer belongs to an older language.
pub fn apply_batch(
    current: &[AccountNotification],
    reported: &BTreeSet<AccountNotificationId>,
    batch: &AccountNotificationBatch,
    preserve_copy: bool,
    now_ms: i64,
) -> Vec<AccountNotification> {
    let notifications: Vec<_> = batch
        .notifications
        .iter()
        .map(|notice| {
            if preserve_copy {
                current
                    .iter()
                    .find(|previous| previous.id == notice.id)
                    .map(|previous| localized_copy(notice, previous))
                    .unwrap_or_else(|| notice.clone())
            } else {
                notice.clone()
            }
        })
        .collect();
    let foreground = current.first().and_then(|front| {
        reported.contains(&front.id).then(|| {
            notifications
                .iter()
                .find(|notice| notice.id == front.id)
                .cloned()
                .unwrap_or_else(|| front.clone())
        })
    });
    let candidates: Vec<_> = notifications
        .iter()
        .filter(|notice| !expired(&notice.display_until, now_ms))
        .cloned()
        .collect();
    match foreground {
        Some(front) if !expired(&front.display_until, now_ms) => {
            let mut ordered = vec![front.clone()];
            ordered.extend(
                candidates
                    .into_iter()
                    .filter(|notice| notice.id != front.id),
            );
            ordered
        }
        _ => candidates,
    }
}

/// Remote account-notification operations, separated from presentation so the
/// store and lifecycle can be composed without a GPUI dependency.
#[async_trait]
pub trait NotificationRemote: Send + Sync {
    async fn read(&self, locale: &str) -> anyhow::Result<Option<AccountNotificationBatch>>;
    async fn read_content(
        &self,
        id: &AccountNotificationId,
        locale: &str,
    ) -> anyhow::Result<Option<AccountNotification>>;
    async fn report_event(
        &self,
        id: &AccountNotificationId,
        event: AccountNotificationEvent,
    ) -> anyhow::Result<bool>;
}

pub type DiagnosticSink = Arc<dyn Fn(&'static str, Option<AccountNotificationEvent>) + Send + Sync>;
pub type Clock = Arc<dyn Fn() -> i64 + Send + Sync>;

/// Milliseconds since epoch from the host system clock.
pub fn system_time_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as i64)
}

/// Exact sanitized diagnostics on a host console-like stream.
pub fn stderr_diagnostic(message: &'static str, event: Option<AccountNotificationEvent>) {
    match event {
        Some(event) => eprintln!("{message} {{ event: {event:?} }}"),
        None => eprintln!("{message}"),
    }
}

/// Adapter that publishes every committed roster into [`NoticeStore`] while
/// delegating network behavior to the authorized remote facade.
pub struct StoreNotificationAdapter {
    remote: Arc<dyn NotificationRemote>,
    store: NoticeStore,
    diagnostic: DiagnosticSink,
    now: Clock,
}

impl StoreNotificationAdapter {
    pub fn new(
        remote: Arc<dyn NotificationRemote>,
        store: NoticeStore,
        diagnostic: DiagnosticSink,
        now: Clock,
    ) -> Self {
        Self {
            remote,
            store,
            diagnostic,
            now,
        }
    }
}

#[async_trait]
impl NotificationAdapter for StoreNotificationAdapter {
    async fn read(&self, locale: &str) -> anyhow::Result<Option<AccountNotificationBatch>> {
        self.remote.read(locale).await
    }

    async fn read_content(
        &self,
        id: &AccountNotificationId,
        locale: &str,
    ) -> anyhow::Result<Option<AccountNotification>> {
        self.remote.read_content(id, locale).await
    }

    async fn report_event(
        &self,
        id: &AccountNotificationId,
        event: AccountNotificationEvent,
    ) -> anyhow::Result<bool> {
        self.remote.report_event(id, event).await
    }

    fn publish(&self, notices: Vec<AccountNotification>) {
        self.store.publish(notices);
    }

    fn diagnostic(&self, message: &'static str, event: Option<AccountNotificationEvent>) {
        (self.diagnostic)(message, event);
    }

    fn now_ms(&self) -> i64 {
        (self.now)()
    }
}

/// Composed client notification lifecycle plus the stable injected snapshot source.
pub struct NotificationClient {
    pub lifecycle: NotificationLifecycle,
    pub notices: NoticeStore,
}

/// Create the client-facing lifecycle exactly as the plugin composition does:
/// remote operations are authorized by the caller, while this package owns the
/// stable observable snapshot and all lifecycle state.
pub fn create_notification_client(
    remote: Arc<dyn NotificationRemote>,
    locale: impl Into<String>,
    poll_interval_ms: IntervalSource,
    runtime: tokio::runtime::Handle,
) -> NotificationClient {
    create_notification_client_with_diagnostics(
        remote,
        locale,
        poll_interval_ms,
        runtime,
        Arc::new(stderr_diagnostic),
        Arc::new(system_time_ms),
    )
}

/// Test/platform composition variant with explicit diagnostics and clock ownership.
pub fn create_notification_client_with_diagnostics(
    remote: Arc<dyn NotificationRemote>,
    locale: impl Into<String>,
    poll_interval_ms: IntervalSource,
    runtime: tokio::runtime::Handle,
    diagnostic: DiagnosticSink,
    now: Clock,
) -> NotificationClient {
    let notices = NoticeStore::new();
    let adapter = Arc::new(StoreNotificationAdapter::new(
        remote,
        notices.clone(),
        diagnostic,
        now,
    ));
    let lifecycle = NotificationLifecycle::new(adapter, locale, poll_interval_ms, runtime);
    NotificationClient { lifecycle, notices }
}

/// Stable snapshot source behind the injected `notices` hook. Publication and
/// subscription are independent of GPUI so another native or WASM shell can reuse it.
pub struct NoticeStore {
    inner: Arc<NoticeStoreInner>,
}

struct NoticeStoreInner {
    snapshot: Mutex<Arc<Vec<AccountNotification>>>,
    listeners: Mutex<HashMap<u64, Arc<dyn Fn() + Send + Sync>>>,
    next_listener: Mutex<u64>,
}

impl Default for NoticeStore {
    fn default() -> Self {
        Self {
            inner: Arc::new(NoticeStoreInner {
                snapshot: Mutex::new(Arc::new(Vec::new())),
                listeners: Mutex::new(HashMap::new()),
                next_listener: Mutex::new(0),
            }),
        }
    }
}

impl Clone for NoticeStore {
    fn clone(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
        }
    }
}

impl NoticeStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// Latest immutable snapshot. The allocation identity is stable until publication.
    pub fn snapshot(&self) -> Arc<Vec<AccountNotification>> {
        Arc::clone(&self.inner.snapshot.lock().unwrap())
    }

    /// Publish one replacement roster and synchronously notify subscribers.
    pub fn publish(&self, notices: Vec<AccountNotification>) {
        let listeners = {
            *self.inner.snapshot.lock().unwrap() = Arc::new(notices);
            self.inner
                .listeners
                .lock()
                .unwrap()
                .values()
                .cloned()
                .collect::<Vec<_>>()
        };
        for listener in listeners {
            listener();
        }
    }

    /// Subscribe to publication. Dropping the returned token unsubscribes.
    pub fn subscribe(&self, listener: Arc<dyn Fn() + Send + Sync>) -> NoticeSubscription {
        let id = {
            let mut next = self.inner.next_listener.lock().unwrap();
            *next += 1;
            *next
        };
        self.inner.listeners.lock().unwrap().insert(id, listener);
        NoticeSubscription {
            inner: Arc::downgrade(&self.inner),
            id,
        }
    }
}

/// Subscription token for [`NoticeStore`].
pub struct NoticeSubscription {
    inner: std::sync::Weak<NoticeStoreInner>,
    id: u64,
}

impl Drop for NoticeSubscription {
    fn drop(&mut self) {
        if let Some(inner) = self.inner.upgrade() {
            inner.listeners.lock().unwrap().remove(&self.id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

    use dsh_ui_prelude::serde_json;

    pub(crate) fn fixture(id: &str, display_until: Option<&str>) -> AccountNotification {
        AccountNotification {
            id: id.into(),
            created_at: "2026-10-21T08:00:00Z".into(),
            display_until: display_until.map(str::to_owned),
            title: "Bonus credited".into(),
            body: "Server copy 5.00".into(),
            actions: vec![AccountNotificationAction {
                label: "Got it".into(),
                style: AccountNotificationActionStyle::Secondary,
                target: AccountNotificationTarget::Dismiss,
            }],
            data: None,
        }
    }

    pub(crate) fn batch(ids: &[&str], seconds: f64) -> AccountNotificationBatch {
        AccountNotificationBatch {
            next_poll_after_seconds: seconds,
            notifications: ids.iter().map(|id| fixture(id, None)).collect(),
        }
    }

    #[test]
    fn invalid_expiry_is_live_and_valid_expiry_is_inclusive() {
        assert!(!expired(&None, 0));
        assert!(!expired(&Some("not a date".into()), i64::MAX));
        let exact = Some("2026-10-27T00:00:00Z".into());
        let at = parse_timestamp_ms(&exact).unwrap();
        assert!(!expired(&exact, at - 1));
        assert!(expired(&exact, at));
    }

    #[test]
    fn reported_foreground_survives_omission_until_expired_or_dismissed() {
        let first = fixture("first", None);
        let current = vec![first.clone()];
        let reported = BTreeSet::from([first.id.clone()]);
        let roster = batch(&["second"], 600.0);
        let applied = apply_batch(&current, &reported, &roster, false, 0);
        assert_eq!(
            applied
                .iter()
                .map(|notice| notice.id.as_str())
                .collect::<Vec<_>>(),
            vec!["first", "second"]
        );
        let unreported = BTreeSet::new();
        let applied = apply_batch(&current, &unreported, &roster, false, 0);
        assert_eq!(
            applied
                .iter()
                .map(|notice| notice.id.as_str())
                .collect::<Vec<_>>(),
            vec!["second"]
        );
    }

    #[test]
    fn stale_locale_roster_preserves_only_localized_copy() {
        let mut old = fixture("first", None);
        old.title = "中文标题".into();
        old.data = Some(serde_json::json!({"order": 5}));
        let mut update = fixture("first", None);
        update.title = "English title".into();
        update.body = "English body".into();
        update.data = Some(serde_json::json!({"order": 6}));
        let batch = AccountNotificationBatch {
            next_poll_after_seconds: 600.0,
            notifications: vec![update],
        };
        let applied = apply_batch(&[old.clone()], &BTreeSet::new(), &batch, true, 0);
        assert_eq!(applied[0].title, "中文标题");
        assert_eq!(applied[0].body, old.body);
        assert_eq!(applied[0].data, Some(serde_json::json!({"order": 6})));
        assert_eq!(applied[0].created_at, "2026-10-21T08:00:00Z");
    }

    struct MemoryAdapter {
        published: Mutex<Vec<Vec<AccountNotificationId>>>,
        diagnostics: Mutex<Vec<&'static str>>,
        reports: Mutex<Vec<(String, AccountNotificationEvent)>>,
        content: Mutex<HashMap<String, AccountNotification>>,
        reads: AtomicUsize,
        now: AtomicU64,
        batch: Mutex<Option<AccountNotificationBatch>>,
        fail_reports: AtomicUsize,
        fail_reads: AtomicUsize,
        fail_content: AtomicUsize,
    }

    impl MemoryAdapter {
        fn new(batch: Option<AccountNotificationBatch>) -> Self {
            Self {
                published: Mutex::new(Vec::new()),
                diagnostics: Mutex::new(Vec::new()),
                reports: Mutex::new(Vec::new()),
                content: Mutex::new(HashMap::new()),
                reads: AtomicUsize::new(0),
                now: AtomicU64::new(0),
                batch: Mutex::new(batch),
                fail_reports: AtomicUsize::new(0),
                fail_reads: AtomicUsize::new(0),
                fail_content: AtomicUsize::new(0),
            }
        }
    }

    #[async_trait]
    impl NotificationAdapter for MemoryAdapter {
        async fn read(&self, _: &str) -> anyhow::Result<Option<AccountNotificationBatch>> {
            self.reads.fetch_add(1, Ordering::SeqCst);
            if self.fail_reads.swap(0, Ordering::SeqCst) != 0 {
                anyhow::bail!("read failed")
            }
            Ok(self.batch.lock().unwrap().clone())
        }

        async fn read_content(
            &self,
            id: &AccountNotificationId,
            _: &str,
        ) -> anyhow::Result<Option<AccountNotification>> {
            if self.fail_content.swap(0, Ordering::SeqCst) != 0 {
                anyhow::bail!("content failed")
            }
            Ok(self.content.lock().unwrap().get(id.as_str()).cloned())
        }

        async fn report_event(
            &self,
            id: &AccountNotificationId,
            event: AccountNotificationEvent,
        ) -> anyhow::Result<bool> {
            self.reports.lock().unwrap().push((id.to_string(), event));
            if self.fail_reports.swap(0, Ordering::SeqCst) != 0 {
                anyhow::bail!("report failed")
            }
            Ok(true)
        }

        fn publish(&self, notices: Vec<AccountNotification>) {
            self.published.lock().unwrap().push(
                notices
                    .into_iter()
                    .map(|notice| notice.id)
                    .collect::<Vec<_>>(),
            );
        }

        fn diagnostic(&self, message: &'static str, _: Option<AccountNotificationEvent>) {
            self.diagnostics.lock().unwrap().push(message);
        }

        fn now_ms(&self) -> i64 {
            self.now.load(Ordering::SeqCst) as i64
        }
    }

    #[tokio::test]
    async fn polling_reads_immediately_then_waits_for_each_settled_delay() {
        let adapter = Arc::new(MemoryAdapter::new(Some(batch(&["first"], 0.01))));
        let lifecycle = NotificationLifecycle::new(
            adapter.clone(),
            "en",
            Arc::new(|| 600_000),
            tokio::runtime::Handle::current(),
        );
        lifecycle.begin();
        tokio::task::yield_now().await;
        assert_eq!(adapter.reads.load(Ordering::SeqCst), 1);
        tokio::time::sleep(Duration::from_millis(2)).await;
        assert_eq!(adapter.reads.load(Ordering::SeqCst), 1);
        tokio::time::sleep(Duration::from_millis(15)).await;
        assert_eq!(adapter.reads.load(Ordering::SeqCst), 2);
        lifecycle.end();
        assert!(lifecycle.snapshot().is_empty());
    }

    fn lifecycle(adapter: Arc<MemoryAdapter>) -> NotificationLifecycle {
        NotificationLifecycle::new(
            adapter,
            "en",
            Arc::new(|| 600_000),
            tokio::runtime::Handle::current(),
        )
    }

    async fn settle_tasks() {
        for _ in 0..10 {
            tokio::task::yield_now().await;
        }
    }

    #[tokio::test]
    async fn foreground_interactions_have_exact_report_and_removal_semantics() {
        let adapter = Arc::new(MemoryAdapter::new(Some(batch(&["first", "second"], 600.0))));
        let lifecycle = lifecycle(adapter.clone());
        lifecycle.begin();
        settle_tasks().await;
        assert_eq!(lifecycle.snapshot()[0].id.as_str(), "first");

        lifecycle.shown(&"first".into());
        lifecycle.shown(&"first".into());
        lifecycle.cta_clicked(&"first".into());
        lifecycle.cta_clicked(&"first".into());
        settle_tasks().await;
        assert_eq!(
            *adapter.reports.lock().unwrap(),
            vec![
                ("first".to_owned(), AccountNotificationEvent::Displayed),
                ("first".to_owned(), AccountNotificationEvent::CtaClicked),
                ("first".to_owned(), AccountNotificationEvent::CtaClicked),
            ]
        );
        assert_eq!(lifecycle.snapshot().len(), 2);

        lifecycle.dismiss(&"first".into());
        lifecycle.dismiss(&"first".into());
        settle_tasks().await;
        assert_eq!(lifecycle.snapshot()[0].id.as_str(), "second");
        assert_eq!(
            adapter
                .reports
                .lock()
                .unwrap()
                .iter()
                .filter(|(_, event)| *event == AccountNotificationEvent::Dismissed)
                .count(),
            1
        );
        lifecycle.end();
    }

    #[tokio::test]
    async fn failed_event_report_logs_once_without_retry_or_local_reversal() {
        let adapter = Arc::new(MemoryAdapter::new(Some(batch(&["first"], 600.0))));
        adapter.fail_reports.store(1, Ordering::SeqCst);
        let lifecycle = lifecycle(adapter.clone());
        lifecycle.begin();
        settle_tasks().await;
        lifecycle.shown(&"first".into());
        settle_tasks().await;
        assert_eq!(
            *adapter.diagnostics.lock().unwrap(),
            vec![EVENT_REPORT_FAILED]
        );
        assert_eq!(adapter.reports.lock().unwrap().len(), 1);
        assert_eq!(lifecycle.snapshot().len(), 1);
        lifecycle.end();
    }

    #[tokio::test]
    async fn locale_refresh_replaces_only_localized_copy_without_a_roster_read() {
        let adapter = Arc::new(MemoryAdapter::new(Some(batch(&["first"], 600.0))));
        let mut localized = fixture("first", None);
        localized.title = "中文标题".into();
        localized.body = "中文正文".into();
        adapter
            .content
            .lock()
            .unwrap()
            .insert("first".to_owned(), localized);
        let lifecycle = lifecycle(adapter.clone());
        lifecycle.begin();
        settle_tasks().await;
        let reads = adapter.reads.load(Ordering::SeqCst);
        lifecycle.set_locale("zh").await;
        assert_eq!(adapter.reads.load(Ordering::SeqCst), reads);
        let current = lifecycle.snapshot();
        assert_eq!(current[0].title, "中文标题");
        assert_eq!(current[0].body, "中文正文");
        assert_eq!(current[0].id.as_str(), "first");
        lifecycle.end();
    }

    #[tokio::test]
    async fn failed_roster_read_retains_cards_and_logs_the_exact_diagnostic() {
        let adapter = Arc::new(MemoryAdapter::new(Some(batch(&["first"], 600.0))));
        let lifecycle = lifecycle(adapter.clone());
        lifecycle.begin();
        settle_tasks().await;
        assert_eq!(lifecycle.snapshot().len(), 1);
        adapter.fail_reads.store(1, Ordering::SeqCst);
        lifecycle.refresh().await;
        assert_eq!(lifecycle.snapshot().len(), 1);
        assert_eq!(*adapter.diagnostics.lock().unwrap(), vec![READ_FAILED]);
        lifecycle.end();
    }

    #[tokio::test]
    async fn failed_content_read_retains_copy_and_logs_after_all_reads_settle() {
        let adapter = Arc::new(MemoryAdapter::new(Some(batch(&["first"], 600.0))));
        adapter.fail_content.store(1, Ordering::SeqCst);
        let lifecycle = lifecycle(adapter.clone());
        lifecycle.begin();
        settle_tasks().await;
        let before = lifecycle.snapshot();
        lifecycle.set_locale("zh").await;
        assert_eq!(lifecycle.snapshot(), before);
        assert_eq!(
            *adapter.diagnostics.lock().unwrap(),
            vec![CONTENT_READ_FAILED]
        );
        lifecycle.end();
    }

    #[tokio::test]
    async fn refresh_discards_the_previous_poll_and_read_reply_window() {
        let adapter = Arc::new(MemoryAdapter::new(Some(batch(&["first"], 0.02))));
        let lifecycle = NotificationLifecycle::new(
            adapter.clone(),
            "en",
            Arc::new(|| 600_000),
            tokio::runtime::Handle::current(),
        );
        lifecycle.begin();
        tokio::task::yield_now().await;
        lifecycle.refresh().await;
        assert_eq!(adapter.reads.load(Ordering::SeqCst), 2);
        tokio::time::sleep(Duration::from_millis(5)).await;
        assert_eq!(adapter.reads.load(Ordering::SeqCst), 2);
        lifecycle.end();
    }
}
