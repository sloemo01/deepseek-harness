//! Viewer-page session binding, composer confinement, actions, and lifecycle ownership.

use std::collections::{BTreeMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use dsh_ui_prelude::Locale;

use crate::units::u049a::{liveshare_t, viewer_reason_text as inherited_viewer_reason_text};
use crate::units::u049d::ViewerSessionMode;

/// Owner-granted abilities this page holds for the share it presents.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ViewerCapabilities {
    pub mode: ViewerSessionMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unconfirmed: Option<bool>,
}

impl Default for ViewerCapabilities {
    fn default() -> Self {
        Self {
            mode: ViewerSessionMode::View,
            reason: None,
            unconfirmed: None,
        }
    }
}

/// Read viewer reason copy through the lane-local exact table adapter. The inherited generated
/// table currently carries one TypeScript `\u2019` escape literally; the oracle text is the
/// apostrophe it encodes, so this boundary corrects that representation without editing u049a.
fn viewer_reason_copy(locale: Locale, reason: &str) -> String {
    inherited_viewer_reason_text(locale, reason).replace("\\u2019", "\u{2019}")
}

/// Refusal codes that settle the page itself rather than one composer's write reach.
pub fn page_wide_refusal(code: &str) -> bool {
    matches!(
        code,
        "share-stopped" | "share-expired" | "viewer-not-authorized"
    )
}

fn read_text<'a>(source: &'a Value, key: &str) -> Option<&'a str> {
    source
        .get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
}

/// Read one tier a Host reported; withdrawn `fork-readonly` reads as `view`.
pub fn read_session_mode_value(value: &Value) -> Option<ViewerSessionMode> {
    match value.as_str() {
        Some("fork-readonly") | Some("view") => Some(ViewerSessionMode::View),
        Some("write") => Some(ViewerSessionMode::Write),
        _ => None,
    }
}

/// Read what one `/__liveshare/context` answer grants this page.
pub fn read_viewer_capabilities(context: &Value) -> ViewerCapabilities {
    let Some(capabilities) = context
        .get("capabilities")
        .filter(|value| value.is_object() || value.is_array())
    else {
        return ViewerCapabilities {
            unconfirmed: Some(true),
            ..ViewerCapabilities::default()
        };
    };
    let fork_reason = capabilities
        .get("fork")
        .filter(|value| value.is_object() || value.is_array())
        .and_then(|fork| read_text(fork, "reason"));
    let reason = read_text(capabilities, "sessionModeReason")
        .or(fork_reason)
        .map(str::to_owned);
    let mode = capabilities
        .get("sessionMode")
        .and_then(read_session_mode_value)
        .unwrap_or(ViewerSessionMode::View);
    ViewerCapabilities {
        mode,
        reason,
        unconfirmed: None,
    }
}

/// Snapshot-store-like page state owned by the one mounted viewer plugin.
#[derive(Clone, Debug, Default)]
pub struct ViewerPageState {
    pub capabilities: ViewerCapabilities,
    pub context_facts: BTreeMap<String, Value>,
    pub status_facts: BTreeMap<String, Value>,
    pub status: ViewerDisplayStatus,
}

/// Display states the viewer status banner consumes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ViewerDisplayStatus {
    Ready,
    #[default]
    Connecting,
    Offline,
    Invalid,
    Stopped,
    Expired,
    Reauthenticate,
    Unavailable,
}

/// Return the page stores to the state a page that read nothing holds.
pub fn reset_viewer_page_state(state: &mut ViewerPageState) {
    *state = ViewerPageState::default();
}

/// Which mount currently owns the process-local page stores. Replacement mounts increment it;
/// delayed teardown of an older mount compares before clearing.
pub static PAGE_LIFECYCLE: AtomicU64 = AtomicU64::new(0);

pub fn begin_viewer_page_lifecycle() -> u64 {
    PAGE_LIFECYCLE.fetch_add(1, Ordering::SeqCst) + 1
}

pub fn dispose_viewer_page_lifecycle(lifecycle: u64, state: &mut ViewerPageState) -> bool {
    if lifecycle != PAGE_LIFECYCLE.load(Ordering::SeqCst) {
        return false;
    }
    reset_viewer_page_state(state);
    true
}

