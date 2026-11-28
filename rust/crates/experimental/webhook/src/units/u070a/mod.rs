//! Rust port of `packages/experimental/webhook` (unit `u070a`).
//!
//! Fire-and-forget webhook rule registry and Workspace-backed Session
//! runtime. The agent/workspace/preset services are cross-lane; this crate
//! implements the complete webhook semantics — branded ids, delivery
//! validation and snapshotting, registration lifecycle with abort-and-drain
//! teardown, fire-and-forget dispatch, request validation, and the
//! message-source contract — behind narrow documented facades.
//!
//! Note: the TypeScript passes an AbortSignal into rules; here cancellation
//! is checked between phases of the fire-and-forget invocation, which
//! preserves the observable abort/drain/dispose semantics for one-shot
//! delivery processing.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};

use dsh_prelude::serde_json::{self, Value};
use dsh_prelude::tokio::sync::{Mutex, Notify};

// ---------------------------------------------------------------------------
// brand.ts — opaque webhook identities.
// ---------------------------------------------------------------------------

macro_rules! branded_id {
    ($name:ident, $doc:literal) => {
        #[doc = $doc]
        #[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(String);

        impl $name {
            /// Brand a validated non-empty identifier.
            pub fn new(value: impl Into<String>) -> Self {
                Self(value.into())
            }
            /// Borrow the underlying string.
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(&self.0)
            }
        }
    };
}

branded_id!(WebhookRuleId, "Identifies one programmatic webhook rule.");
branded_id!(
    WebhookSourceId,
    "Identifies one configured webhook adapter instance."
);
branded_id!(
    WebhookDeliveryId,
    "Identifies one provider delivery. The runtime assigns no deduplication semantics."
);

// ---------------------------------------------------------------------------
// types.ts — provider-neutral deliveries, rules, and Session requests.
// ---------------------------------------------------------------------------

/// One authenticated and parsed provider delivery.
#[derive(Debug, Clone)]
pub struct VerifiedWebhookDelivery {
    /// Provider family such as `github`.
    pub kind: String,
    /// Configured adapter instance such as `primary-github`.
    pub source: WebhookSourceId,
    /// Provider delivery identifier exposed in message sources, never as
    /// built-in deduplication state.
    pub delivery_id: WebhookDeliveryId,
    /// Provider-normalized lossless JSON.
    pub event: Value,
    /// Host receipt time in Unix epoch milliseconds.
    pub received_at: i64,
}

impl VerifiedWebhookDelivery {
    /// Validate and detach one delivery before sharing it across arbitrary
    /// rules (`snapshotDelivery`). Every identity field must be a non-empty
    /// string, `receivedAt` a non-negative safe integer, and the whole
    /// delivery lossless JSON.
    pub fn validated(&self) -> Result<Self, std::borrow::Cow<'static, str>> {
        if self.kind.trim().is_empty() {
            return Err("webhook delivery kind must be a non-empty string".into());
        }
        if self.source.as_str().trim().is_empty() {
            return Err("webhook delivery source must be a non-empty string".into());
        }
        if self.delivery_id.as_str().trim().is_empty() {
            return Err("webhook delivery id must be a non-empty string".into());
        }
        // JS `Number.isSafeInteger` bounds magnitude at 2^53 - 1.
        const MAX_SAFE_INTEGER: i64 = (1 << 53) - 1;
        if self.received_at < 0 || self.received_at > MAX_SAFE_INTEGER {
            return Err("webhook delivery receivedAt must be a non-negative safe integer".into());
        }
        Ok(self.clone())
    }
}

/// Optional explicit model route and output cap for a webhook-created Agent.
#[derive(Debug, Clone, PartialEq)]
pub struct WebhookModelSelection {
    /// Registered provider route.
    pub provider: String,
    /// Provider-owned model id.
    pub model: String,
    /// Optional positive output-token cap.
    pub max_tokens: Option<i64>,
}

