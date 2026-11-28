//! Migration unit `u120a`: Chat plugin composition (`client/apply.ts`).
//!
//! The web plugin performs Cordis registration effects. The native crate keeps
//! the composition target-neutral here: exact registration declarations,
//! per-session caches, quota-notice ownership, settings mutation behavior,
//! scroll-position persistence, file/link routing decisions, and fork plans are
//! implemented in Rust, while shell/service objects are supplied through the
//! narrow host traits below by the GPUI composition layer.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::units::u115a::settings::{
    ChatSettings, CollapseTiming, FoldedReplies, LinkOpening, PerformanceUsageMode,
    TranscriptViewMode,
};

use dsh_util_workspace_path as workspace_path;
/// Exact service injection list exported by `apply.ts`.
pub const INJECT: [&str; 12] = [
    "slots",
    "sessions",
    "uiWorkspace",
    "uiSession",
    "uiConversation",
    "locale",
    "configForms",
    "connection",
    "remote",
    "remote.session",
    "sidebarRight",
    "fileDrag",
];

pub const LOCALE_NAMESPACE: &str = crate::units::u115a::locale::NS;
pub const LINK_OPENING_SETTINGS_ID: &str = "link-opening";
pub const TRANSCRIPT_VIEW_SETTINGS_ID: &str = "transcript-view";
pub const PERFORMANCE_USAGE_SETTINGS_ID: &str = "performance-usage";

/// All Chat-owned locale rows in `(language,key,message)` form, re-exported
/// from the canonical generated tables in [`crate::units::u115a::locales`].
pub fn locale_messages() -> &'static [(&'static str, &'static str, &'static str)] {
    crate::units::u115a::locales::MESSAGES.as_slice()
}

/// Static declaration of one slot registration. Registrations are effects in
/// the host; this value is the exact data that effect installs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SlotRegistration {
    pub name: &'static str,
    pub id: Option<&'static str>,
    pub order: Option<i32>,
    pub locale: Option<&'static str>,
    pub scope: &'static str,
    pub component: &'static str,
    pub children: Vec<SlotChild>,
    pub inject_face: Option<&'static str>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SlotChild {
    pub name: &'static str,
    pub kind: &'static str,
    pub scope: &'static str,
    pub inject_face: Option<&'static str>,
}

fn child(name: &'static str, kind: &'static str, scope: &'static str) -> SlotChild {
    SlotChild {
        name,
        kind,
        scope,
        inject_face: None,
    }
}

fn injected_child(
    name: &'static str,
    kind: &'static str,
    scope: &'static str,
    inject_face: &'static str,
) -> SlotChild {
    SlotChild {
        inject_face: Some(inject_face),
        ..child(name, kind, scope)
    }
}