/// UTF-8 `encodeURIComponent` for the return address.
pub fn encode_uri_component(value: &str) -> String {
    let mut encoded = String::new();
    for byte in value.as_bytes() {
        match byte {
            b'A'..=b'Z'
            | b'a'..=b'z'
            | b'0'..=b'9'
            | b'-'
            | b'_'
            | b'.'
            | b'!'
            | b'~'
            | b'*'
            | b'\''
            | b'('
            | b')' => encoded.push(*byte as char),
            byte => encoded.push_str(&format!("%{byte:02X}")),
        }
    }
    encoded
}

/// The Relay sign-in entry, preserving the viewer page path and query (and never a fragment).
pub fn viewer_sign_in_href(origin: &str, base_path: &str, pathname: &str, search: &str) -> String {
    let return_to = format!("{pathname}{search}");
    format!(
        "{origin}{base_path}/__liveshare/auth/start?returnTo={}",
        encode_uri_component(&return_to)
    )
}

/// Exact context endpoint the served viewer page reads.
pub fn viewer_context_url(base_path: &str, share_id: &str) -> String {
    format!(
        "{base_path}/__liveshare/context?shareId={}",
        encode_uri_component(share_id)
    )
}

/// Whether one listed Session is a branch this page created.
pub fn is_own_fork(row: &Value) -> bool {
    let lineage = row
        .get("projectionValues")
        .and_then(|values| values.get("forkLineage"));
    lineage.and_then(|lineage| lineage.get("origin")) == Some(&Value::String("fork".into()))
        && lineage.and_then(|lineage| lineage.get("authoredByViewer")) == Some(&Value::Bool(true))
}

/// Reason one Session's composer states while this page may not prompt it.
pub fn block_reason(
    is_source: bool,
    own_fork: bool,
    page: &ViewerCapabilities,
    locale: Locale,
) -> String {
    if page.unconfirmed == Some(true) {
        return viewer_reason_copy(locale, "unconfirmed");
    }
    if let Some(reason) = &page.reason
        && page_wide_refusal(reason)
    {
        return viewer_reason_copy(locale, reason);
    }
    if !is_source && own_fork {
        return viewer_reason_copy(
            locale,
            page.reason.as_deref().unwrap_or("fork-not-permitted"),
        );
    }
    if is_source && page.mode == ViewerSessionMode::Write {
        return liveshare_t(locale, "viewer.writeUnavailableNote", &[]);
    }
    liveshare_t(locale, "viewer.readonlyNote", &[])
}

/// One composer write operation after evaluating the session list and access snapshot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ComposerBlockWrite {
    pub session_id: String,
    /// `None` clears the block for a promptable Session; `Some` is the localized refusal.
    pub block_reason: Option<String>,
}

/// Complete deterministic result of one sync pass. `tracked` includes addressed Sessions even
/// when their scope has no conversation face, so disposal can clear blocks they later expose.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ComposerSyncOutcome {
    pub tracked: Vec<String>,
    pub writes: Vec<ComposerBlockWrite>,
}

/// Ordered row input: session-list stores preserve insertion order for non-integer ids.
pub type ViewerSessionListRow = (String, Value);

/// Address exactly the source Session, the retained main-view Session, and this page's own forks.
pub fn addressed_viewer_sessions(
    source_session_id: &str,
    rows: &[ViewerSessionListRow],
) -> Vec<String> {
    let mut addressed = vec![source_session_id.to_owned()];
    if let Some((current, _)) = rows.iter().find(|(_, row)| {
        row.get("retainedBy")
            .and_then(|retained| retained.get("mainView"))
            .and_then(Value::as_u64)
            .unwrap_or(0)
            > 0
    }) && !addressed.contains(current)
    {
        addressed.push(current.clone());
    }
    for (id, row) in rows {
        if is_own_fork(row) && !addressed.contains(id) {
            addressed.push(id.clone());
        }
    }
    addressed
}