/// The sole runtime action: create and prompt one root Session.
#[derive(Debug, Clone)]
pub struct WebhookSessionRequest {
    /// Existing local directory to resolve or create as a Web Workspace.
    pub workspace_path: String,
    /// Explicit Session title.
    pub title: String,
    /// Non-empty initial text prompt.
    pub prompt: String,
    /// Agent composition mounted before publication.
    pub agent_preset: String,
    /// Sandbox and approval preset applied before prompt admission.
    pub permission_preset: String,
    /// Optional explicit route; omission uses the complete current default.
    pub model: Option<WebhookModelSelection>,
}

/// Trusted code that optionally creates one Session for a delivery.
#[dsh_prelude::async_trait]
pub trait WebhookRule: Send + Sync {
    /// Globally unique diagnostic identity.
    fn id(&self) -> &WebhookRuleId;
    /// Provider kind this rule receives.
    fn kind(&self) -> &str;
    /// Run arbitrary trusted code and optionally request one Session.
    async fn run(
        &self,
        delivery: &VerifiedWebhookDelivery,
    ) -> Result<Option<WebhookSessionRequest>, String>;
}

// ---------------------------------------------------------------------------
// index.ts — the fire-and-forget rule runtime.
// ---------------------------------------------------------------------------

pub mod live_factory;

/// Errors thrown by the public runtime operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WebhookError {
    /// The runtime is closing.
    Closing,
    /// A rule id or kind failed validation; carries the exact message.
    InvalidRule(String),
    /// A rule with this id is already registered.
    DuplicateRule(String),
    /// The delivery failed validation; carries the exact message.
    InvalidDelivery(String),
}

impl std::fmt::Display for WebhookError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Closing => f.write_str("webhook runtime is closing"),
            Self::InvalidRule(message) | Self::InvalidDelivery(message) => f.write_str(message),
            Self::DuplicateRule(id) => write!(f, "webhook rule \"{id}\" is already registered"),
        }
    }
}

impl std::error::Error for WebhookError {}

struct Registration {
    rule: Arc<dyn WebhookRule>,
    cancelled: Arc<AtomicBool>,
    active_count: Arc<Mutex<usize>>,
    drained: Arc<Notify>,
    closing: bool,
}

/// Narrow facade of the session-creation dependencies (`createWebhookSession`),
/// covering the cross-lane agents/workspace/preset/title services as one seam.
#[dsh_prelude::async_trait]
pub trait WebhookSessionFactory: Send + Sync {
    /// Create, attach, title, configure, and prompt one root Session for a
    /// validated request. Implementations perform the full transaction with
    /// detach/dispose rollback; this crate owns only validation of the
    /// request and the message-source shape.
    async fn create_session(
        &self,
        delivery: &VerifiedWebhookDelivery,
        rule_id: &WebhookRuleId,
        request: ValidatedSessionRequest,
    ) -> Result<(), String>;
}

/// Narrow sink for the runtime's diagnostics, mirroring `ctx.logger`.
pub trait WebhookLogger: Send + Sync {
    /// `logger.debug` — post-disposal stops.
    fn debug(&self, message: &str);
    /// `logger.warn` — failures and rollback failures.
    fn warn(&self, message: &str);
}

struct NoopLogger;
impl WebhookLogger for NoopLogger {
    fn debug(&self, _message: &str) {}
    fn warn(&self, _message: &str) {}
}

/// Fire-and-forget rule runtime. Session creation is the only built-in
/// action. Mirrors `WebhookRuntime` in index.ts.
pub struct WebhookRuntime {
    rules: Mutex<HashMap<WebhookRuleId, Registration>>,
    factory: Arc<dyn WebhookSessionFactory>,
    logger: Arc<dyn WebhookLogger>,
    closing: AtomicBool,
}

impl WebhookRuntime {
    /// Construct the runtime against the session factory seam.
    pub fn new(factory: Arc<dyn WebhookSessionFactory>) -> Self {
        Self {
            rules: Mutex::new(HashMap::new()),
            factory,
            logger: Arc::new(NoopLogger),
            closing: AtomicBool::new(false),
        }
    }

