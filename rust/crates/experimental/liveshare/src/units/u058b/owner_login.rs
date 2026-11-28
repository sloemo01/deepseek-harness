//! Owner Relay sign-in primitives.
//!
//! Native counterpart of `client/owner-login.ts`.  The security-sensitive parsing and the
//! attempt state machine are platform-neutral; browser/GPUI integration supplies the actual
//! popup, message source identity, and timer.

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::units::u049a::{OWNER_ROUTES, read_owner_identity};
use crate::units::u049d::OwnerIdentityStatus;

/// Message type the Relay's sign-in page hands its opener.
pub const OWNER_LOGIN_CODE_TYPE: &str = "liveshare-auth-code";
/// Message type this page answers with, so that page closes instead of navigating on.
pub const OWNER_LOGIN_ACK_TYPE: &str = "liveshare-auth-ack";

/// What one sign-in attempt is doing, as the dialog states it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OwnerLoginPhase {
    Opening,
    Waiting,
    Verifying,
    Verified,
    Failed,
}

/// Why one attempt ended without a verified identity, as the host named it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OwnerLoginFailure {
    Blocked,
    Cancelled,
    Expired,
    Mismatch,
    Replayed,
    Unavailable,
    Failed,
}

/// One host-minted transaction: where to sign in, what it is bound to, and until when.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OwnerLoginTicket {
    pub authorize_url: String,
    pub state: String,
    /// Exact origin the Relay sign-in page posts from, as the host binds it.
    pub message_origin: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
}

/// One attempt's answer: the value the host named, or the reason it could not.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OwnerLoginResult<T> {
    Ok(T),
    Err(OwnerLoginFailure),
}

impl<T> OwnerLoginResult<T> {
    pub fn is_ok(&self) -> bool {
        matches!(self, Self::Ok(_))
    }
}

/// Minimal popup window one sign-in attempt reserves and drives.  Native integrations may back
/// this with a GPUI window, an OS browser hand-off, or a test double; the security invariants are
/// identical to the browser interface in the TypeScript source.
pub trait OwnerLoginPopup: Send + Sync {
    /// Whether the sign-in page closed the window.
    fn closed(&self) -> bool;
    /// Navigate the reserved window to the host-named sign-in URL.
    fn navigate(&self, url: &str) -> Result<(), ()>;
    /// Close the reserved window.
    fn close(&self);
    /// Post the acknowledgement the sign-in page waits for.
    fn post_message(&self, message: Value, target_origin: &str);
    /// Opaque identity used to authenticate the posting source.
    fn source_id(&self) -> usize;
}

/// The page adapter one sign-in attempt drives: its popup reservation, message listener, and
/// interval timer.  Registrations return opaque ids so the flow can remove exactly what it added.
pub trait OwnerLoginPage: Send + Sync {
    fn open(&self, url: &str, name: &str, features: &str) -> Option<Arc<dyn OwnerLoginPopup>>;
    fn add_message_listener(
        &self,
        listener: Box<dyn Fn(OwnerLoginMessageEvent) + Send + Sync>,
    ) -> usize;
    fn remove_message_listener(&self, id: usize);
    fn set_interval(&self, handler: Box<dyn Fn() + Send + Sync>, ms: u64) -> usize;
    fn clear_interval(&self, id: usize);
}

/// The same-origin host face one attempt submits to.
#[async_trait]
pub trait OwnerLoginHost: Send + Sync {
    async fn start(&self) -> OwnerLoginResult<OwnerLoginTicket>;
    async fn redeem(&self, code: &str, state: &str) -> OwnerLoginResult<OwnerIdentityStatus>;
    async fn cancel(&self, state: &str);
}

fn failure_for_code(code: &str) -> Option<OwnerLoginFailure> {
    Some(match code {
        "owner-login-cancelled" => OwnerLoginFailure::Cancelled,
        "owner-login-expired" => OwnerLoginFailure::Expired,
        "owner-login-mismatch" => OwnerLoginFailure::Mismatch,
        "owner-login-replayed" => OwnerLoginFailure::Replayed,
        "owner-login-unavailable" => OwnerLoginFailure::Unavailable,
        "owner-login-failed" => OwnerLoginFailure::Failed,
        _ => return None,
    })
}