/// Exact Chat slot registration graph, excluding feature-owned node renderers
/// and fence layers that are registered by their respective submodules.
pub fn slot_registrations() -> Vec<SlotRegistration> {
    vec![
        SlotRegistration {
            name: "settings.general.item",
            id: Some(TRANSCRIPT_VIEW_SETTINGS_ID),
            order: Some(12),
            locale: Some(LOCALE_NAMESPACE),
            scope: "root",
            component: "TranscriptViewRow",
            children: Vec::new(),
            inject_face: Some("TranscriptViewRowInjected"),
        },
        SlotRegistration {
            name: "settings.general.item",
            id: Some(LINK_OPENING_SETTINGS_ID),
            order: Some(17),
            locale: Some(LOCALE_NAMESPACE),
            scope: "root",
            component: "LinkOpeningRow",
            children: Vec::new(),
            inject_face: Some("LinkOpeningRowInjected"),
        },
        SlotRegistration {
            name: "settings.general.item",
            id: Some(PERFORMANCE_USAGE_SETTINGS_ID),
            order: Some(30),
            locale: Some(LOCALE_NAMESPACE),
            scope: "root",
            component: "PerformanceUsageRow",
            children: Vec::new(),
            inject_face: Some("PerformanceUsageRowInjected"),
        },
        SlotRegistration {
            name: "conversation.chat.flow",
            id: None,
            order: None,
            locale: Some(LOCALE_NAMESPACE),
            scope: "session",
            component: "ChatFlow",
            children: vec![injected_child(
                "conversation.chat.node",
                "keyed",
                "session",
                "CHAT_NODE_INJECT",
            )],
            inject_face: Some("ChatFlowDataInjected"),
        },
        SlotRegistration {
            name: "conversation.view",
            id: Some("chat"),
            order: Some(0),
            locale: Some(LOCALE_NAMESPACE),
            scope: "session",
            component: "ChatView",
            children: vec![
                injected_child(
                    "conversation.chat.flow",
                    "single",
                    "session",
                    "CHAT_FLOW_INJECT",
                ),
                child("conversation.chat.text-interaction", "keyed", "session"),
                child("conversation.chat.markdown.fence", "hoc", "session"),
                child("conversation.chat.aside", "single", "session"),
            ],
            inject_face: Some("ChatViewInjected"),
        },
        SlotRegistration {
            name: "conversation.chat.user.content",
            id: None,
            order: None,
            locale: Some(LOCALE_NAMESPACE),
            scope: "session",
            component: "UserContent",
            children: vec![child("conversation.chat.user.images", "single", "session")],
            inject_face: None,
        },
        SlotRegistration {
            name: "shell.overlay",
            id: Some("chat.quota-notice"),
            order: None,
            locale: Some(LOCALE_NAMESPACE),
            scope: "root",
            component: "QuotaNoticeHost",
            children: vec![child("shell.quota-notice", "chain", "root")],
            inject_face: Some("QuotaNoticeInjected"),
        },
        SlotRegistration {
            name: "conversation.composer.dock",
            id: Some("activity"),
            order: Some(0),
            locale: Some(LOCALE_NAMESPACE),
            scope: "session",
            component: "ActivityPill",
            children: Vec::new(),
            inject_face: Some("PerformanceUsageInjected"),
        },
        SlotRegistration {
            name: "conversation.composer.dock",
            id: Some("usage"),
            order: Some(1),
            locale: Some(LOCALE_NAMESPACE),
            scope: "session",
            component: "UsagePill",
            children: Vec::new(),
            inject_face: Some("PerformanceUsageInjected"),
        },
        SlotRegistration {
            name: "conversation.approval.detail",
            id: None,
            order: None,
            locale: None,
            scope: "session",
            component: "ApprovalCommand",
            children: Vec::new(),
            inject_face: None,
        },
    ]
}

/// Live quota failure notice published frame-wide.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuotaNoticeState {
    pub code: QuotaErrorCode,
    pub seq: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum QuotaErrorCode {
    Quota,
    AccountQuota,
}

impl QuotaErrorCode {
    pub fn parse(code: &str) -> Option<Self> {
        match code {
            "QUOTA" => Some(Self::Quota),
            "ACCOUNT_QUOTA" => Some(Self::AccountQuota),
            _ => None,
        }
    }
}

/// Process-wide quota notice owner. Each hold is an independent token, so a
/// stale release cannot close a newer hold; dismissal clears every hold.
#[derive(Default)]
pub struct QuotaNoticeCenter {
    state: Mutex<Option<QuotaNoticeState>>,
    holds: Mutex<HashSet<u64>>,
    next_notice_seq: Mutex<u64>,
    next_hold: Mutex<u64>,
}

impl QuotaNoticeCenter {
    pub fn snapshot(&self) -> Option<QuotaNoticeState> {
        *self.state.lock().expect("quota notice state poisoned")
    }

    pub fn has_holds(&self) -> bool {
        !self.holds.lock().expect("quota holds poisoned").is_empty()
    }

    /// Publish a live append-only quota failure unless a billing surface holds
    /// the current notice open. History replay must call this only for live
    /// appended `turn/end` errors.
    pub fn publish_failure(&self, error_code: &str) -> bool {
        let Some(code) = QuotaErrorCode::parse(error_code) else {
            return false;
        };
        if self.has_holds() {
            return false;
        }
        let mut next = self
            .next_notice_seq
            .lock()
            .expect("quota sequence poisoned");
        *next += 1;
        *self.state.lock().expect("quota notice state poisoned") =
            Some(QuotaNoticeState { code, seq: *next });
        true
    }

