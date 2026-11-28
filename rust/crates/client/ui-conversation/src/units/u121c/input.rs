//! Composer block registry, submission policy, and submission analytics.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use dsh_client_store::units::u139b::{FlushMode, ObservableSnapshot, SnapshotStore};
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{Value, json};

use super::contracts::ComposerBlock;
use crate::units::u117a::input_machine::{InputSubmitMode, MessageSubmission};

pub const BUSY_ENTER_FIELD: &str = "busyEnter";
pub const CONVERSATION_SETTINGS_NAMESPACE: &str = "ui-conversation";
pub const DEFAULT_BUSY_ENTER_BEHAVIOR: InputSubmitMode = InputSubmitMode::Queue;
/// Closed settings union accepted at the wire boundary.
pub const BUSY_ENTER_BEHAVIORS: [InputSubmitMode; 2] =
    [InputSubmitMode::Queue, InputSubmitMode::Steer];

/// Keyboard gesture whose delivery mode the submission policy resolves.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ComposerSubmitGesture {
    Enter,
    Accelerated,
}

/// Per-session composer-block registry (one instance per plugin fiber).
#[derive(Default)]
pub struct ComposerBlockRegistry {
    stores: HashMap<String, Arc<SnapshotStore<Option<ComposerBlock>>>>,
}

impl ComposerBlockRegistry {
    /// Raise or clear this session's block; identical reasons do not republish.
    pub fn set(&mut self, session_id: &str, block: Option<ComposerBlock>) {
        let store = self.store_for(session_id);
        let current = store.get_snapshot();
        if current.as_ref().map(|block| block.reason.as_str())
            == block.as_ref().map(|block| block.reason.as_str())
        {
            return;
        }
        store.set(block);
    }

    /// Resolve the identity-stable block store for one session.
    pub fn store_for(&mut self, session_id: &str) -> Arc<SnapshotStore<Option<ComposerBlock>>> {
        self.stores
            .entry(session_id.to_owned())
            .or_insert_with(|| Arc::new(SnapshotStore::new(None, FlushMode::Sync, None)))
            .clone()
    }

    /// Drop one session's store.
    pub fn forget(&mut self, session_id: &str) {
        self.stores.remove(session_id);
    }

    pub fn len(&self) -> usize {
        self.stores.len()
    }
}

/// Resolve one submission gesture against the busy-Enter preference.
pub fn resolve_submit_mode(
    preferred: InputSubmitMode,
    running: bool,
    gesture: ComposerSubmitGesture,
    steering_available: bool,
) -> InputSubmitMode {
    if !running || !steering_available {
        return InputSubmitMode::Queue;
    }
    if gesture == ComposerSubmitGesture::Enter {
        return preferred;
    }
    match preferred {
        InputSubmitMode::Queue => InputSubmitMode::Steer,
        InputSubmitMode::Steer => InputSubmitMode::Queue,
    }
}

/// Durable conversation settings section.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversationSettings {
    #[serde(default = "default_busy_enter")]
    pub busy_enter: InputSubmitMode,
}

pub fn default_busy_enter() -> InputSubmitMode {
    DEFAULT_BUSY_ENTER_BEHAVIOR
}

/// Decode the volatile settings section. Values outside `queue|steer` fail
/// at the settings boundary; missing sections retain the schema default.
pub fn decode_conversation_settings(value: &Value) -> Result<ConversationSettings, String> {
    dsh_prelude::serde_json::from_value(value.clone())
        .map_err(|error| format!("invalid ui-conversation settings: {error}"))
}

/// Host plugin configuration exposed by the oracle plugin. `busyEnter` is
/// volatile and mirrored through the settings form; upload concurrency is a
/// deployment-tunable host setting with default 2.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversationHostConfig {
    #[serde(default)]
    pub busy_enter: Option<InputSubmitMode>,
    #[serde(default = "default_max_concurrent_file_uploads")]
    pub max_concurrent_file_uploads: u32,
}