/// Pure form of the plugin's `syncBlocks`: promptable Sessions clear, unpromptable Sessions
/// state the page reason, and rows outside the addressed set are never scoped/materialized.
pub fn sync_viewer_composer_blocks(
    source_session_id: &str,
    rows: &[ViewerSessionListRow],
    prompt_allowed: impl Fn(&str) -> bool,
    conversation_available: impl Fn(&str) -> bool,
    capabilities: &ViewerCapabilities,
    locale: Locale,
) -> ComposerSyncOutcome {
    let row_by_id: BTreeMap<_, _> = rows.iter().cloned().collect();
    let mut outcome = ComposerSyncOutcome::default();
    for session_id in addressed_viewer_sessions(source_session_id, rows) {
        outcome.tracked.push(session_id.clone());
        if !conversation_available(&session_id) {
            continue;
        }
        let reason = if prompt_allowed(&session_id) {
            None
        } else {
            let row = row_by_id.get(&session_id).cloned().unwrap_or(Value::Null);
            Some(block_reason(
                session_id == source_session_id,
                is_own_fork(&row),
                capabilities,
                locale,
            ))
        };
        outcome.writes.push(ComposerBlockWrite {
            session_id,
            block_reason: reason,
        });
    }
    outcome
}

/// Facts from which the page's one status derives. Keys use the browser store's camelCase names;
/// values are absent until a read states them, and an explicit browser `undefined` is a removal.
pub type ViewerStatusFacts = BTreeMap<String, Value>;

/// Derive the state the page states, in the exact precedence of `viewer-status.ts`.
pub fn read_viewer_status(facts: &ViewerStatusFacts) -> ViewerDisplayStatus {
    if facts.get("notFound") == Some(&Value::Bool(true)) {
        return ViewerDisplayStatus::Invalid;
    }
    match facts.get("reason").and_then(Value::as_str) {
        Some("share-stopped") => return ViewerDisplayStatus::Stopped,
        Some("share-expired") => return ViewerDisplayStatus::Expired,
        _ => {}
    }
    if facts.get("unauthenticated") == Some(&Value::Bool(true)) {
        return ViewerDisplayStatus::Reauthenticate;
    }
    if facts.get("ownerOnline") == Some(&Value::Bool(false))
        || facts.get("feedFailed") == Some(&Value::Bool(true))
    {
        return ViewerDisplayStatus::Offline;
    }
    if facts.get("unreachable") == Some(&Value::Bool(true)) {
        return ViewerDisplayStatus::Unavailable;
    }
    if facts.get("unconfirmed") == Some(&Value::Bool(true)) {
        return ViewerDisplayStatus::Connecting;
    }
    ViewerDisplayStatus::Ready
}

