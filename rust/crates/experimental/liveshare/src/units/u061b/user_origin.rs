//! Read one durable operation's `user` source as one share-viewer principal.

use serde::{Deserialize, Serialize};
use serde_json::Value;
/// The durable author a shared message names: its subject and, when recorded, display name.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShareViewerAuthor {
    pub subject_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShareViewerUserOrigin {
    pub share_id: String,
    pub actor: ShareViewerAuthor,
}
fn text<'a>(obj: Option<&'a serde_json::Map<String, Value>>, key: &str) -> Option<&'a str> {
    obj?.get(key)?.as_str().filter(|v| !v.trim().is_empty())
}
/// Return the viewer principal only when the durable source is exactly a user source carrying a
/// complete share-viewer principal. Malformed or partial shapes never guess.
pub fn share_viewer_user_origin(value: Option<&Value>) -> Option<ShareViewerUserOrigin> {
    let source = value?.as_object()?;
    if source.get("kind").and_then(Value::as_str) != Some("user") {
        return None;
    }
    let principal = source.get("principal").and_then(Value::as_object)?;
    if principal.get("kind").and_then(Value::as_str) != Some("share-viewer") {
        return None;
    }
    let share_id = text(Some(principal), "shareId")?.to_owned();
    let actor = principal.get("actor").and_then(Value::as_object)?;
    let actor = ShareViewerAuthor {
        subject_id: text(Some(actor), "subjectId")?.to_owned(),
        display_name: text(Some(actor), "displayName").map(str::to_owned),
    };
    Some(ShareViewerUserOrigin { share_id, actor })
}

/// The durable share-viewer author, without exposing the share id to the Chat seat.
pub fn share_viewer_author(source: Option<&Value>) -> Option<ShareViewerAuthor> {
    share_viewer_user_origin(source).map(|origin| ShareViewerAuthor {
        subject_id: origin.actor.subject_id,
        display_name: origin.actor.display_name,
    })
}
/// The Relay-asserted subject behind a durable message source.
pub fn share_viewer_subject(source: Option<&Value>) -> Option<String> {
    share_viewer_author(source).map(|author| author.subject_id)
}
/// Resolve display copy in the oracle order: durable name, current reader display fallback, then id.
pub fn shared_session_origin_label(
    author: &ShareViewerAuthor,
    owner: &super::owner_display::OwnerDisplay,
    locale: dsh_ui_prelude::Locale,
) -> String {
    let shown = author
        .display_name
        .clone()
        .or_else(|| {
            (owner.subject_id.as_deref() == Some(author.subject_id.as_str()))
                .then(|| owner.display_name.clone())
                .flatten()
        })
        .unwrap_or_else(|| author.subject_id.clone());
    crate::units::u049a::liveshare_t(
        locale,
        "inputOrigin.sharedSession",
        &[("subjectId", &shown)],
    )
}