pub fn default_max_concurrent_file_uploads() -> u32 {
    2
}

impl Default for ConversationHostConfig {
    fn default() -> Self {
        Self {
            busy_enter: None,
            max_concurrent_file_uploads: default_max_concurrent_file_uploads(),
        }
    }
}

/// Narrow native facade of the settings `ConfigForm` owned by the settings lane.
pub trait ConversationSettingsForm: Send + Sync {
    /// Accepted durable section; absent while the form has not loaded one.
    fn settings_snapshot(&self) -> Option<ConversationSettings>;
    /// Observe form invalidation.
    fn subscribe_settings(
        &self,
        listener: Box<dyn Fn() + Send + Sync>,
    ) -> Box<dyn Fn() + Send + Sync>;
    /// Durable write. It is intentionally infallible at this facade because the
    /// TypeScript call is fire-and-forget (`void host.set`).
    fn set_setting(&self, field: &str, value: InputSubmitMode);
}

/// Busy-Enter preference shared by the composer bar and its settings row.
pub struct ComposerSubmissionPolicy {
    pub busy_enter: Arc<SnapshotStore<InputSubmitMode>>,
    host: Option<Arc<dyn ConversationSettingsForm>>,
    unsubscribe: Option<Box<dyn Fn() + Send + Sync>>,
}

impl ComposerSubmissionPolicy {
    pub fn new(host: Option<Arc<dyn ConversationSettingsForm>>) -> Self {
        let busy_enter = Arc::new(SnapshotStore::new(
            DEFAULT_BUSY_ENTER_BEHAVIOR,
            FlushMode::Sync,
            None,
        ));
        let mut unsubscribe = None;
        if let Some(host) = &host {
            if let Some(section) = host.settings_snapshot() {
                if busy_enter.get_snapshot() != section.busy_enter {
                    busy_enter.set(section.busy_enter);
                }
            }
            let weak_host = Arc::downgrade(host);
            let live = Arc::clone(&busy_enter);
            unsubscribe = Some(host.subscribe_settings(Box::new(move || {
                let Some(host) = weak_host.upgrade() else {
                    return;
                };
                if let Some(section) = host.settings_snapshot() {
                    if live.get_snapshot() != section.busy_enter {
                        live.set(section.busy_enter);
                    }
                }
            })));
        }
        Self {
            busy_enter,
            host,
            unsubscribe,
        }
    }

    /// Release the preference subscription.
    pub fn dispose(&mut self) {
        if let Some(unsubscribe) = self.unsubscribe.take() {
            unsubscribe();
        }
    }

    /// Change busy-state submission behavior; the live value publishes before
    /// the durable write starts. Identical writes are ignored.
    pub fn set_busy_enter(&self, behavior: InputSubmitMode) {
        if self.busy_enter.get_snapshot() == behavior {
            return;
        }
        self.busy_enter.set(behavior);
        if let Some(host) = &self.host {
            host.set_setting(BUSY_ENTER_FIELD, behavior);
        }
    }
}

/// Validate Host plugin config at its wire/config boundary.
pub fn decode_conversation_host_config(value: &Value) -> Result<ConversationHostConfig, String> {
    let config: ConversationHostConfig = dsh_prelude::serde_json::from_value(value.clone())
        .map_err(|error| format!("invalid ui-conversation config: {error}"))?;
    if config.max_concurrent_file_uploads < 1 {
        return Err(
            "invalid ui-conversation config: maxConcurrentFileUploads must be at least 1".into(),
        );
    }
    Ok(config)
}

/// Settings presentation registrar owned by the settings lane.
pub trait ConversationSettingsConfigurator: Send + Sync {
    /// Register this plugin's settings form. `auto` is always false in the oracle.
    fn configure(&self, auto: bool);
}