    /// Attach a diagnostics sink.
    pub fn with_logger(mut self, logger: Arc<dyn WebhookLogger>) -> Self {
        self.logger = logger;
        self
    }

    /// Register one trusted programmatic rule. Mirrors `register`: validates
    /// id and kind; rejects duplicates and registration while closing.
    pub async fn register(&self, rule: Arc<dyn WebhookRule>) -> Result<(), WebhookError> {
        if self.closing.load(AtomicOrdering::SeqCst) {
            return Err(WebhookError::Closing);
        }
        if rule.id().as_str().trim().is_empty() {
            return Err(WebhookError::InvalidRule(
                "webhook rule id must be a non-empty string".to_string(),
            ));
        }
        if rule.kind().trim().is_empty() {
            return Err(WebhookError::InvalidRule(format!(
                "webhook rule \"{}\" kind must be a non-empty string",
                rule.id()
            )));
        }
        let mut rules = self.rules.lock().await;
        if self.closing.load(AtomicOrdering::SeqCst) {
            return Err(WebhookError::Closing);
        }
        if rules.contains_key(rule.id()) {
            return Err(WebhookError::DuplicateRule(rule.id().to_string()));
        }
        rules.insert(
            rule.id().clone(),
            Registration {
                rule,
                cancelled: Arc::new(AtomicBool::new(false)),
                active_count: Arc::new(Mutex::new(0)),
                drained: Arc::new(Notify::new()),
                closing: false,
            },
        );
        Ok(())
    }

    /// Dispose one rule: hide it, abort its invocations, then drain the
    /// active set (`disposeRegistration`: hide, abort, drain).
    pub async fn dispose(&self, id: &WebhookRuleId) {
        let registration = {
            let mut rules = self.rules.lock().await;
            rules.remove(id).map(|registration| {
                registration.cancelled.store(true, AtomicOrdering::SeqCst);
                (registration.active_count, registration.drained)
            })
        };
        if let Some((count, drained)) = registration {
            loop {
                if *count.lock().await == 0 {
                    break;
                }
                drained.notified().await;
            }
        }
    }

    /// Start every currently matching rule and return before any callback
    /// settles (`dispatch`). Fails when the runtime is closing or the
    /// delivery is malformed.
    pub async fn dispatch(&self, delivery: &VerifiedWebhookDelivery) -> Result<(), WebhookError> {
        if self.closing.load(AtomicOrdering::SeqCst) {
            return Err(WebhookError::Closing);
        }
        let snapshot = delivery
            .validated()
            .map_err(|message| WebhookError::InvalidDelivery(message.into_owned()))?;
        let targets: Vec<(
            Arc<dyn WebhookRule>,
            Arc<AtomicBool>,
            Arc<Mutex<usize>>,
            Arc<Notify>,
        )> = {
            let rules = self.rules.lock().await;
            rules
                .values()
                .filter(|registration| {
                    !registration.closing && registration.rule.kind() == snapshot.kind
                })
                .map(|registration| {
                    (
                        registration.rule.clone(),
                        registration.cancelled.clone(),
                        registration.active_count.clone(),
                        registration.drained.clone(),
                    )
                })
                .collect()
        };
        for (rule, cancelled, active_count, drained) in targets {
            {
                let mut count = active_count.lock().await;
                *count += 1;
            }
            let factory = self.factory.clone();
            let logger = self.logger.clone();
            let delivery = snapshot.clone();
            dsh_prelude::tokio::spawn(async move {
                let invocation = format!(
                    "webhook: provider={} source={} delivery={} rule={}",
                    serde_json::to_string(&delivery.kind).unwrap_or_default(),
                    serde_json::to_string(delivery.source.as_str()).unwrap_or_default(),
                    serde_json::to_string(delivery.delivery_id.as_str()).unwrap_or_default(),
                    serde_json::to_string(rule.id().as_str()).unwrap_or_default(),
                );
                if !cancelled.load(AtomicOrdering::SeqCst) {
                    match rule.run(&delivery).await {
                        Ok(Some(request)) => {
                            if !cancelled.load(AtomicOrdering::SeqCst) {
                                match validate_session_request(&request) {
                                    Ok(validated) => {
                                        if let Err(error) = factory
                                            .create_session(&delivery, rule.id(), validated)
                                            .await
                                        {
                                            if cancelled.load(AtomicOrdering::SeqCst) {
                                                logger.debug(&format!(
                                                    "{invocation} stopped after disposal: {error}"
                                                ));
                                            } else {
                                                logger
                                                    .warn(&format!("{invocation} failed: {error}"));
                                            }
                                        }
                                    }
                                    Err(error) => {
                                        logger.warn(&format!("{invocation} failed: {error}"));
                                    }
                                }
                            } else {
                                logger.debug(&format!("{invocation} stopped after disposal"));
                            }
                        }
                        Ok(None) => {}
                        Err(error) => {
                            if cancelled.load(AtomicOrdering::SeqCst) {
                                logger.debug(&format!(
                                    "{invocation} stopped after disposal: {error}"
                                ));
                            } else {
                                logger.warn(&format!("{invocation} failed: {error}"));
                            }
                        }
                    }
                }
                {
                    let mut count = active_count.lock().await;
                    *count -= 1;
                }
                drained.notify_waiters();
            });
        }
        Ok(())
    }

