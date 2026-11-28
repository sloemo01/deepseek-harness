//! Viewer-page status facts and derivation.
use super::store::SnapshotStore;
use serde::{Deserialize, Serialize};
use std::sync::OnceLock;
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ViewerStatus {
    Ready,
    Invalid,
    Offline,
    Stopped,
    Expired,
    Reauthenticate,
    Unavailable,
    Connecting,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewerStatusFacts {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_online: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unconfirmed: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unauthenticated: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feed_failed: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unreachable: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_found: Option<bool>,
}
pub fn read_viewer_status(facts: &ViewerStatusFacts) -> ViewerStatus {
    if facts.not_found == Some(true) {
        return ViewerStatus::Invalid;
    }
    match facts.reason.as_deref() {
        Some("share-stopped") => return ViewerStatus::Stopped,
        Some("share-expired") => return ViewerStatus::Expired,
        _ => {}
    }
    if facts.unauthenticated == Some(true) {
        return ViewerStatus::Reauthenticate;
    }
    if facts.owner_online == Some(false) || facts.feed_failed == Some(true) {
        return ViewerStatus::Offline;
    }
    if facts.unreachable == Some(true) {
        return ViewerStatus::Unavailable;
    }
    if facts.unconfirmed == Some(true) {
        return ViewerStatus::Connecting;
    }
    ViewerStatus::Ready
}
fn facts_store() -> &'static SnapshotStore<ViewerStatusFacts> {
    static S: OnceLock<SnapshotStore<ViewerStatusFacts>> = OnceLock::new();
    S.get_or_init(|| SnapshotStore::new(ViewerStatusFacts::default()))
}
fn status_store() -> &'static SnapshotStore<ViewerStatus> {
    static S: OnceLock<SnapshotStore<ViewerStatus>> = OnceLock::new();
    S.get_or_init(|| SnapshotStore::new(ViewerStatus::Connecting))
}
pub fn viewer_status_facts_store() -> SnapshotStore<ViewerStatusFacts> {
    facts_store().clone()
}
pub fn viewer_status_store() -> SnapshotStore<ViewerStatus> {
    status_store().clone()
}
pub fn reset_viewer_status() {
    facts_store().set(ViewerStatusFacts::default());
    status_store().set(ViewerStatus::Connecting)
}
pub fn note_viewer_status_facts(facts: ViewerStatusFacts) {
    let current = facts_store().get_snapshot();
    let next = ViewerStatusFacts {
        owner_online: facts.owner_online.or(current.owner_online),
        reason: facts.reason.or(current.reason),
        unconfirmed: facts.unconfirmed.or(current.unconfirmed),
        unauthenticated: facts.unauthenticated.or(current.unauthenticated),
        feed_failed: facts.feed_failed.or(current.feed_failed),
        unreachable: facts.unreachable.or(current.unreachable),
        not_found: facts.not_found.or(current.not_found),
    };
    status_store().set(read_viewer_status(&next));
    facts_store().set(next);
}