/// Merge facts one read stated. `None` is the browser's explicit `undefined`: it clears the key.
pub fn note_viewer_status_facts(
    state: &mut ViewerPageState,
    facts: impl IntoIterator<Item = (&'static str, Option<Value>)>,
) {
    for (key, value) in facts {
        match value {
            Some(value) => {
                state.status_facts.insert(key.to_owned(), value);
            }
            None => {
                state.status_facts.remove(key);
            }
        }
    }
    state.status = read_viewer_status(&state.status_facts);
}

/// Publish the offline fact a connection generation states. Connecting states no new fact.
pub fn note_viewer_connection_state(
    state: &mut ViewerPageState,
    connection: ViewerConnectionState,
) {
    if let Some(feed_failed) = connection_feed_failed(connection) {
        note_viewer_status_facts(state, [("feedFailed", Some(Value::Bool(feed_failed)))]);
    }
}

/// One settled same-origin JSON read. The transport adapter owns same-origin credentials,
/// the accept header, page cancellation, and the viewer read deadline.
#[derive(Clone, Debug, PartialEq)]
pub enum ViewerJsonAnswer {
    Readable(Value),
    Refused(u16),
    Unreadable,
}

/// Narrow JSON transport used by the page's context/health reads.
#[async_trait]
pub trait ViewerJsonTransport: Send + Sync {
    async fn read_json(&self, url: &str) -> ViewerJsonAnswer;
}

/// Newest-read-wins context reader. Advancing the generation retires every earlier in-flight
/// answer, including one a replaced page left behind.
pub struct ViewerContextController<T> {
    pub transport: T,
    pub state: Arc<Mutex<ViewerPageState>>,
    generation: Arc<AtomicU64>,
}

impl<T: ViewerJsonTransport> ViewerContextController<T> {
    pub fn new(transport: T) -> Self {
        Self {
            transport,
            state: Arc::new(Mutex::new(ViewerPageState::default())),
            generation: Arc::new(AtomicU64::new(0)),
        }
    }

    pub fn reset(&self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
        reset_viewer_page_state(&mut self.state.lock().expect("viewer page state poisoned"));
    }

    /// Read the share answer and optional build facts. Only the newest generation publishes.
    /// Rust's native transport supplies cancellation/deadline semantics; this state machine owns
    /// the exact status fact precedence, capability publication, and fact extraction.
    pub async fn read_context(&self, base_path: &str, share_id: &str) {
        let generation = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        let share_url = viewer_context_url(base_path, share_id);
        let health_url = format!("{base_path}/health");
        let (share, build) = futures::join!(
            self.transport.read_json(&share_url),
            self.transport.read_json(&health_url),
        );
        if self.generation.load(Ordering::SeqCst) != generation {
            return;
        }
        let mut state = self.state.lock().expect("viewer page state poisoned");
        let answer = match &share {
            ViewerJsonAnswer::Readable(body) if body.is_object() => Some(body),
            _ => None,
        };
        let capabilities = answer
            .and_then(|body| body.get("capabilities"))
            .filter(|value| value.is_object() || value.is_array());
        let readable = capabilities.is_some();
        state.capabilities =
            answer
                .map(read_viewer_capabilities)
                .unwrap_or_else(|| ViewerCapabilities {
                    unconfirmed: Some(true),
                    ..ViewerCapabilities::default()
                });
        let mut notes = vec![
            ("unconfirmed", Some(Value::Bool(!readable))),
            (
                "notFound",
                Some(Value::Bool(matches!(share, ViewerJsonAnswer::Refused(404)))),
            ),
            (
                "unauthenticated",
                Some(Value::Bool(matches!(share, ViewerJsonAnswer::Refused(401)))),
            ),
            (
                "unreachable",
                Some(Value::Bool(matches!(share, ViewerJsonAnswer::Unreadable))),
            ),
        ];
        if let Some(capabilities) = capabilities {
            if let Some(online) = capabilities.get("online").and_then(Value::as_bool) {
                notes.push(("ownerOnline", Some(Value::Bool(online))));
            }
            // A readable answer explicitly clears every fact it replaces; `reason` clears even when
            // the answer carries no reason, matching the browser object's explicit undefined.
            notes.push(("feedFailed", Some(Value::Bool(false))));
            notes.push((
                "reason",
                read_text(capabilities, "sessionModeReason")
                    .map(|reason| Value::String(reason.to_owned())),
            ));
            notes.push(("unauthenticated", Some(Value::Bool(false))));
            notes.push(("notFound", Some(Value::Bool(false))));
            notes.push(("unreachable", Some(Value::Bool(false))));
        }
        note_viewer_status_facts(&mut state, notes);

        if let Some(answer) = answer {
            let owner = read_text(answer, "ownerDisplayName")
                .or_else(|| capabilities.and_then(|caps| read_text(caps, "ownerDisplayName")));
            let owner_subject = read_text(answer, "ownerSubjectId");
            let version = read_text(answer, "dshVersion");
            let viewer = answer.get("viewer").filter(|value| value.is_object());
            let viewer_subject = viewer.and_then(|viewer| read_text(viewer, "subjectId"));
            let viewer_name = viewer.and_then(|viewer| read_text(viewer, "displayName"));
            for (key, value) in [
                ("owner", owner),
                ("ownerSubjectId", owner_subject),
                ("dshVersion", version),
                ("viewerSubjectId", viewer_subject),
                ("viewerDisplayName", viewer_name),
            ] {
                if let Some(value) = value {
                    state
                        .context_facts
                        .insert(key.to_owned(), Value::String(value.to_owned()));
                }
            }
        }
        if let ViewerJsonAnswer::Readable(build) = build {
            let relay = read_text(&build, "release_id").or_else(|| read_text(&build, "git_sha"));
            if let Some(relay) = relay {
                state
                    .context_facts
                    .insert("relay".to_owned(), Value::String(relay.to_owned()));
            }
        }
    }
}

/// Session-scoped composer block registry. `set_block(session, None)` is exactly the browser
/// `blocks.set(session, undefined)`: it clears the block rather than writing empty copy.
pub trait ViewerComposerBlockSink: Send + Sync {
    fn set_block(&self, session_id: &str, reason: Option<String>);
}

/// Narrow scope resolver. Reading a scope may materialize it in the owning client, so callers
/// resolve only ids already selected by [`addressed_viewer_sessions`].
pub trait ViewerConversationScopes: Send + Sync {
    fn conversation(&self, session_id: &str) -> Option<Arc<dyn ViewerComposerBlockSink>>;
}

/// Stateful owner of the composer-confinement effect. The native shell calls `publish` from its
/// session-list, capability-store, and prompt-access subscriptions; this object owns the exact
/// addressed set and guarantees disposal clears every block it raised, including scopes that did
/// not yet expose a conversation when they were first tracked.
pub struct ViewerComposerSynchronizer {
    pub source_session_id: String,
    pub capabilities: ViewerCapabilities,
    pub locale: Locale,
    tracked: Mutex<HashSet<String>>,
}

impl ViewerComposerSynchronizer {
    pub fn new(
        source_session_id: impl Into<String>,
        capabilities: ViewerCapabilities,
        locale: Locale,
    ) -> Self {
        Self {
            source_session_id: source_session_id.into(),
            capabilities,
            locale,
            tracked: Mutex::new(HashSet::new()),
        }
    }

    pub fn tracked(&self) -> Vec<String> {
        let mut tracked: Vec<_> = self
            .tracked
            .lock()
            .expect("composer tracked sessions poisoned")
            .iter()
            .cloned()
            .collect();
        tracked.sort();
        tracked
    }

    /// Evaluate the complete session list and write every exposed conversation's block.
    pub fn publish<S: ViewerConversationScopes + ?Sized>(
        &self,
        rows: &[ViewerSessionListRow],
        prompt_allowed: impl Fn(&str) -> bool,
        scopes: &S,
    ) -> ComposerSyncOutcome {
        let outcome = sync_viewer_composer_blocks(
            &self.source_session_id,
            rows,
            &prompt_allowed,
            |session_id| scopes.conversation(session_id).is_some(),
            &self.capabilities,
            self.locale,
        );
        {
            let mut tracked = self
                .tracked
                .lock()
                .expect("composer tracked sessions poisoned");
            tracked.extend(outcome.tracked.iter().cloned());
        }
        for write in &outcome.writes {
            if let Some(conversation) = scopes.conversation(&write.session_id) {
                conversation.set_block(&write.session_id, write.block_reason.clone());
            }
        }
        outcome
    }

    /// Dispose the page effect: clear every tracked block without widening the set now.
    pub fn dispose<S: ViewerConversationScopes + ?Sized>(&self, scopes: &S) {
        let tracked: Vec<String> = self
            .tracked
            .lock()
            .expect("composer tracked sessions poisoned")
            .iter()
            .cloned()
            .collect();
        for session_id in tracked {
            if let Some(conversation) = scopes.conversation(&session_id) {
                conversation.set_block(&session_id, None);
            }
        }
        self.tracked
            .lock()
            .expect("composer tracked sessions poisoned")
            .clear();
    }
}

/// Narrow opening seam supplied by the owner of `viewer-session.ts` in the native composition.
/// It resolves workspace/session binding and selection side effects; this plugin only states when
/// opening is appropriate and owns no workspace mutation itself.
#[async_trait]
pub trait ViewerSharedSessionOpener: Send + Sync {
    async fn open_shared_session(&self, target: &ViewerPageTarget) -> Result<(), String>;
}

/// Actions the page status banner offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewerStatusAction {
    Reload,
    SignIn,
    Directory,
    Retry,
}