    /// Retain the live notice while a billing detail surface is open.
    pub fn keep_open(self: &Arc<Self>) -> QuotaNoticeHold {
        if self.snapshot().is_none() {
            return QuotaNoticeHold::detached();
        }
        let mut next = self.next_hold.lock().expect("quota hold sequence poisoned");
        *next += 1;
        let token = *next;
        self.holds
            .lock()
            .expect("quota holds poisoned")
            .insert(token);
        QuotaNoticeHold {
            center: Arc::downgrade(self),
            token: Some(token),
        }
    }

    pub fn dismiss(&self) {
        self.holds.lock().expect("quota holds poisoned").clear();
        *self.state.lock().expect("quota notice state poisoned") = None;
    }
}

pub struct QuotaNoticeHold {
    center: std::sync::Weak<QuotaNoticeCenter>,
    token: Option<u64>,
}

impl QuotaNoticeHold {
    fn detached() -> Self {
        Self {
            center: std::sync::Weak::new(),
            token: None,
        }
    }

    pub fn release(mut self) {
        if let (Some(center), Some(token)) = (self.center.upgrade(), self.token.take()) {
            center
                .holds
                .lock()
                .expect("quota holds poisoned")
                .remove(&token);
        }
    }
}

impl Drop for QuotaNoticeHold {
    fn drop(&mut self) {
        if let (Some(center), Some(token)) = (self.center.upgrade(), self.token.take()) {
            center
                .holds
                .lock()
                .expect("quota holds poisoned")
                .remove(&token);
        }
    }
}

/// Recognize exactly the live-event shape that publishes a quota notice.
pub fn live_quota_error_code<'a>(
    event_type: &str,
    change_kind: &str,
    reason: &'a Value,
) -> Option<&'a str> {
    if event_type != "turn/end" || change_kind != "append" {
        return None;
    }
    if reason.get("kind").and_then(Value::as_str) != Some("error") {
        return None;
    }
    let code = reason
        .get("error")
        .and_then(|error| error.get("code"))
        .and_then(Value::as_str)?;
    QuotaErrorCode::parse(code).map(|_| code)
}

/// Session-binding-scoped snapshot cache. Rust cannot retain a WeakMap keyed
/// by the TypeScript binding object across service boundaries; the binding key
/// is its opaque session id, and disposal of that binding removes the entry.
#[derive(Default)]
pub struct ChatSourceCache<T> {
    entries: HashMap<String, Arc<T>>,
}

impl<T> ChatSourceCache<T> {
    pub fn get_or_insert_with(
        &mut self,
        session_id: &str,
        create: impl FnOnce() -> Arc<T>,
    ) -> Arc<T> {
        self.entries
            .entry(session_id.to_owned())
            .or_insert_with(create)
            .clone()
    }

    pub fn remove(&mut self, session_id: &str) -> Option<Arc<T>> {
        self.entries.remove(session_id)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }
}

/// In-memory Chat scroll positions, deliberately not persisted across app runs.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ChatScrollPositions {
    positions: BTreeMap<String, Value>,
}

impl ChatScrollPositions {
    pub fn save(&mut self, session_id: &str, position: Option<Value>) {
        match position {
            Some(position) => {
                self.positions.insert(session_id.to_owned(), position);
            }
            None => {
                self.positions.remove(session_id);
            }
        }
    }

    pub fn read(&self, session_id: &str) -> Option<&Value> {
        self.positions.get(session_id)
    }
}

/// Product host operations needed by Chat view callbacks. Implementations are
/// supplied by the shell composition layer because their services belong to
/// other crates.
pub trait ChatHostActions {
    fn open_resource(&self, url: &str, line: Option<u64>);
    fn open_browser_tab(&self, url: &str);
    fn open_external_os(&self, url: &str);
    fn session_directory(&self, session_id: &str) -> Option<String>;
    /// Create the fork and return its child session id. Implementations may
    /// adapt an async service; composition calls this only after completion.
    fn fork_session(
        &self,
        session_id: &str,
        at_seq: u64,
        increase_title: bool,
    ) -> Result<String, String>;
    fn track_analytics(&self, event: &str, payload: Value);
    fn open_child_session(&self, child_session_id: &str);
}

