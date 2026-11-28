//! Read share context and publish viewer-facing facts.
use super::{
    owner_display::{OwnerDisplay, remember_owner_display},
    store::SnapshotStore,
    viewer_capabilities::publish_viewer_capabilities,
    viewer_status::{ViewerStatusFacts, note_viewer_status_facts, reset_viewer_status},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::{
    OnceLock,
    atomic::{AtomicU64, Ordering},
};
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShareFacts {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_online: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_display_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_subject_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub viewer_subject_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inline_version: Option<String>,
}
fn facts_store() -> &'static SnapshotStore<ShareFacts> {
    static S: OnceLock<SnapshotStore<ShareFacts>> = OnceLock::new();
    S.get_or_init(|| SnapshotStore::new(ShareFacts::default()))
}
pub fn share_facts_store() -> SnapshotStore<ShareFacts> {
    facts_store().clone()
}
pub enum JsonAnswer {
    Ok(Value),
    Http(u16),
    Unreachable,
}
pub async fn read_json(url: &str, timeout_ms: u64) -> JsonAnswer {
    let client = match reqwest::Client::builder()
        .timeout(std::time::Duration::from_millis(timeout_ms))
        .build()
    {
        Ok(client) => client,
        Err(_) => return JsonAnswer::Unreachable,
    };
    let response = match client.get(url).send().await {
        Ok(response) => response,
        Err(_) => return JsonAnswer::Unreachable,
    };
    let status = response.status().as_u16();
    if !(200..300).contains(&status) {
        return JsonAnswer::Http(status);
    }
    match response.json::<Value>().await {
        Ok(value) => JsonAnswer::Ok(value),
        Err(_) => JsonAnswer::Unreachable,
    }
}
pub fn viewer_base(base_path: &str, share_id: &str) -> String {
    format!(
        "{}/shares/{}",
        base_path.trim_end_matches('/'),
        dsh_experimental_liveshare_protocol::units::u083a::encode_uri_component(share_id)
    )
}
fn generation() -> &'static AtomicU64 {
    static G: AtomicU64 = AtomicU64::new(0);
    &G
}
pub fn reset_viewer_context() {
    generation().fetch_add(1, Ordering::Relaxed);
    facts_store().set(ShareFacts::default());
    reset_viewer_status()
}
fn text_at<'a>(value: &'a Value, keys: &[&str]) -> Option<&'a str> {
    let mut cursor = value;
    for key in keys {
        cursor = cursor.get(*key)?
    }
    cursor.as_str().filter(|s| !s.is_empty())
}
/// Read `/context` and `/health` concurrently. Only the newest uncancelled read publishes facts;
/// cancellation and stale generations neither mutate nor fail the caller.
pub async fn read_viewer_context(
    base_path: &str,
    share_id: &str,
    timeout_ms: u64,
    cancelled: impl Fn() -> bool,
) -> Result<(), ()> {
    let current = generation().fetch_add(1, Ordering::Relaxed) + 1;
    let base = viewer_base(base_path, share_id);
    let context_url = format!("{base}/context");
    let health_url = format!("{base}/health");
    let (context, health) = tokio::join!(
        read_json(&context_url, timeout_ms),
        read_json(&health_url, timeout_ms)
    );
    if cancelled() || generation().load(Ordering::Relaxed) != current {
        return Ok(());
    }
    let body = match context {
        JsonAnswer::Ok(body) => Some(body),
        JsonAnswer::Http(401) => {
            note_viewer_status_facts(ViewerStatusFacts {
                unauthenticated: Some(true),
                ..Default::default()
            });
            None
        }
        JsonAnswer::Http(404) => {
            note_viewer_status_facts(ViewerStatusFacts {
                not_found: Some(true),
                ..Default::default()
            });
            None
        }
        JsonAnswer::Http(_) | JsonAnswer::Unreachable => {
            note_viewer_status_facts(ViewerStatusFacts {
                unreachable: Some(true),
                ..Default::default()
            });
            None
        }
    };
    let Some(context) = body else { return Ok(()) };
    publish_viewer_capabilities(Some(&context));
    let feed_failed = matches!(health, JsonAnswer::Unreachable);
    let owner_online = match health {
        JsonAnswer::Ok(v) => v.get("ownerOnline").and_then(Value::as_bool),
        JsonAnswer::Http(_) => Some(false),
        JsonAnswer::Unreachable => None,
    };
    let facts = ShareFacts {
        owner_online,
        owner_display_name: text_at(&context, &["owner", "displayName"]).map(str::to_owned),
        owner_subject_id: text_at(&context, &["owner", "subjectId"]).map(str::to_owned),
        viewer_subject_id: text_at(&context, &["viewer", "subjectId"]).map(str::to_owned),
        relay: context
            .get("relay")
            .and_then(Value::as_str)
            .map(str::to_owned),
        version: context
            .get("version")
            .and_then(Value::as_str)
            .map(str::to_owned),
        inline_version: context
            .get("inlineVersion")
            .and_then(Value::as_str)
            .map(str::to_owned),
    };
    facts_store().set(facts.clone());
    note_viewer_status_facts(ViewerStatusFacts {
        owner_online,
        feed_failed: feed_failed.then_some(true),
        ..Default::default()
    });
    remember_owner_display(OwnerDisplay {
        subject_id: facts.viewer_subject_id.clone(),
        display_name: text_at(&context, &["viewer", "displayName"]).map(str::to_owned),
    });
    Ok(())
}