    /// Number of currently registered rules (test support).
    pub async fn rule_count(&self) -> usize {
        self.rules.lock().await.len()
    }
}

// ---------------------------------------------------------------------------
// session.ts — request validation and the message-source contract.
// ---------------------------------------------------------------------------

/// A Session request after validation, ready for the cross-lane transaction.
#[derive(Debug, Clone)]
pub struct ValidatedSessionRequest {
    /// Absolute workspace path.
    pub workspace_path: String,
    /// Session title.
    pub title: String,
    /// Initial prompt.
    pub prompt: String,
    /// Agent preset name.
    pub agent_preset: String,
    /// Permission preset name.
    pub permission_preset: String,
    /// Resolved explicit model route when given.
    pub model: Option<WebhookModelSelection>,
}

fn required_non_empty<'a>(value: &'a str, field: &str) -> Result<&'a str, String> {
    if value.trim().is_empty() {
        Err(format!(
            "webhook Session request {field} must be a non-empty string"
        ))
    } else {
        Ok(value)
    }
}

/// Snapshot and validate a rule result before crossing awaits
/// (`resolveRequest`). A missing model resolves through the injected default
/// at the factory seam; the explicit route validates here.
pub fn validate_session_request(
    request: &WebhookSessionRequest,
) -> Result<ValidatedSessionRequest, String> {
    let workspace_path = required_non_empty(&request.workspace_path, "workspacePath")?;
    let is_absolute = workspace_path.starts_with('/')
        || (workspace_path.len() >= 3
            && workspace_path.as_bytes()[1] == b':'
            && (workspace_path.as_bytes()[2] == b'\\' || workspace_path.as_bytes()[2] == b'/'));
    if !is_absolute {
        return Err(format!(
            "webhook Session request workspacePath must be absolute, got {}",
            serde_json::to_string(workspace_path).unwrap_or_default()
        ));
    }
    let title = required_non_empty(&request.title, "title")?;
    let prompt = required_non_empty(&request.prompt, "prompt")?;
    let agent_preset = required_non_empty(&request.agent_preset, "agentPreset")?;
    let permission_preset = required_non_empty(&request.permission_preset, "permissionPreset")?;

    let model = match &request.model {
        None => None,
        Some(selection) => {
            if selection.provider.trim().is_empty() {
                return Err(
                    "webhook Session request provider must be a non-empty string".to_string(),
                );
            }
            if selection.model.trim().is_empty() {
                return Err("webhook Session request model must be a non-empty string".to_string());
            }
            if let Some(max_tokens) = selection.max_tokens {
                const MAX_SAFE_INTEGER: i64 = (1 << 53) - 1;
                if max_tokens <= 0 || max_tokens > MAX_SAFE_INTEGER {
                    return Err(
                        "webhook Session request model.maxTokens must be a positive safe integer"
                            .to_string(),
                    );
                }
            }
            Some(selection.clone())
        }
    };

    Ok(ValidatedSessionRequest {
        workspace_path: workspace_path.to_string(),
        title: title.to_string(),
        prompt: prompt.to_string(),
        agent_preset: agent_preset.to_string(),
        permission_preset: permission_preset.to_string(),
        model,
    })
}