/// Resolve a user-clicked file path exactly like the Web client: absolute
/// paths are retained; relative paths resolve against the session directory at
/// click time so pre-move transcript paths follow a moved session directory.
pub fn session_absolute_path(directory: Option<&str>, path: &str) -> String {
    workspace_path::resolve_workspace_path(directory, path)
}

/// `dsh-resource://file/session/<id>/<absolute path>` resource address,
/// including workspace-path Windows/UNC normalization and segment encoding.
pub fn file_resource_address(session_id: &str, directory: Option<&str>, path: &str) -> String {
    workspace_path::file_address_for(session_id, directory, path)
}

/// Files always open in the right sidebar; a line travels as navigation data,
/// not as part of the resource identity.
pub fn open_file_in_sidebar(
    host: &dyn ChatHostActions,
    session_id: &str,
    path: &str,
    line: Option<u64>,
) -> String {
    let directory = host.session_directory(session_id);
    let url = file_resource_address(session_id, directory.as_deref(), path);
    host.open_resource(&url, line);
    url
}

/// Route external links to the browser sidebar only when the persisted choice
/// is Sidebar and a browser tab implementation is registered.
pub fn open_external_link(
    host: &dyn ChatHostActions,
    link_opening: LinkOpening,
    browser_available: bool,
    url: &str,
) -> &'static str {
    if link_opening == LinkOpening::Sidebar && browser_available {
        host.open_browser_tab(url);
        "sidebar"
    } else {
        host.open_external_os(url);
        "external"
    }
}

/// Complete fork instruction including the analytics payload produced at click time.
#[derive(Clone, Debug, PartialEq)]
pub struct ForkAtPlan {
    pub parent_session_id: String,
    pub at_seq: u64,
    pub increase_title: bool,
    pub analytics: Value,
}

/// Derive branch analytics from turn-tail closing data, then fork and open the
/// child through host-supplied services.
pub fn fork_at_plan(
    parent_session_id: &str,
    at_seq: u64,
    parent_message_id: Option<&str>,
) -> ForkAtPlan {
    let mut analytics = json!({
        "click_position": "footer",
        "parent_session_id": parent_session_id,
    });
    if let Some(message_id) = parent_message_id {
        analytics["parent_message_id"] = Value::String(message_id.to_owned());
    }
    ForkAtPlan {
        parent_session_id: parent_session_id.to_owned(),
        at_seq,
        increase_title: true,
        analytics,
    }
}

pub fn perform_fork_at(host: &dyn ChatHostActions, plan: &ForkAtPlan) -> Result<(), String> {
    let child_id = host.fork_session(&plan.parent_session_id, plan.at_seq, plan.increase_title)?;
    let mut analytics = plan.analytics.clone();
    analytics["session_id"] = Value::String(child_id.clone());
    host.track_analytics("branch_session_click", analytics);
    host.open_child_session(&child_id);
    Ok(())
}

/// Settings state backing the three rows and link-opening pill behavior.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChatApplySettings {
    pub transcript_view: TranscriptViewMode,
    pub collapse_timing: CollapseTiming,
    pub folded_replies: FoldedReplies,
    pub performance_usage: PerformanceUsageMode,
    pub link_opening: LinkOpening,
}

impl ChatApplySettings {
    pub fn desktop_defaults() -> Self {
        Self {
            transcript_view: TranscriptViewMode::Standard,
            collapse_timing: CollapseTiming::default(),
            folded_replies: FoldedReplies::default(),
            performance_usage: PerformanceUsageMode::default(),
            link_opening: LinkOpening::default(),
        }
    }

    pub fn web_defaults() -> Self {
        Self {
            transcript_view: TranscriptViewMode::default(),
            ..Self::desktop_defaults()
        }
    }

    pub fn accept_saved(&mut self, settings: &ChatSettings, desktop: bool) {
        let default_mode = if desktop {
            TranscriptViewMode::Standard
        } else {
            TranscriptViewMode::default()
        };
        self.transcript_view =
            TranscriptViewMode::parse_saved(settings.transcript_view.as_deref(), default_mode);
        self.collapse_timing = settings.collapse_timing.unwrap_or_default();
        self.folded_replies = settings.folded_replies.unwrap_or_default();
        self.performance_usage = settings.performance_usage;
        self.link_opening = settings.link_opening;
    }
}

