//! The one mode one share's owner explicitly grants this viewer page.
use super::store::SnapshotStore;
pub use crate::units::u049d::ViewerSessionMode;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::OnceLock;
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
fn store() -> &'static SnapshotStore<ViewerCapabilities> {
    static STORE: OnceLock<SnapshotStore<ViewerCapabilities>> = OnceLock::new();
    STORE.get_or_init(|| SnapshotStore::new(ViewerCapabilities::default()))
}
pub fn viewer_capabilities_store() -> SnapshotStore<ViewerCapabilities> {
    store().clone()
}
pub fn reset_viewer_capabilities() {
    store().set(ViewerCapabilities::default())
}
pub const PAGE_WIDE_REFUSALS: [&str; 3] =
    ["share-stopped", "share-expired", "viewer-not-authorized"];
pub const SESSION_MODES: [ViewerSessionMode; 2] =
    [ViewerSessionMode::View, ViewerSessionMode::Write];
pub fn read_session_mode(value: &Value) -> Option<ViewerSessionMode> {
    match value.as_str() {
        Some("view") | Some("fork-readonly") => Some(ViewerSessionMode::View),
        Some("write") => Some(ViewerSessionMode::Write),
        _ => None,
    }
}
fn read_text<'a>(source: Option<&'a serde_json::Map<String, Value>>, key: &str) -> Option<&'a str> {
    source?.get(key)?.as_str().filter(|value| !value.is_empty())
}
fn read_mode(capabilities: Option<&serde_json::Map<String, Value>>) -> ViewerCapabilities {
    let fork = capabilities
        .and_then(|caps| caps.get("fork"))
        .and_then(Value::as_object);
    let reason = read_text(capabilities, "sessionModeReason")
        .or_else(|| read_text(fork, "reason"))
        .map(str::to_owned);
    let reported = capabilities.and_then(|caps| caps.get("sessionMode"));
    let mode = reported
        .map(read_session_mode)
        .flatten()
        .unwrap_or(ViewerSessionMode::View);
    ViewerCapabilities {
        mode,
        reason,
        unconfirmed: None,
    }
}
pub fn read_viewer_capabilities(context: Option<&Value>) -> ViewerCapabilities {
    let Some(context) = context.and_then(Value::as_object) else {
        return ViewerCapabilities {
            mode: ViewerSessionMode::View,
            reason: None,
            unconfirmed: Some(true),
        };
    };
    let Some(capabilities) = context.get("capabilities").and_then(Value::as_object) else {
        return ViewerCapabilities {
            mode: ViewerSessionMode::View,
            reason: None,
            unconfirmed: Some(true),
        };
    };
    read_mode(Some(capabilities))
}
pub fn publish_viewer_capabilities(context: Option<&Value>) {
    store().set(read_viewer_capabilities(context))
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn reads_exact_tiers_and_unconfirmed() {
        assert_eq!(
            read_viewer_capabilities(Some(
                &json!({"capabilities":{"sessionMode":"write","sessionModeReason":"share-stopped"}})
            )),
            ViewerCapabilities {
                mode: ViewerSessionMode::Write,
                reason: Some("share-stopped".into()),
                unconfirmed: None
            }
        );
        assert!(read_viewer_capabilities(None).unconfirmed.unwrap());
        assert_eq!(
            read_viewer_capabilities(Some(
                &json!({"capabilities":{"sessionMode":"fork-readonly"}})
            ))
            .mode,
            ViewerSessionMode::View
        );
        assert_eq!(
            read_viewer_capabilities(Some(
                &json!({"capabilities":{"fork":{"allowed":false,"reason":"fork-not-permitted"}}})
            ))
            .reason
            .as_deref(),
            Some("fork-not-permitted")
        );
    }
}