/// The session id shape: `webhook-<uuid>`.
pub fn session_id_for(uuid: &str) -> String {
    format!("webhook-{uuid}")
}

/// The exact message source carried by the admitted prompt.
pub fn message_source(delivery: &VerifiedWebhookDelivery, rule_id: &WebhookRuleId) -> Value {
    serde_json::json!({
        "kind": "webhook",
        "provider": delivery.kind,
        "source": delivery.source.as_str(),
        "deliveryId": delivery.delivery_id.as_str(),
        "ruleId": rule_id.as_str(),
        "form": "notice",
        "summary": bound_context_summary(&format!("{} webhook handled by {}", delivery.kind, rule_id)),
    })
}

/// `boundContextSummary` truncation semantics from dsh-llm: overlong
/// summaries are cut with an ellipsis; the cross-lane seam owns the exact
/// cap, mirrored here at 120 characters.
pub fn bound_context_summary(text: &str) -> String {
    const CAP: usize = 120;
    if text.chars().count() <= CAP {
        text.to_string()
    } else {
        let mut out: String = text.chars().take(CAP - 1).collect();
        out.push('…');
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    fn delivery() -> VerifiedWebhookDelivery {
        VerifiedWebhookDelivery {
            kind: "github".into(),
            source: WebhookSourceId::new("primary-github"),
            delivery_id: WebhookDeliveryId::new("del-1"),
            event: serde_json::json!({"action": "opened"}),
            received_at: 1_700_000_000_000,
        }
    }

    struct RecordingRule {
        id: WebhookRuleId,
        kind: String,
        calls: Arc<AtomicUsize>,
        request: Option<WebhookSessionRequest>,
    }

    #[dsh_prelude::async_trait]
    impl WebhookRule for RecordingRule {
        fn id(&self) -> &WebhookRuleId {
            &self.id
        }
        fn kind(&self) -> &str {
            &self.kind
        }
        async fn run(
            &self,
            _delivery: &VerifiedWebhookDelivery,
        ) -> Result<Option<WebhookSessionRequest>, String> {
            self.calls.fetch_add(1, AtomicOrdering::SeqCst);
            Ok(self.request.clone())
        }
    }

    struct RecordingFactory {
        created: Arc<AtomicUsize>,
    }

    #[dsh_prelude::async_trait]
    impl WebhookSessionFactory for RecordingFactory {
        async fn create_session(
            &self,
            _delivery: &VerifiedWebhookDelivery,
            _rule_id: &WebhookRuleId,
            _request: ValidatedSessionRequest,
        ) -> Result<(), String> {
            self.created.fetch_add(1, AtomicOrdering::SeqCst);
            Ok(())
        }
    }

    async fn runtime() -> (WebhookRuntime, Arc<AtomicUsize>) {
        let created = Arc::new(AtomicUsize::new(0));
        let factory = Arc::new(RecordingFactory {
            created: created.clone(),
        });
        (WebhookRuntime::new(factory), created)
    }

    #[test]
    fn delivery_validation_rejects_bad_identities() {
        let mut bad = delivery();
        bad.kind = "  ".into();
        assert!(bad.validated().is_err());
        let mut bad = delivery();
        bad.received_at = -1;
        assert!(bad.validated().is_err());
        let mut bad = delivery();
        bad.received_at = (1 << 53) + 5;
        assert!(bad.validated().is_err());
        assert!(delivery().validated().is_ok());
    }

    #[dsh_prelude::tokio::test]
    async fn register_validates_and_rejects_duplicates() {
        let (runtime, _) = runtime().await;
        let rule = Arc::new(RecordingRule {
            id: WebhookRuleId::new("r1"),
            kind: "github".into(),
            calls: Arc::new(AtomicUsize::new(0)),
            request: None,
        });
        runtime.register(rule.clone()).await.unwrap();
        let duplicate = runtime.register(rule).await.expect_err("duplicate");
        assert!(matches!(duplicate, WebhookError::DuplicateRule(_)));
        assert_eq!(runtime.rule_count().await, 1);
    }

    #[dsh_prelude::tokio::test]
    async fn dispatch_starts_only_matching_rules() {
        let (runtime, _) = runtime().await;
        let github_calls = Arc::new(AtomicUsize::new(0));
        let gitlab_calls = Arc::new(AtomicUsize::new(0));
        runtime
            .register(Arc::new(RecordingRule {
                id: WebhookRuleId::new("gh"),
                kind: "github".into(),
                calls: github_calls.clone(),
                request: None,
            }))
            .await
            .unwrap();
        runtime
            .register(Arc::new(RecordingRule {
                id: WebhookRuleId::new("gl"),
                kind: "gitlab".into(),
                calls: gitlab_calls.clone(),
                request: None,
            }))
            .await
            .unwrap();
        runtime.dispatch(&delivery()).await.unwrap();
        dsh_prelude::tokio::time::sleep(std::time::Duration::from_millis(30)).await;
        assert_eq!(github_calls.load(AtomicOrdering::SeqCst), 1);
        assert_eq!(gitlab_calls.load(AtomicOrdering::SeqCst), 0);
    }

    #[dsh_prelude::tokio::test]
    async fn rule_returning_a_request_creates_a_session() {
        let (runtime, created) = runtime().await;
        runtime
            .register(Arc::new(RecordingRule {
                id: WebhookRuleId::new("gh"),
                kind: "github".into(),
                calls: Arc::new(AtomicUsize::new(0)),
                request: Some(WebhookSessionRequest {
                    workspace_path: "/tmp/ws".into(),
                    title: "T".into(),
                    prompt: "P".into(),
                    agent_preset: "default".into(),
                    permission_preset: "default".into(),
                    model: None,
                }),
            }))
            .await
            .unwrap();
        runtime.dispatch(&delivery()).await.unwrap();
        dsh_prelude::tokio::time::sleep(std::time::Duration::from_millis(30)).await;
        assert_eq!(created.load(AtomicOrdering::SeqCst), 1);
    }

    #[test]
    fn session_request_validation_is_strict() {
        let base = WebhookSessionRequest {
            workspace_path: "/tmp/ws".into(),
            title: "T".into(),
            prompt: "P".into(),
            agent_preset: "a".into(),
            permission_preset: "p".into(),
            model: None,
        };
        assert!(validate_session_request(&base).is_ok());
        let mut relative = base.clone();
        relative.workspace_path = "rel/path".into();
        let error = validate_session_request(&relative).expect_err("relative path");
        assert!(error.contains("workspacePath must be absolute"));
        let mut empty_title = base.clone();
        empty_title.title = "   ".into();
        assert!(validate_session_request(&empty_title).is_err());
        let mut bad_cap = base.clone();
        bad_cap.model = Some(WebhookModelSelection {
            provider: "deepseek".into(),
            model: "m".into(),
            max_tokens: Some(0),
        });
        let error = validate_session_request(&bad_cap).expect_err("zero cap");
        assert!(error.contains("positive safe integer"));
    }

    #[test]
    fn message_source_matches_the_logged_contract() {
        let source = message_source(&delivery(), &WebhookRuleId::new("r1"));
        assert_eq!(source["kind"], "webhook");
        assert_eq!(source["form"], "notice");
        assert_eq!(source["provider"], "github");
        assert_eq!(source["summary"], "github webhook handled by r1");
    }

    #[test]
    fn session_ids_carry_the_webhook_prefix() {
        assert!(session_id_for("abc").starts_with("webhook-"));
    }
}