/// Native composition state shared by the registrations above.
pub struct ChatApply {
    pub quota_notices: Arc<QuotaNoticeCenter>,
    pub scroll_positions: ChatScrollPositions,
    pub settings: ChatApplySettings,
}

impl ChatApply {
    pub fn new(desktop: bool) -> Self {
        Self {
            quota_notices: Arc::new(QuotaNoticeCenter::default()),
            scroll_positions: ChatScrollPositions::default(),
            settings: if desktop {
                ChatApplySettings::desktop_defaults()
            } else {
                ChatApplySettings::web_defaults()
            },
        }
    }

    /// Apply a live quota event append; returns whether a new notice was published.
    pub fn process_live_event(&self, event_type: &str, change_kind: &str, reason: &Value) -> bool {
        live_quota_error_code(event_type, change_kind, reason)
            .is_some_and(|code| self.quota_notices.publish_failure(code))
    }
}

/// Runtime-facing composer dock entry. Cordis list-slot shadowing is keyed by
/// `id`; the lowest priority entry wins each id cell, and display order is the
/// winning entry's `order`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ComposerDockEntry {
    pub id: &'static str,
    pub order: i32,
    pub priority: i32,
    pub component: &'static str,
}

/// Built-in registrations exactly matching `apply.ts`: activity first, usage
/// second, both session scoped and injected with performance usage hooks.
pub fn builtin_composer_dock_entries() -> Vec<ComposerDockEntry> {
    vec![
        ComposerDockEntry {
            id: "activity",
            order: 0,
            priority: 0,
            component: "ActivityPill",
        },
        ComposerDockEntry {
            id: "usage",
            order: 1,
            priority: 0,
            component: "UsagePill",
        },
    ]
}

/// Resolve replacement-compatible winners for `conversation.composer.dock`.
/// A plugin registering the same id at a lower priority replaces the built-in
/// component without disturbing the other id; disposing that replacement lets
/// the next live priority winner surface again.
pub fn resolve_composer_dock_entries(
    entries: impl IntoIterator<Item = ComposerDockEntry>,
) -> Vec<ComposerDockEntry> {
    let mut ordered: Vec<(usize, ComposerDockEntry)> = entries.into_iter().enumerate().collect();
    ordered.sort_by_key(|(sequence, entry)| (entry.priority, entry.order, *sequence));
    let mut occupied = HashSet::new();
    let mut winners = Vec::new();
    for (_, entry) in ordered {
        if occupied.insert(entry.id) {
            winners.push(entry);
        }
    }
    winners.sort_by_key(|entry| entry.order);
    winners
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lower_priority_entry_replaces_only_the_matching_composer_pill_id() {
        let mut entries = builtin_composer_dock_entries();
        entries.push(ComposerDockEntry {
            id: "activity",
            order: 0,
            priority: -1,
            component: "PluginActivity",
        });
        let winners = resolve_composer_dock_entries(entries);
        assert_eq!(winners[0].component, "PluginActivity");
        assert_eq!(winners[1].component, "UsagePill");
        assert_eq!(winners.len(), 2);
    }

    #[test]
    fn stale_quota_hold_release_leaves_newer_hold() {
        let center = Arc::new(QuotaNoticeCenter::default());
        assert!(center.publish_failure("QUOTA"));
        let first = center.keep_open();
        center.dismiss();
        assert!(center.publish_failure("ACCOUNT_QUOTA"));
        let second = center.keep_open();
        first.release();
        assert!(center.has_holds());
        second.release();
        assert!(!center.has_holds());
    }

    #[test]
    fn file_addresses_resolve_relative_paths_at_click_time() {
        assert_eq!(
            file_resource_address("s", Some("/work/dir"), "src/main.rs"),
            "dsh-resource://file/session/s//work/dir/src/main.rs"
        );
    }

    #[test]
    fn fork_payload_contains_parent_message_only_when_available() {
        let with = fork_at_plan("p", 4, Some("m"));
        assert_eq!(with.analytics["parent_message_id"], "m");
        let without = fork_at_plan("p", 4, None);
        assert!(without.analytics.get("parent_message_id").is_none());
    }
}