/// Navigation/side effect selected by one status action. Retry deliberately carries no URL:
/// it re-reads the share context through the owning controller.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ViewerPageActionEffect {
    Reload,
    Navigate(String),
    RefreshContext,
}

/// Facts the served document publishes as `__DSH_LIVESHARE_VIEWER__`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ViewerPageTarget {
    pub share_id: String,
    pub session_id: String,
    pub base_path: String,
}

/// Perform the action one state offers, as a platform-neutral effect.
pub fn viewer_status_action_effect(
    action: ViewerStatusAction,
    target: &ViewerPageTarget,
    origin: &str,
    pathname: &str,
    search: &str,
) -> ViewerPageActionEffect {
    match action {
        ViewerStatusAction::Reload => ViewerPageActionEffect::Reload,
        ViewerStatusAction::SignIn => ViewerPageActionEffect::Navigate(viewer_sign_in_href(
            origin,
            &target.base_path,
            pathname,
            search,
        )),
        ViewerStatusAction::Directory => {
            ViewerPageActionEffect::Navigate(format!("{origin}{}/", target.base_path))
        }
        ViewerStatusAction::Retry => ViewerPageActionEffect::RefreshContext,
    }
}

/// Connection states in the client connection layer's vocabulary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewerConnectionState {
    Connected,
    Connecting,
    Disconnected,
}