/// Read one host answer's failure code.
pub fn read_owner_login_failure(value: &Value) -> Option<OwnerLoginFailure> {
    value.get("error")?.as_str().and_then(failure_for_code)
}

/// A browser `message` event reduced to the three facts the security check may use.  `source`
/// is an integration-owned opaque identity for the posting window, never a parsed object.
#[derive(Clone, Debug, PartialEq)]
pub struct OwnerLoginMessageEvent {
    pub origin: String,
    pub source: Option<usize>,
    pub data: Value,
}

/// Read the one-time code a sign-in popup handed this page, or nothing when the message is
/// not the attempt's exactly bound sender, type, state, and code shape.
pub fn read_owner_login_code(
    event: &OwnerLoginMessageEvent,
    expected: &OwnerLoginCodeExpectation,
) -> Option<OwnerLoginCode> {
    if expected.origin.is_empty() || expected.origin == "*" {
        return None;
    }
    if event.origin != expected.origin {
        return None;
    }
    let expected_source = expected.source?;
    if event.source != Some(expected_source) {
        return None;
    }
    let payload = event.data.as_object()?;
    if payload.get("type")?.as_str()? != OWNER_LOGIN_CODE_TYPE {
        return None;
    }
    let state = payload.get("state")?.as_str()?;
    if state.is_empty() || state != expected.state {
        return None;
    }
    let code = payload.get("code")?.as_str()?;
    if code.is_empty() {
        return None;
    }
    Some(OwnerLoginCode {
        code: code.to_owned(),
        state: state.to_owned(),
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnerLoginCodeExpectation {
    pub origin: String,
    pub source: Option<usize>,
    pub state: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnerLoginCode {
    pub code: String,
    pub state: String,
}

fn read_text<'a>(source: &'a serde_json::Map<String, Value>, key: &str) -> Option<&'a str> {
    source.get(key)?.as_str().filter(|value| !value.is_empty())
}

/// Read the sign-in URL a host named, refusing anything this page must not open.
fn read_login_url(value: Option<&str>) -> Option<String> {
    let url = reqwest::Url::parse(value?).ok()?;
    matches!(url.scheme(), "https" | "http").then(|| url.to_string())
}

fn route_url(origin: &reqwest::Url, route: &str) -> Option<String> {
    origin.join(route).ok().map(|url| url.to_string())
}

/// Same-origin host face backed by HTTP.  `page_origin` is the mounted application base the
/// native host integration serves; routes remain the exact same-origin paths from the source.
pub struct HttpOwnerLoginHost {
    relay: String,
    client: reqwest::Client,
    start_url: Option<String>,
    redeem_url: Option<String>,
    cancel_url: Option<String>,
}

impl HttpOwnerLoginHost {
    pub fn new(relay: impl Into<String>, page_origin: &str) -> Self {
        let origin = reqwest::Url::parse(page_origin).ok();
        let route = |path| origin.as_ref().and_then(|url| route_url(url, path));
        Self {
            relay: relay.into(),
            client: reqwest::Client::new(),
            start_url: route(OWNER_ROUTES.owner_login_start),
            redeem_url: route(OWNER_ROUTES.owner_login_redeem),
            cancel_url: route(OWNER_ROUTES.owner_login_cancel),
        }
    }

    async fn post(&self, url: Option<&str>, body: Option<&Value>) -> Option<(u16, Value)> {
        let url = url?;
        let mut request = self
            .client
            .post(url)
            .header("content-type", "application/json")
            .header("accept", "application/json");
        if let Some(body) = body {
            request = request.json(body);
        }
        let response = request.send().await.ok()?;
        let status = response.status().as_u16();
        let value = response.json::<Value>().await.unwrap_or(Value::Null);
        Some((status, value))
    }
}

#[async_trait]
impl OwnerLoginHost for HttpOwnerLoginHost {
    async fn start(&self) -> OwnerLoginResult<OwnerLoginTicket> {
        let Some((status, value)) = self.post(self.start_url.as_deref(), None).await else {
            return OwnerLoginResult::Err(OwnerLoginFailure::Unavailable);
        };
        let Some(body) = value.as_object() else {
            return OwnerLoginResult::Err(OwnerLoginFailure::Unavailable);
        };
        if status != 200 {
            return OwnerLoginResult::Err(
                read_owner_login_failure(&value).unwrap_or(OwnerLoginFailure::Unavailable),
            );
        }
        let authorize_url = read_login_url(read_text(body, "authorizeUrl"));
        let state = read_text(body, "state").map(str::to_owned);
        let message_origin = read_text(body, "messageOrigin").map(str::to_owned);
        let expires_at = read_text(body, "expiresAt").map(str::to_owned);
        let (Some(authorize_url), Some(state), Some(message_origin)) =
            (authorize_url, state, message_origin)
        else {
            return OwnerLoginResult::Err(OwnerLoginFailure::Unavailable);
        };
        if message_origin == "*" {
            return OwnerLoginResult::Err(OwnerLoginFailure::Unavailable);
        }
        OwnerLoginResult::Ok(OwnerLoginTicket {
            authorize_url,
            state,
            message_origin,
            expires_at,
        })
    }

    async fn redeem(&self, code: &str, state: &str) -> OwnerLoginResult<OwnerIdentityStatus> {
        let body = serde_json::json!({ "code": code, "state": state });
        let Some((status, value)) = self.post(self.redeem_url.as_deref(), Some(&body)).await else {
            return OwnerLoginResult::Err(OwnerLoginFailure::Unavailable);
        };
        if status != 200 {
            return OwnerLoginResult::Err(
                read_owner_login_failure(&value).unwrap_or(OwnerLoginFailure::Failed),
            );
        }
        let stated_relay = value.as_object().and_then(|body| read_text(body, "relay"));
        let Some(stated_relay) = stated_relay else {
            return OwnerLoginResult::Err(OwnerLoginFailure::Failed);
        };
        if stated_relay != self.relay {
            return OwnerLoginResult::Err(OwnerLoginFailure::Mismatch);
        }
        let status = read_owner_identity(Some(&value), &self.relay);
        if status.state != crate::units::u049a::ClientOwnerIdentityState::Verified {
            return OwnerLoginResult::Err(OwnerLoginFailure::Failed);
        }
        // Convert the browser-safe client projection back into the wire vocabulary used by the
        // native facade.  All fields are copied verbatim; credentials never appear in either type.
        OwnerLoginResult::Ok(OwnerIdentityStatus {
            state: crate::units::u049d::OwnerIdentityState::Verified,
            relay: status.relay,
            display_name: status.display_name,
            subject_id: status.subject_id,
            avatar_url: status.avatar_url,
            expires_at: status.expires_at,
            renewed: status.renewed.then_some(true),
            claim: None,
        })
    }

    async fn cancel(&self, state: &str) {
        let body = serde_json::json!({ "state": state });
        let _ = self.post(self.cancel_url.as_deref(), Some(&body)).await;
    }
}

/// Side effect the platform adapter owes after one state-machine step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OwnerLoginEffect {
    ClosePopup,
    NavigatePopup { url: String },
    DropTransaction { state: String },
    Acknowledge { state: String, origin: String },
    Redeem { code: String, state: String },
}

/// Platform-neutral attempt state machine.  It preserves the exact ordering and single-finish
/// behavior of `beginOwnerLogin`; GPUI/browser integration executes the emitted effects and
/// feeds popup closure, messages, ticks, and host answers back into it.
#[derive(Clone, Debug)]
pub struct OwnerLoginAttemptMachine {
    pub phase: OwnerLoginPhase,
    pub failure: Option<OwnerLoginFailure>,
    pub ticket: Option<OwnerLoginTicket>,
    done: bool,
    waiting: bool,
    deadline_ms: Option<i64>,
}

impl OwnerLoginAttemptMachine {
    /// Reserve the popup inside the invoking gesture.  `popup_reserved=false` is the named
    /// blocked failure before any transaction exists.
    pub fn new(popup_reserved: bool) -> (Self, Vec<OwnerLoginEffect>) {
        let mut machine = Self {
            phase: OwnerLoginPhase::Opening,
            failure: None,
            ticket: None,
            done: false,
            waiting: false,
            deadline_ms: None,
        };
        if popup_reserved {
            (machine, Vec::new())
        } else {
            machine.finish(OwnerLoginPhase::Failed, Some(OwnerLoginFailure::Blocked));
            (machine, Vec::new())
        }
    }

    fn finish(&mut self, phase: OwnerLoginPhase, failure: Option<OwnerLoginFailure>) -> bool {
        if self.done {
            return false;
        }
        self.done = true;
        self.waiting = false;
        self.phase = phase;
        self.failure = failure;
        true
    }

    /// Consume the host's start answer.  `popup_closed` is sampled at the same point as the
    /// TypeScript continuation.
    pub fn start_finished(
        &mut self,
        started: OwnerLoginResult<OwnerLoginTicket>,
        popup_closed: bool,
    ) -> Vec<OwnerLoginEffect> {
        match started {
            OwnerLoginResult::Err(reason) => {
                let mut effects = vec![OwnerLoginEffect::ClosePopup];
                self.finish(OwnerLoginPhase::Failed, Some(reason));
                effects
            }
            OwnerLoginResult::Ok(ticket) if self.done => {
                vec![OwnerLoginEffect::DropTransaction {
                    state: ticket.state,
                }]
            }
            OwnerLoginResult::Ok(ticket) if popup_closed => {
                self.finish(OwnerLoginPhase::Failed, Some(OwnerLoginFailure::Cancelled));
                vec![OwnerLoginEffect::DropTransaction {
                    state: ticket.state,
                }]
            }
            OwnerLoginResult::Ok(ticket) => {
                self.deadline_ms = ticket
                    .expires_at
                    .as_deref()
                    .and_then(|value| chrono::DateTime::parse_from_rfc3339(value).ok())
                    .map(|value| value.timestamp_millis());
                let navigate = OwnerLoginEffect::NavigatePopup {
                    url: ticket.authorize_url.clone(),
                };
                self.ticket = Some(ticket);
                self.phase = OwnerLoginPhase::Waiting;
                self.waiting = true;
                vec![navigate]
            }
        }
    }

    /// A window that cannot be navigated is a dead end like a refused popup.
    pub fn navigation_failed(&mut self) -> Vec<OwnerLoginEffect> {
        let mut effects = Vec::new();
        if let Some(ticket) = &self.ticket {
            effects.push(OwnerLoginEffect::DropTransaction {
                state: ticket.state.clone(),
            });
        }
        effects.push(OwnerLoginEffect::ClosePopup);
        self.finish(OwnerLoginPhase::Failed, Some(OwnerLoginFailure::Blocked));
        effects
    }

    /// Consume one page message.  Invalid senders are dropped without an answer or trace.
    pub fn message(
        &mut self,
        event: &OwnerLoginMessageEvent,
        popup_source: usize,
    ) -> Vec<OwnerLoginEffect> {
        if self.done || !self.waiting {
            return Vec::new();
        }
        let Some(ticket) = self.ticket.clone() else {
            return Vec::new();
        };
        let Some(code) = read_owner_login_code(
            event,
            &OwnerLoginCodeExpectation {
                origin: ticket.message_origin.clone(),
                source: Some(popup_source),
                state: ticket.state.clone(),
            },
        ) else {
            return Vec::new();
        };
        self.waiting = false;
        self.phase = OwnerLoginPhase::Verifying;
        vec![
            OwnerLoginEffect::Acknowledge {
                state: code.state.clone(),
                origin: ticket.message_origin,
            },
            OwnerLoginEffect::Redeem {
                code: code.code,
                state: code.state,
            },
        ]
    }

    /// Consume the host redemption answer.  Only a verified identity is success.
    pub fn redeem_finished(
        &mut self,
        redeemed: OwnerLoginResult<OwnerIdentityStatus>,
    ) -> OwnerLoginPhase {
        match redeemed {
            OwnerLoginResult::Ok(status)
                if status.state == crate::units::u049d::OwnerIdentityState::Verified =>
            {
                self.finish(OwnerLoginPhase::Verified, None);
            }
            OwnerLoginResult::Ok(_) => {
                self.finish(OwnerLoginPhase::Failed, Some(OwnerLoginFailure::Failed));
            }
            OwnerLoginResult::Err(reason) => {
                self.finish(OwnerLoginPhase::Failed, Some(reason));
            }
        }
        self.phase
    }

    /// Poll popup closure and the host-stated deadline, exactly as the 500 ms browser timer does.
    pub fn tick(&mut self, now_ms: i64, popup_closed: bool) -> Vec<OwnerLoginEffect> {
        if self.done || !self.waiting {
            return Vec::new();
        }
        let expired = self.deadline_ms.is_some_and(|deadline| now_ms >= deadline);
        if !expired && !popup_closed {
            return Vec::new();
        }
        let failure = if expired {
            OwnerLoginFailure::Expired
        } else {
            OwnerLoginFailure::Cancelled
        };
        let mut effects = Vec::new();
        if let Some(ticket) = &self.ticket {
            effects.push(OwnerLoginEffect::DropTransaction {
                state: ticket.state.clone(),
            });
        }
        self.finish(OwnerLoginPhase::Failed, Some(failure));
        effects
    }

    /// Cancel the attempt.  A ticket minted late is still dropped when `start_finished` arrives.
    pub fn cancel(&mut self) -> Vec<OwnerLoginEffect> {
        if self.done {
            return Vec::new();
        }
        self.finish(OwnerLoginPhase::Failed, Some(OwnerLoginFailure::Cancelled));
        let mut effects = vec![OwnerLoginEffect::ClosePopup];
        if let Some(ticket) = &self.ticket {
            effects.push(OwnerLoginEffect::DropTransaction {
                state: ticket.state.clone(),
            });
        }
        effects
    }

    pub fn busy(&self) -> bool {
        !matches!(
            self.phase,
            OwnerLoginPhase::Failed | OwnerLoginPhase::Verified
        )
    }
}

/// Inputs for one native sign-in attempt.  `host` and `page` are object adapters; `report` is the
/// dialog's phase reporter, and `now` is injectable for deterministic tests/integration.
pub struct BeginOwnerLoginOptions {
    pub host: Arc<dyn OwnerLoginHost>,
    pub page: Arc<dyn OwnerLoginPage>,
    pub report: Arc<dyn Fn(OwnerLoginPhase, Option<OwnerLoginFailure>) + Send + Sync>,
    pub now: Option<Arc<dyn Fn() -> i64 + Send + Sync>>,
}

struct OwnerLoginShared {
    host: Arc<dyn OwnerLoginHost>,
    page: Arc<dyn OwnerLoginPage>,
    popup: Arc<dyn OwnerLoginPopup>,
    machine: Arc<Mutex<OwnerLoginAttemptMachine>>,
    report: Arc<dyn Fn(OwnerLoginPhase, Option<OwnerLoginFailure>) + Send + Sync>,
    now: Arc<dyn Fn() -> i64 + Send + Sync>,
    registrations: Mutex<(Option<usize>, Option<usize>)>,
    reported: Mutex<Option<(OwnerLoginPhase, Option<OwnerLoginFailure>)>>,
}

fn report_machine(shared: &OwnerLoginShared) {
    let (phase, failure) = {
        let machine = shared.machine.lock().expect("owner login machine");
        (machine.phase, machine.failure)
    };
    let mut reported = shared.reported.lock().expect("owner login reports");
    if reported.as_ref() == Some(&(phase, failure)) {
        return;
    }
    *reported = Some((phase, failure));
    drop(reported);
    (shared.report)(phase, failure);
}

fn stop_waiting(shared: &OwnerLoginShared) {
    let (listener, timer) = {
        let mut registrations = shared
            .registrations
            .lock()
            .expect("owner login registrations");
        (registrations.0.take(), registrations.1.take())
    };
    if let Some(listener) = listener {
        shared.page.remove_message_listener(listener);
    }
    if let Some(timer) = timer {
        shared.page.clear_interval(timer);
    }
}

fn execute_effects(shared: &Arc<OwnerLoginShared>, effects: Vec<OwnerLoginEffect>) {
    let mut queue = std::collections::VecDeque::from(effects);
    while let Some(effect) = queue.pop_front() {
        match effect {
            OwnerLoginEffect::ClosePopup => shared.popup.close(),
            OwnerLoginEffect::NavigatePopup { url } => {
                if shared.popup.navigate(&url).is_err() {
                    let more = {
                        shared
                            .machine
                            .lock()
                            .expect("owner login machine")
                            .navigation_failed()
                    };
                    queue.extend(more);
                    report_machine(shared);
                }
            }
            OwnerLoginEffect::DropTransaction { state } => {
                let host = shared.host.clone();
                tokio::spawn(async move {
                    host.cancel(&state).await;
                });
            }
            OwnerLoginEffect::Acknowledge { state, origin } => {
                shared.popup.post_message(
                    serde_json::json!({ "type": OWNER_LOGIN_ACK_TYPE, "state": state }),
                    &origin,
                );
            }
            OwnerLoginEffect::Redeem { code, state } => {
                let nested = shared.clone();
                tokio::spawn(async move {
                    let redeemed = nested.host.redeem(&code, &state).await;
                    {
                        nested
                            .machine
                            .lock()
                            .expect("owner login machine")
                            .redeem_finished(redeemed);
                    }
                    report_machine(&nested);
                });
            }
        }
    }
}

fn install_waiting_listeners(shared: &Arc<OwnerLoginShared>) {
    let listener_shared = shared.clone();
    let listener = shared.page.add_message_listener(Box::new(move |event| {
        let effects = {
            listener_shared
                .machine
                .lock()
                .expect("owner login machine")
                .message(&event, listener_shared.popup.source_id())
        };
        if !effects.is_empty() {
            stop_waiting(&listener_shared);
            execute_effects(&listener_shared, effects);
            report_machine(&listener_shared);
        }
    }));
    let timer_shared = shared.clone();
    let timer = shared.page.set_interval(
        Box::new(move || {
            let now = (timer_shared.now)();
            let closed = timer_shared.popup.closed();
            let effects = {
                timer_shared
                    .machine
                    .lock()
                    .expect("owner login machine")
                    .tick(now, closed)
            };
            if !effects.is_empty() {
                stop_waiting(&timer_shared);
                execute_effects(&timer_shared, effects);
                report_machine(&timer_shared);
            }
        }),
        500,
    );
    let mut registrations = shared
        .registrations
        .lock()
        .expect("owner login registrations");
    registrations.0 = Some(listener);
    registrations.1 = Some(timer);
}

/// Handle that stops waiting for the attempt and drops any minted transaction.
pub struct OwnerLoginAttemptHandle {
    shared: Option<Arc<OwnerLoginShared>>,
}

impl OwnerLoginAttemptHandle {
    pub fn cancel(&self) {
        let Some(shared) = &self.shared else {
            return;
        };
        let effects = { shared.machine.lock().expect("owner login machine").cancel() };
        if effects.is_empty() {
            return;
        }
        stop_waiting(shared);
        execute_effects(shared, effects);
        report_machine(shared);
    }
}

/// Start one sign-in attempt.  This preserves `beginOwnerLogin`'s externally visible state
/// machine: reserve inside the gesture, mint on the host, navigate the reserved popup, accept only
/// the exactly bound message, redeem once, and drop every incomplete transaction.
pub fn begin_owner_login(options: BeginOwnerLoginOptions) -> OwnerLoginAttemptHandle {
    let popup = options.page.open(
        "",
        "liveshare-owner-login",
        "popup=yes,width=520,height=720",
    );
    let Some(popup) = popup else {
        (options.report)(OwnerLoginPhase::Failed, Some(OwnerLoginFailure::Blocked));
        return OwnerLoginAttemptHandle { shared: None };
    };
    let (machine, _) = OwnerLoginAttemptMachine::new(true);
    let shared = Arc::new(OwnerLoginShared {
        host: options.host,
        page: options.page,
        popup,
        machine: Arc::new(Mutex::new(machine)),
        report: options.report,
        now: options
            .now
            .unwrap_or_else(|| Arc::new(|| chrono::Utc::now().timestamp_millis())),
        registrations: Mutex::new((None, None)),
        reported: Mutex::new(None),
    });
    report_machine(&shared);
    let started_shared = shared.clone();
    tokio::spawn(async move {
        let started = started_shared.host.start().await;
        let popup_closed = started_shared.popup.closed();
        let effects = {
            started_shared
                .machine
                .lock()
                .expect("owner login machine")
                .start_finished(started, popup_closed)
        };
        execute_effects(&started_shared, effects);
        let (phase, waiting) = {
            let machine = started_shared.machine.lock().expect("owner login machine");
            (machine.phase, machine.waiting)
        };
        if phase == OwnerLoginPhase::Waiting && waiting {
            report_machine(&started_shared);
            install_waiting_listeners(&started_shared);
        } else if matches!(phase, OwnerLoginPhase::Failed | OwnerLoginPhase::Verified) {
            report_machine(&started_shared);
        }
    });
    OwnerLoginAttemptHandle {
        shared: Some(shared),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ticket() -> OwnerLoginTicket {
        OwnerLoginTicket {
            authorize_url: "https://relay.example/auth".into(),
            state: "state-1".into(),
            message_origin: "https://relay.example".into(),
            expires_at: None,
        }
    }

    #[test]
    fn message_validation_requires_origin_source_type_state_and_code() {
        let expected = OwnerLoginCodeExpectation {
            origin: "https://relay.example".into(),
            source: Some(7),
            state: "state-1".into(),
        };
        let valid = OwnerLoginMessageEvent {
            origin: "https://relay.example".into(),
            source: Some(7),
            data: json!({"type": OWNER_LOGIN_CODE_TYPE, "state": "state-1", "code": "code"}),
        };
        assert_eq!(
            read_owner_login_code(&valid, &expected),
            Some(OwnerLoginCode {
                code: "code".into(),
                state: "state-1".into()
            })
        );
        let mut event = valid.clone();
        event.origin = "https://evil.example".into();
        assert_eq!(read_owner_login_code(&event, &expected), None);
        event = valid.clone();
        event.source = Some(8);
        assert_eq!(read_owner_login_code(&event, &expected), None);
        event = valid.clone();
        event.data = json!({"type": "other", "state": "state-1", "code": "code"});
        assert_eq!(read_owner_login_code(&event, &expected), None);
        event = valid.clone();
        event.data = json!({"type": OWNER_LOGIN_CODE_TYPE, "state": "other", "code": "code"});
        assert_eq!(read_owner_login_code(&event, &expected), None);
    }

    #[test]
    fn machine_drops_late_ticket_after_cancellation() {
        let (mut machine, _) = OwnerLoginAttemptMachine::new(true);
        machine.cancel();
        let effects = machine.start_finished(OwnerLoginResult::Ok(ticket()), false);
        assert_eq!(
            effects,
            vec![OwnerLoginEffect::DropTransaction {
                state: "state-1".into()
            }]
        );
    }

    #[test]
    fn machine_acknowledges_then_redeems_the_exact_code() {
        let (mut machine, _) = OwnerLoginAttemptMachine::new(true);
        machine.start_finished(OwnerLoginResult::Ok(ticket()), false);
        let effects = machine.message(
            &OwnerLoginMessageEvent {
                origin: "https://relay.example".into(),
                source: Some(3),
                data: json!({"type": OWNER_LOGIN_CODE_TYPE, "state":"state-1", "code":"once"}),
            },
            3,
        );
        assert_eq!(
            effects,
            vec![
                OwnerLoginEffect::Acknowledge {
                    state: "state-1".into(),
                    origin: "https://relay.example".into()
                },
                OwnerLoginEffect::Redeem {
                    code: "once".into(),
                    state: "state-1".into()
                }
            ]
        );
        assert_eq!(machine.phase, OwnerLoginPhase::Verifying);
    }
}