/// Register browser conversation preferences for the injected settings child.
///
/// Cordis injection is owned by the assembly lane; this function is the exact
/// effect body (`settings.configure({ auto: false }, fiber)`) adapted to the
/// narrow effect facade used by the registries.
pub fn apply_conversation_settings(
    ctx: &std::sync::Arc<dyn super::registries::EffectScope>,
    settings: std::sync::Arc<dyn ConversationSettingsConfigurator>,
) -> super::registries::RegistrationDisposer {
    let cleanup = ctx.effect(
        Box::new(move || {
            settings.configure(false);
            Box::new(|| {})
        }),
        "uiConversation.settings.configure",
    );
    super::registries::RegistrationDisposer::new(cleanup)
}

/// Analytics preset category; custom ids never leave the client.
fn analytics_preset(id: &str) -> &'static str {
    match id {
        "cordis" => "creator",
        "ptc" => "ptc",
        "minimal" => "minimal",
        "standard" => "standard",
        _ => "other",
    }
}

/// Narrow product-analytics sink owned by the analytics lane.
pub trait ProductAnalyticsSink {
    fn track(&self, event: &str, payload: BTreeMap<String, Value>, timestamp: u64);
}

/// Report the original message occurrence without reading newer Session facts.
pub fn report_message_submission(
    analytics: Option<&dyn ProductAnalyticsSink>,
    submission: &MessageSubmission,
) {
    let Some(state) = &submission.state else {
        return;
    };
    let Some(analytics) = analytics else { return };
    let mut payload = BTreeMap::new();
    if let Some(session_id) = &state.session_id {
        payload.insert("session_id".into(), json!(session_id));
    }
    if let Some(model) = &state.model {
        payload.insert(
            "model_name".into(),
            json!(format!("{}/{}", model.provider, model.name)),
        );
        if let Some(effort) = &model.effort {
            payload.insert("thinking_effort".into(), json!(effort));
        }
    }
    payload.insert("run_mode".into(), json!(state.run_mode));
    payload.insert(
        "msg_type".into(),
        if state.running {
            json!(submission.mode)
        } else {
            json!("default")
        },
    );
    payload.insert("is_new_session".into(), json!(state.new_session));
    if let Some(preset) = &state.agent_preset {
        payload.insert("agent_preset".into(), json!(analytics_preset(preset)));
    }
    analytics.track("send_button_click", payload, submission.timestamp);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[test]
    fn block_registry_is_identity_stable_and_dedupes_reason() {
        let mut registry = ComposerBlockRegistry::default();
        let store = registry.store_for("s");
        assert!(Arc::ptr_eq(&store, &registry.store_for("s")));
        let notifications = Arc::new(Mutex::new(0usize));
        let count = Arc::clone(&notifications);
        let _unsubscribe = store.subscribe(Box::new(move || *count.lock().unwrap() += 1));
        registry.set(
            "s",
            Some(ComposerBlock {
                reason: "blocked".into(),
            }),
        );
        registry.set(
            "s",
            Some(ComposerBlock {
                reason: "blocked".into(),
            }),
        );
        assert_eq!(*notifications.lock().unwrap(), 1);
        registry.forget("s");
        assert_eq!(registry.len(), 0);
    }

    #[test]
    fn submit_mode_matrix_matches_oracle() {
        use ComposerSubmitGesture::{Accelerated, Enter};
        use InputSubmitMode::{Queue, Steer};
        assert_eq!(resolve_submit_mode(Queue, false, Enter, true), Queue);
        assert_eq!(resolve_submit_mode(Queue, false, Accelerated, true), Queue);
        assert_eq!(resolve_submit_mode(Queue, true, Enter, true), Queue);
        assert_eq!(resolve_submit_mode(Queue, true, Accelerated, true), Steer);
        assert_eq!(resolve_submit_mode(Queue, true, Enter, false), Queue);
        assert_eq!(resolve_submit_mode(Queue, true, Accelerated, false), Queue);
        assert_eq!(resolve_submit_mode(Steer, true, Enter, true), Steer);
        assert_eq!(resolve_submit_mode(Steer, true, Accelerated, true), Queue);
        assert_eq!(resolve_submit_mode(Steer, false, Enter, true), Queue);
        assert_eq!(resolve_submit_mode(Steer, true, Enter, false), Queue);
    }

    struct Form {
        value: Mutex<Option<ConversationSettings>>,
        writes: Mutex<Vec<(String, InputSubmitMode, InputSubmitMode)>>,
        live: Mutex<Option<InputSubmitMode>>,
    }

    impl ConversationSettingsForm for Form {
        fn settings_snapshot(&self) -> Option<ConversationSettings> {
            self.value.lock().unwrap().clone()
        }
        fn subscribe_settings(
            &self,
            _listener: Box<dyn Fn() + Send + Sync>,
        ) -> Box<dyn Fn() + Send + Sync> {
            Box::new(|| {})
        }
        fn set_setting(&self, field: &str, value: InputSubmitMode) {
            self.writes.lock().unwrap().push((
                field.into(),
                value,
                self.live.lock().unwrap().unwrap(),
            ));
        }
    }

    #[test]
    fn policy_publishes_before_durable_write() {
        let form = Arc::new(Form {
            value: Mutex::new(None),
            writes: Mutex::new(vec![]),
            live: Mutex::new(None),
        });
        let facade: Arc<dyn ConversationSettingsForm> = form.clone();
        let policy = ComposerSubmissionPolicy::new(Some(facade));
        *form.live.lock().unwrap() = Some(policy.busy_enter.get_snapshot());
        // Observe publication inside the facade through the live field updated by a subscriber.
        let live_form = Arc::clone(&form);
        let store = Arc::clone(&policy.busy_enter);
        let callback_store = Arc::clone(&store);
        let _unsub = store.subscribe(Box::new(move || {
            *live_form.live.lock().unwrap() = Some(callback_store.get_snapshot())
        }));
        policy.set_busy_enter(InputSubmitMode::Steer);
        assert_eq!(
            form.writes.lock().unwrap().as_slice(),
            [(
                "busyEnter".into(),
                InputSubmitMode::Steer,
                InputSubmitMode::Steer
            )]
        );
    }

    struct SettingsRecorder {
        calls: Mutex<Vec<bool>>,
    }
    impl ConversationSettingsConfigurator for SettingsRecorder {
        fn configure(&self, auto: bool) {
            self.calls.lock().unwrap().push(auto);
        }
    }

    #[test]
    fn host_config_defaults_and_rejects_zero_upload_concurrency() {
        let config = decode_conversation_host_config(&json!({})).unwrap();
        assert_eq!(config.max_concurrent_file_uploads, 2);
        assert_eq!(config.busy_enter, None);
        let config = decode_conversation_host_config(&json!({
            "busyEnter":"steer",
            "maxConcurrentFileUploads":3
        }))
        .unwrap();
        assert_eq!(config.busy_enter, Some(InputSubmitMode::Steer));
        assert_eq!(config.max_concurrent_file_uploads, 3);
        assert!(decode_conversation_host_config(&json!({"maxConcurrentFileUploads":0})).is_err());
    }

    #[test]
    fn settings_registration_is_an_effect_and_never_auto_registers() {
        let scope: std::sync::Arc<dyn super::super::registries::EffectScope> =
            std::sync::Arc::new(super::super::registries::LocalEffectScope);
        let settings = std::sync::Arc::new(SettingsRecorder {
            calls: Mutex::new(Vec::new()),
        });
        let registration = apply_conversation_settings(&scope, settings.clone());
        assert_eq!(settings.calls.lock().unwrap().as_slice(), [false]);
        registration.dispose();
        registration.dispose();
        assert_eq!(settings.calls.lock().unwrap().as_slice(), [false]);
    }
}