/// A lost carrier is offline until a generation is connected again; connecting does not clear it.
pub fn connection_feed_failed(state: ViewerConnectionState) -> Option<bool> {
    match state {
        ViewerConnectionState::Connected => Some(false),
        ViewerConnectionState::Disconnected => Some(true),
        ViewerConnectionState::Connecting => None,
    }
}

/// Cleanup operations for every composer block this page raised.
pub fn clear_tracked_composer_blocks(tracked: &HashSet<String>) -> Vec<ComposerBlockWrite> {
    let mut tracked: Vec<_> = tracked.iter().cloned().collect();
    tracked.sort();
    tracked
        .into_iter()
        .map(|session_id| ComposerBlockWrite {
            session_id,
            block_reason: None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn sign_in_href_keeps_query_and_base_path() {
        assert_eq!(
            viewer_sign_in_href(
                "https://relay.example.test",
                "/team/liveshare",
                "/team/liveshare/",
                "?shareId=e8HUU7dYsW7Y&review=1"
            ),
            "https://relay.example.test/team/liveshare/__liveshare/auth/start?returnTo=%2Fteam%2Fliveshare%2F%3FshareId%3De8HUU7dYsW7Y%26review%3D1"
        );
    }

    #[test]
    fn own_fork_requires_origin_and_viewer_authorship() {
        assert!(is_own_fork(
            &json!({"projectionValues":{"forkLineage":{"origin":"fork","authoredByViewer":true}}})
        ));
        assert!(!is_own_fork(
            &json!({"projectionValues":{"forkLineage":{"origin":"fork","authoredByViewer":false}}})
        ));
        assert!(!is_own_fork(
            &json!({"projectionValues":{"forkLineage":{"origin":"source","authoredByViewer":true}}})
        ));
    }

    #[test]
    fn context_capabilities_default_closed_and_unconfirmed() {
        assert_eq!(
            read_viewer_capabilities(&Value::Null).unconfirmed,
            Some(true)
        );
        let caps = read_viewer_capabilities(
            &json!({"capabilities":{"sessionMode":"write","sessionModeReason":"share-stopped"}}),
        );
        assert_eq!(caps.mode, ViewerSessionMode::Write);
        assert_eq!(caps.reason.as_deref(), Some("share-stopped"));
        assert_eq!(caps.unconfirmed, None);
        assert_eq!(
            read_viewer_capabilities(&json!({"capabilities":{"sessionMode":"future"}})).mode,
            ViewerSessionMode::View
        );
        // JavaScript `typeof` treats arrays as objects here; an array-shaped capabilities field is
        // therefore a readable empty record, not an unconfirmed answer.
        let array_capabilities = read_viewer_capabilities(&json!({"capabilities":[]}));
        assert_eq!(array_capabilities.mode, ViewerSessionMode::View);
        assert_eq!(array_capabilities.unconfirmed, None);
    }

    #[test]
    fn block_reason_priority_matches_page_rules() {
        let unconfirmed = ViewerCapabilities {
            unconfirmed: Some(true),
            ..Default::default()
        };
        assert_eq!(
            block_reason(true, false, &unconfirmed, Locale::En),
            "This share\u{2019}s current state could not be confirmed; it stays read-only until it is"
        );
        let stopped = ViewerCapabilities {
            reason: Some("share-stopped".into()),
            ..Default::default()
        };
        assert_eq!(
            block_reason(true, false, &stopped, Locale::Zh),
            "分享已停止"
        );
        let write = ViewerCapabilities {
            mode: ViewerSessionMode::Write,
            ..Default::default()
        };
        assert_eq!(
            block_reason(true, false, &write, Locale::En),
            "The owner granted writing, but this session cannot be driven right now; sending becomes available once it is prepared."
        );
        let fork = ViewerCapabilities::default();
        assert_eq!(
            block_reason(false, true, &fork, Locale::Zh),
            "分享者未允许分支此会话"
        );
    }

    #[test]
    fn sync_addresses_source_main_view_and_own_forks_only() {
        let rows = vec![
            ("shared".into(), json!({"id":"shared"})),
            ("other".into(), json!({"id":"other"})),
            (
                "current".into(),
                json!({"id":"current","retainedBy":{"mainView":1}}),
            ),
            (
                "child".into(),
                json!({"id":"child","projectionValues":{"forkLineage":{"origin":"fork","authoredByViewer":true}}}),
            ),
        ];
        assert_eq!(
            addressed_viewer_sessions("shared", &rows),
            vec!["shared", "current", "child"]
        );
        let outcome = sync_viewer_composer_blocks(
            "shared",
            &rows,
            |id| id == "child",
            |_| true,
            &ViewerCapabilities::default(),
            Locale::En,
        );
        assert_eq!(outcome.tracked, vec!["shared", "current", "child"]);
        assert_eq!(
            outcome
                .writes
                .iter()
                .find(|write| write.session_id == "child")
                .unwrap()
                .block_reason,
            None
        );
        assert!(
            outcome
                .writes
                .iter()
                .find(|write| write.session_id == "shared")
                .unwrap()
                .block_reason
                .is_some()
        );
    }

    struct MemoryBlocks {
        writes: Mutex<Vec<(String, Option<String>)>>,
    }

    impl ViewerComposerBlockSink for MemoryBlocks {
        fn set_block(&self, session_id: &str, reason: Option<String>) {
            self.writes
                .lock()
                .unwrap()
                .push((session_id.to_owned(), reason));
        }
    }

    struct MemoryScopes {
        conversations: BTreeMap<String, Arc<MemoryBlocks>>,
    }

    impl ViewerConversationScopes for MemoryScopes {
        fn conversation(&self, session_id: &str) -> Option<Arc<dyn ViewerComposerBlockSink>> {
            self.conversations
                .get(session_id)
                .map(|blocks| blocks.clone() as Arc<dyn ViewerComposerBlockSink>)
        }
    }

    #[test]
    fn synchronizer_writes_and_disposes_only_tracked_exposed_scopes() {
        let shared_blocks = Arc::new(MemoryBlocks {
            writes: Mutex::new(vec![]),
        });
        let child_blocks = Arc::new(MemoryBlocks {
            writes: Mutex::new(vec![]),
        });
        let scopes = MemoryScopes {
            conversations: [
                ("shared".to_owned(), shared_blocks.clone()),
                ("child".to_owned(), child_blocks.clone()),
            ]
            .into_iter()
            .collect(),
        };
        let rows = vec![
            ("shared".into(), json!({"id":"shared"})),
            (
                "child".into(),
                json!({"id":"child","projectionValues":{"forkLineage":{"origin":"fork","authoredByViewer":true}}}),
            ),
        ];
        let synchronizer =
            ViewerComposerSynchronizer::new("shared", ViewerCapabilities::default(), Locale::En);
        synchronizer.publish(&rows, |id| id == "child", &scopes);
        assert_eq!(synchronizer.tracked(), vec!["child", "shared"]);
        assert_eq!(shared_blocks.writes.lock().unwrap().len(), 1);
        assert_eq!(child_blocks.writes.lock().unwrap()[0].1, None);
        synchronizer.dispose(&scopes);
        assert_eq!(shared_blocks.writes.lock().unwrap()[1].1, None);
        assert_eq!(child_blocks.writes.lock().unwrap()[1].1, None);
        assert!(synchronizer.tracked().is_empty());
    }

    #[test]
    fn viewer_status_precedence_matches_the_page_state_machine() {
        let mut facts = ViewerStatusFacts::new();
        facts.insert("unreachable".into(), Value::Bool(true));
        facts.insert("unconfirmed".into(), Value::Bool(true));
        assert_eq!(read_viewer_status(&facts), ViewerDisplayStatus::Unavailable);
        facts.insert("ownerOnline".into(), Value::Bool(false));
        assert_eq!(read_viewer_status(&facts), ViewerDisplayStatus::Offline);
        facts.insert("unauthenticated".into(), Value::Bool(true));
        assert_eq!(
            read_viewer_status(&facts),
            ViewerDisplayStatus::Reauthenticate
        );
        facts.insert("reason".into(), Value::String("share-stopped".into()));
        assert_eq!(read_viewer_status(&facts), ViewerDisplayStatus::Stopped);
        facts.insert("notFound".into(), Value::Bool(true));
        assert_eq!(read_viewer_status(&facts), ViewerDisplayStatus::Invalid);
    }

    #[test]
    fn actions_and_connection_states_match_the_page_contract() {
        let target = ViewerPageTarget {
            share_id: "share-1".into(),
            session_id: "s".into(),
            base_path: "/team".into(),
        };
        assert_eq!(
            viewer_status_action_effect(
                ViewerStatusAction::Directory,
                &target,
                "https://r",
                "/",
                ""
            ),
            ViewerPageActionEffect::Navigate("https://r/team/".into())
        );
        assert_eq!(
            viewer_status_action_effect(ViewerStatusAction::Retry, &target, "https://r", "/", ""),
            ViewerPageActionEffect::RefreshContext
        );
        assert_eq!(
            connection_feed_failed(ViewerConnectionState::Connected),
            Some(false)
        );
        assert_eq!(
            connection_feed_failed(ViewerConnectionState::Disconnected),
            Some(true)
        );
        assert_eq!(
            connection_feed_failed(ViewerConnectionState::Connecting),
            None
        );
    }

    struct FakeJsonTransport {
        share: ViewerJsonAnswer,
        build: ViewerJsonAnswer,
    }

    #[async_trait]
    impl ViewerJsonTransport for FakeJsonTransport {
        async fn read_json(&self, url: &str) -> ViewerJsonAnswer {
            if url.contains("/health") {
                self.build.clone()
            } else {
                self.share.clone()
            }
        }
    }

    #[tokio::test]
    async fn context_read_publishes_capabilities_facts_status_and_build() {
        let controller = ViewerContextController::new(FakeJsonTransport {
            share: ViewerJsonAnswer::Readable(json!({
                "ownerDisplayName":"Owner",
                "ownerSubjectId":"owner-subject",
                "dshVersion":"1.2.3",
                "viewer":{"subjectId":"viewer-subject","displayName":"Viewer"},
                "capabilities":{
                    "sessionMode":"write",
                    "sessionModeReason":"share-stopped",
                    "online":false
                }
            })),
            build: ViewerJsonAnswer::Readable(json!({"release_id":"relay-release"})),
        });
        controller.read_context("/team", "share with spaces").await;
        let state = controller.state.lock().unwrap().clone();
        assert_eq!(state.capabilities.mode, ViewerSessionMode::Write);
        assert_eq!(state.capabilities.reason.as_deref(), Some("share-stopped"));
        assert_eq!(state.status, ViewerDisplayStatus::Stopped);
        assert_eq!(
            state.status_facts.get("ownerOnline"),
            Some(&Value::Bool(false))
        );
        assert_eq!(
            state.status_facts.get("unconfirmed"),
            Some(&Value::Bool(false))
        );
        assert_eq!(state.context_facts.get("owner"), Some(&json!("Owner")));
        assert_eq!(
            state.context_facts.get("viewerSubjectId"),
            Some(&json!("viewer-subject"))
        );
        assert_eq!(
            state.context_facts.get("relay"),
            Some(&json!("relay-release"))
        );
    }

    #[tokio::test]
    async fn context_refusals_keep_unconfirmed_and_state_their_status() {
        let controller = ViewerContextController::new(FakeJsonTransport {
            share: ViewerJsonAnswer::Refused(404),
            build: ViewerJsonAnswer::Unreadable,
        });
        controller.read_context("", "missing").await;
        let state = controller.state.lock().unwrap().clone();
        assert_eq!(state.capabilities.unconfirmed, Some(true));
        assert_eq!(state.status, ViewerDisplayStatus::Invalid);
        assert_eq!(state.status_facts.get("notFound"), Some(&Value::Bool(true)));
    }
}
