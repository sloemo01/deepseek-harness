//! Host Remote owner for the configuration surfaces over the settings-domain
//! seam, plus the mount point of the credentials namespace beside it.
//!
//! Ports `packages/api/settings-controller/src/index.ts`. Every remote read
//! uses the provider's redacted descriptors, so a `role('secret')` field
//! cannot ride a response. Writes expose the settings service's merge,
//! replacement, and path-addressed operations, and classify every provider
//! refusal as `settings/conflict` or `settings/rejected` with the service's
//! message.

use super::credentials::CredentialsController;
use super::opener::NativeTextFileOpener;
use super::ports::{
    CancelToken, HostServiceLocator, OpenTextFile, SettingsDescriptor, SettingsFormsPort,
    SettingsWriteError,
};
use super::validation;
use super::wire::{
    RemoteFailure, RemoteResult, SettingsDescribeValue, SettingsDocumentOpenValue,
    SettingsNamespaceView, SettingsPathOpView, SettingsSecretView, settings_conflict_details,
    settings_rejected_details,
};
use serde_json::Value;
use std::sync::Arc;

/// Missing-provider diagnostic, verbatim from the oracle.
pub const SETTINGS_ABSENT_MESSAGE: &str = "settings service is absent: mount @deepseek-ai/dsh-settings with @deepseek-ai/dsh-config-editor in the profile composition";

/// Project one redacted descriptor onto its wire view, field by field.
///
/// Direct port of the oracle's `namespaceView`: the Gateway returns a
/// business result without decoding it, so a provider whose descriptor
/// carried extra enumerable properties would otherwise serialize them to the
/// caller. In Rust the descriptor type is closed, but the copy is kept
/// explicit so the projection remains the single place the wire shape is
/// assembled.
fn namespace_view(descriptor: &SettingsDescriptor) -> SettingsNamespaceView {
    SettingsNamespaceView {
        ns: descriptor.ns.clone(),
        auto_generate: descriptor.auto_generate,
        schema: descriptor.schema.clone(),
        value: descriptor.value.clone(),
        base: descriptor.base.clone(),
        user: descriptor.user.clone(),
        applies: descriptor.applies,
        secrets: descriptor
            .secrets
            .clone()
            .unwrap_or_default()
            .into_iter()
            .map(|(path, set)| SettingsSecretView { path, set })
            .collect(),
        revision: descriptor.revision,
    }
}

/// The three write modes the namespace exposes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WriteMode {
    Update,
    Replace,
    Mutate,
}

impl WriteMode {
    fn as_str(self) -> &'static str {
        match self {
            Self::Update => "update",
            Self::Replace => "replace",
            Self::Mutate => "mutate",
        }
    }
}

/// Write payload of one write call, mirroring the oracle's `input` union.
pub enum SettingsWriteInput {
    /// Fields merged into the user section (`update`).
    Patch(serde_json::Map<String, Value>),
    /// Complete replacement user section (`replace`).
    Section(serde_json::Map<String, Value>),
    /// Path-addressed edits applied in order (`mutate`).
    Ops(Vec<SettingsPathOpView>),
}

/// Host service backing the generated `remote.settings` namespace.
pub struct SettingsController {
    locator: Arc<dyn HostServiceLocator>,
    opener: Arc<dyn OpenTextFile>,
    credentials: CredentialsController,
}

impl SettingsController {
    /// Register the settings namespace with the production native opener and
    /// mount the credentials namespace beside it. Both namespaces stay
    /// registered when a provider is absent so calls can return the
    /// configuration API's actionable missing-provider diagnostic.
    pub fn new(locator: Arc<dyn HostServiceLocator>) -> Self {
        Self::with_opener(locator, Arc::new(NativeTextFileOpener::detect()))
    }

    /// Register with a replaceable text-editor integration, mirroring the
    /// oracle's `SettingsControllerInternals`.
    pub fn with_opener(
        locator: Arc<dyn HostServiceLocator>,
        opener: Arc<dyn OpenTextFile>,
    ) -> Self {
        Self {
            credentials: CredentialsController::new(Arc::clone(&locator)),
            locator,
            opener,
        }
    }

    /// The Cordis service key this controller mounts under.
    pub fn service_key() -> &'static str {
        "settingsController"
    }

    /// The Remote namespace this controller serves.
    pub fn namespace() -> &'static str {
        "settings"
    }

    /// The namespace's published methods in declaration order, mirroring the
    /// oracle's `remoteMethods` answer.
    pub fn remote_methods() -> &'static [&'static str] {
        &[
            "describe",
            "update",
            "replace",
            "mutate",
            "openSettingsDocument",
        ]
    }

    /// The credentials namespace mounted beside this one, as the oracle's
    /// constructor mounts `CredentialsController` through `ctx.plugin`.
    pub fn credentials_controller(&self) -> &CredentialsController {
        &self.credentials
    }

    /// Resolve the optional provider or report how to supply it.
    fn provider(&self) -> RemoteResult<Arc<dyn SettingsFormsPort>> {
        self.locator
            .settings()
            .ok_or_else(|| RemoteFailure::internal(SETTINGS_ABSENT_MESSAGE))
    }

    /// Describe every registered namespace for a configuration page: redacted
    /// layered values plus the serialized schema the page renders its form
    /// from.
    pub fn describe(&self) -> RemoteResult<SettingsDescribeValue> {
        let settings = self.provider()?;
        Ok(SettingsDescribeValue {
            writable: settings.writable(),
            // The oracle reports the local document as present unconditionally:
            // the configuration editor serving this deployment owns it by
            // construction, and the flag exists for the wire rather than for
            // a state this Host can observe.
            has_document: true,
            namespaces: settings
                .describe_redacted()
                .iter()
                .map(namespace_view)
                .collect(),
        })
    }

    /// Merge a patch into one namespace's stored user section.
    pub async fn update(
        &self,
        ns: String,
        patch: serde_json::Map<String, Value>,
        expected_revision: Option<i64>,
    ) -> RemoteResult<SettingsNamespaceView> {
        self.write(
            ns,
            WriteMode::Update,
            SettingsWriteInput::Patch(patch),
            expected_revision,
        )
        .await
    }

    /// Replace one namespace's stored user section wholesale.
    pub async fn replace(
        &self,
        ns: String,
        section: serde_json::Map<String, Value>,
        expected_revision: Option<i64>,
    ) -> RemoteResult<SettingsNamespaceView> {
        self.write(
            ns,
            WriteMode::Replace,
            SettingsWriteInput::Section(section),
            expected_revision,
        )
        .await
    }

    /// Apply path-addressed edits to one namespace's user section, resolved
    /// against the section as stored rather than against whatever the caller
    /// last read, then answer with that namespace's new redacted view.
    pub async fn mutate(
        &self,
        ns: String,
        ops: Vec<SettingsPathOpView>,
        expected_revision: Option<i64>,
    ) -> RemoteResult<SettingsNamespaceView> {
        self.write(
            ns,
            WriteMode::Mutate,
            SettingsWriteInput::Ops(ops),
            expected_revision,
        )
        .await
    }

    /// Materialize the provider-owned settings document and open it in a
    /// native text editor.
    ///
    /// Abort terminates preparation or the native command, and each awaited
    /// stage re-reads the cancellation bit exactly where the oracle does.
    pub async fn open_settings_document(
        &self,
        signal: CancelToken,
    ) -> RemoteResult<SettingsDocumentOpenValue> {
        let settings = self.provider()?;
        if signal.is_cancelled() {
            return Err(RemoteFailure::cancelled(
                "settings document open was aborted",
            ));
        }
        let path = match settings.prepare_document().await {
            Ok(path) => path,
            Err(message) => {
                if signal.is_cancelled() {
                    return Err(RemoteFailure::cancelled(
                        "settings document preparation was aborted",
                    ));
                }
                return Err(RemoteFailure::internal(format!(
                    "settings document preparation failed: {message}"
                )));
            }
        };
        if signal.is_cancelled() {
            return Err(RemoteFailure::cancelled(
                "settings document open was aborted",
            ));
        }
        match self.opener.open_text_file(&path, signal.clone()).await {
            Ok(()) => Ok(SettingsDocumentOpenValue { opened: true }),
            Err(message) => {
                if signal.is_cancelled() {
                    return Err(RemoteFailure::cancelled(
                        "settings document open was aborted",
                    ));
                }
                Err(RemoteFailure::internal(format!(
                    "path open failed: {message}"
                )))
            }
        }
    }

    /// Validate, dispatch, classify, and re-read one write, exactly the
    /// oracle's private `write` flow.
    async fn write(
        &self,
        ns: String,
        mode: WriteMode,
        input: SettingsWriteInput,
        expected_revision: Option<i64>,
    ) -> RemoteResult<SettingsNamespaceView> {
        if let Err(issues) = validation::validate_settings_namespace(&ns) {
            return Err(RemoteFailure::bad_request(
                format!("invalid payload for settings.{}", mode.as_str()),
                issues,
            ));
        }
        let settings = self.provider()?;
        let outcome = match input {
            SettingsWriteInput::Patch(patch) => {
                settings.update(&ns, patch, expected_revision).await
            }
            SettingsWriteInput::Section(section) => {
                settings.replace(&ns, section, expected_revision).await
            }
            SettingsWriteInput::Ops(ops) => settings.mutate(&ns, ops, expected_revision).await,
        };
        if let Err(error) = outcome {
            return Err(rejected(&ns, error));
        }
        let descriptor = settings
            .describe_redacted()
            .into_iter()
            .find(|candidate| candidate.ns == ns);
        match descriptor {
            Some(descriptor) => Ok(namespace_view(&descriptor)),
            // The write committed but the namespace vanished before this read:
            // only a concurrent registrant disposal can produce it.
            None => Err(RemoteFailure::internal(format!(
                "settings namespace \"{ns}\" was disposed after the {}",
                mode.as_str()
            ))),
        }
    }
}

/// Classify one seam refusal. A stale writer is its own outcome, not a
/// malformed request: the client must re-read and re-apply rather than treat
/// the write as invalid.
fn rejected(ns: &str, error: SettingsWriteError) -> RemoteFailure {
    match error {
        SettingsWriteError::Conflict(facts) => RemoteFailure::new(
            "settings/conflict",
            facts.message,
            settings_conflict_details(ns, facts.expected, facts.actual),
        ),
        SettingsWriteError::Rejected(message) => {
            RemoteFailure::new("settings/rejected", message, settings_rejected_details(ns))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u006b::ports::{SettingsConflictFacts, StaticServiceLocator};
    use async_trait::async_trait;
    use serde_json::json;
    use std::sync::Mutex;

    /// In-memory settings provider implementing the seam's merge/conflict
    /// semantics closely enough to exercise the controller's classification.
    struct MemorySettings {
        writable: bool,
        revision: Mutex<i64>,
        section: Mutex<serde_json::Map<String, Value>>,
        removed_after_write: Mutex<bool>,
    }

    impl MemorySettings {
        fn new() -> Self {
            Self {
                writable: true,
                revision: Mutex::new(0),
                section: Mutex::new(serde_json::Map::new()),
                removed_after_write: Mutex::new(false),
            }
        }

        fn descriptor(&self, revision: i64) -> SettingsDescriptor {
            let user = self.section.lock().unwrap().clone();
            SettingsDescriptor {
                ns: "default-model".to_owned(),
                auto_generate: true,
                schema: json!({}),
                value: Value::Object(user.clone()),
                base: None,
                user: Some(Value::Object(user)),
                revision,
                applies: crate::units::u006b::wire::SettingsApplies::Live,
                secrets: None,
            }
        }

        fn check_revision(&self, expected_revision: Option<i64>) -> Result<(), SettingsWriteError> {
            let actual = *self.revision.lock().unwrap();
            if let Some(expected) = expected_revision
                && expected != actual
            {
                return Err(SettingsWriteError::Conflict(SettingsConflictFacts {
                    message: format!(
                        "settings namespace \"default-model\" changed since it was read (expected revision {expected}, now {actual})"
                    ),
                    expected,
                    actual,
                }));
            }
            Ok(())
        }

        fn commit(&self) {
            *self.revision.lock().unwrap() += 1;
        }
    }

    #[async_trait]
    impl SettingsFormsPort for MemorySettings {
        fn writable(&self) -> bool {
            self.writable
        }

        fn describe_redacted(&self) -> Vec<SettingsDescriptor> {
            if *self.removed_after_write.lock().unwrap() {
                return Vec::new();
            }
            vec![self.descriptor(*self.revision.lock().unwrap())]
        }

        async fn update(
            &self,
            ns: &str,
            patch: serde_json::Map<String, Value>,
            expected_revision: Option<i64>,
        ) -> Result<(), SettingsWriteError> {
            if ns != "default-model" {
                return Err(SettingsWriteError::Rejected(format!(
                    "settings namespace \"{ns}\" is not registered"
                )));
            }
            self.check_revision(expected_revision)?;
            for (key, value) in patch {
                self.section.lock().unwrap().insert(key, value);
            }
            self.commit();
            Ok(())
        }

        async fn replace(
            &self,
            ns: &str,
            section: serde_json::Map<String, Value>,
            expected_revision: Option<i64>,
        ) -> Result<(), SettingsWriteError> {
            if ns != "default-model" {
                return Err(SettingsWriteError::Rejected(format!(
                    "settings namespace \"{ns}\" is not registered"
                )));
            }
            self.check_revision(expected_revision)?;
            *self.section.lock().unwrap() = section;
            self.commit();
            Ok(())
        }

        async fn mutate(
            &self,
            ns: &str,
            ops: Vec<SettingsPathOpView>,
            expected_revision: Option<i64>,
        ) -> Result<(), SettingsWriteError> {
            if ns != "default-model" {
                return Err(SettingsWriteError::Rejected(format!(
                    "settings namespace \"{ns}\" is not registered"
                )));
            }
            self.check_revision(expected_revision)?;
            let mut section = self.section.lock().unwrap();
            for op in ops {
                match op {
                    SettingsPathOpView::Set { path, value } if path.len() == 1 => {
                        section.insert(path[0].clone(), value);
                    }
                    SettingsPathOpView::Unset { path } if path.len() == 1 => {
                        section.remove(&path[0]);
                    }
                    _ => {
                        return Err(SettingsWriteError::Rejected(
                            "test provider supports single-key paths only".to_owned(),
                        ));
                    }
                }
            }
            drop(section);
            self.commit();
            Ok(())
        }

        async fn prepare_document(&self) -> Result<String, String> {
            Ok("/tmp/cordis.patch.yml".to_owned())
        }
    }

    struct RecordingOpener {
        opened: Mutex<Vec<String>>,
        failure: Mutex<Option<String>>,
    }

    impl RecordingOpener {
        fn new() -> Self {
            Self {
                opened: Mutex::new(Vec::new()),
                failure: Mutex::new(None),
            }
        }
    }

    #[async_trait]
    impl OpenTextFile for RecordingOpener {
        async fn open_text_file(&self, path: &str, _signal: CancelToken) -> Result<(), String> {
            if let Some(failure) = self.failure.lock().unwrap().clone() {
                return Err(failure);
            }
            self.opened.lock().unwrap().push(path.to_owned());
            Ok(())
        }
    }

    fn boot() -> (
        SettingsController,
        Arc<MemorySettings>,
        Arc<RecordingOpener>,
    ) {
        let settings = Arc::new(MemorySettings::new());
        let opener = Arc::new(RecordingOpener::new());
        let locator = Arc::new(StaticServiceLocator {
            settings: Some(settings.clone()),
            credentials: None,
        });
        let controller = SettingsController::with_opener(locator, opener.clone());
        (controller, settings, opener)
    }

    #[test]
    fn namespace_metadata_matches_the_oracle() {
        assert_eq!(SettingsController::service_key(), "settingsController");
        assert_eq!(SettingsController::namespace(), "settings");
        assert_eq!(
            SettingsController::remote_methods(),
            &[
                "describe",
                "update",
                "replace",
                "mutate",
                "openSettingsDocument"
            ]
        );
        assert_eq!(CredentialsController::namespace(), "credentials");
    }

    #[tokio::test]
    async fn describe_reports_deployment_facts_and_views() {
        let (controller, settings, _opener) = boot();
        settings
            .update("default-model", serde_json::Map::new(), None)
            .await
            .unwrap();
        let described = controller.describe().unwrap();
        assert!(described.writable);
        assert!(described.has_document);
        assert_eq!(described.namespaces.len(), 1);
        assert_eq!(described.namespaces[0].ns, "default-model");
        assert_eq!(described.namespaces[0].revision, 1);
        assert!(described.namespaces[0].secrets.is_empty());
    }

    #[tokio::test]
    async fn missing_provider_reports_actionable_internal_error() {
        let controller = SettingsController::with_opener(
            Arc::new(StaticServiceLocator::default()),
            Arc::new(RecordingOpener::new()),
        );
        assert_eq!(controller.describe().unwrap_err().code, "gateway/internal");
        assert_eq!(
            controller.describe().unwrap_err().message,
            SETTINGS_ABSENT_MESSAGE
        );
        let failure = controller
            .update("missing".to_owned(), serde_json::Map::new(), None)
            .await
            .unwrap_err();
        assert_eq!(failure.code, "gateway/internal");
    }

    #[tokio::test]
    async fn mutate_commits_and_update_with_stale_revision_conflicts() {
        let (controller, _settings, _opener) = boot();
        let described = controller.describe().unwrap();
        let view = &described.namespaces[0];
        let saved = controller
            .mutate(
                view.ns.clone(),
                vec![SettingsPathOpView::Set {
                    path: vec!["model".to_owned()],
                    value: json!("next"),
                }],
                Some(view.revision),
            )
            .await
            .unwrap();
        assert_eq!(saved.value, json!({ "model": "next" }));
        let conflict = controller
            .update(
                "default-model".to_owned(),
                serde_json::Map::from_iter([("model".to_owned(), json!("stale"))]),
                Some(view.revision),
            )
            .await
            .unwrap_err();
        assert_eq!(conflict.code, "settings/conflict");
        assert_eq!(
            conflict.details,
            json!({ "ns": "default-model", "expected": view.revision, "actual": saved.revision })
        );
    }

    #[tokio::test]
    async fn write_refusals_are_classified() {
        let (controller, _settings, _opener) = boot();
        let empty_ns = controller
            .update(String::new(), serde_json::Map::new(), None)
            .await
            .unwrap_err();
        assert_eq!(empty_ns.code, "gateway/bad-request");
        assert_eq!(empty_ns.message, "invalid payload for settings.update");
        let missing = controller
            .update("missing".to_owned(), serde_json::Map::new(), None)
            .await
            .unwrap_err();
        assert_eq!(missing.code, "settings/rejected");
        assert_eq!(missing.details, json!({ "ns": "missing" }));
    }

    #[tokio::test]
    async fn replace_returns_the_new_view() {
        let (controller, _settings, _opener) = boot();
        controller
            .mutate(
                "default-model".to_owned(),
                vec![SettingsPathOpView::Set {
                    path: vec!["model".to_owned()],
                    value: json!("next"),
                }],
                None,
            )
            .await
            .unwrap();
        let replaced = controller
            .replace("default-model".to_owned(), serde_json::Map::new(), None)
            .await
            .unwrap();
        assert_eq!(replaced.value, json!({}));
    }

    #[tokio::test]
    async fn absent_optional_layers_are_omitted_from_the_wire() {
        let (controller, _settings, _opener) = boot();
        let described = controller.describe().unwrap();
        let serialized = serde_json::to_value(&described.namespaces[0]).unwrap();
        // `base` is None in the fixture and must not serialize, matching the
        // oracle's conditional-spread projection.
        assert!(serialized.get("base").is_none());
        assert!(serialized.get("user").is_some());
    }

    #[tokio::test]
    async fn namespace_disposed_after_write_is_internal() {
        let (controller, settings, _opener) = boot();
        *settings.removed_after_write.lock().unwrap() = true;
        let failure = controller
            .update("default-model".to_owned(), serde_json::Map::new(), None)
            .await
            .unwrap_err();
        assert_eq!(failure.code, "gateway/internal");
        assert_eq!(
            failure.message,
            "settings namespace \"default-model\" was disposed after the update"
        );
    }

    #[tokio::test]
    async fn open_document_hands_the_prepared_path_to_the_opener() {
        let (controller, _settings, opener) = boot();
        let opened = controller
            .open_settings_document(CancelToken::new())
            .await
            .unwrap();
        assert!(opened.opened);
        assert_eq!(
            opener.opened.lock().unwrap().as_slice(),
            &["/tmp/cordis.patch.yml"]
        );
    }

    #[tokio::test]
    async fn open_document_classifies_opener_failure_and_cancellation() {
        let (controller, _settings, opener) = boot();
        *opener.failure.lock().unwrap() = Some("no editor".to_owned());
        let failure = controller
            .open_settings_document(CancelToken::new())
            .await
            .unwrap_err();
        assert_eq!(failure.code, "gateway/internal");
        assert_eq!(failure.message, "path open failed: no editor");

        let cancelled = CancelToken::new();
        cancelled.cancel();
        let failure = controller
            .open_settings_document(cancelled)
            .await
            .unwrap_err();
        assert_eq!(failure.code, "gateway/cancelled");
        assert_eq!(failure.message, "settings document open was aborted");
    }

    #[tokio::test]
    async fn preparation_failure_and_aborted_preparation_are_distinguished() {
        struct FailingPrepare;
        #[async_trait]
        impl SettingsFormsPort for FailingPrepare {
            fn writable(&self) -> bool {
                true
            }
            fn describe_redacted(&self) -> Vec<SettingsDescriptor> {
                Vec::new()
            }
            async fn update(
                &self,
                _ns: &str,
                _patch: serde_json::Map<String, Value>,
                _expected_revision: Option<i64>,
            ) -> Result<(), SettingsWriteError> {
                unreachable!()
            }
            async fn replace(
                &self,
                _ns: &str,
                _section: serde_json::Map<String, Value>,
                _expected_revision: Option<i64>,
            ) -> Result<(), SettingsWriteError> {
                unreachable!()
            }
            async fn mutate(
                &self,
                _ns: &str,
                _ops: Vec<SettingsPathOpView>,
                _expected_revision: Option<i64>,
            ) -> Result<(), SettingsWriteError> {
                unreachable!()
            }
            async fn prepare_document(&self) -> Result<String, String> {
                Err("unreadable profile".to_owned())
            }
        }
        let controller = SettingsController::with_opener(
            Arc::new(StaticServiceLocator {
                settings: Some(Arc::new(FailingPrepare)),
                credentials: None,
            }),
            Arc::new(RecordingOpener::new()),
        );
        let failure = controller
            .open_settings_document(CancelToken::new())
            .await
            .unwrap_err();
        assert_eq!(failure.code, "gateway/internal");
        assert_eq!(
            failure.message,
            "settings document preparation failed: unreadable profile"
        );
    }

    #[tokio::test]
    async fn cancellation_during_preparation_skips_the_open() {
        struct SlowPrepare;
        #[async_trait]
        impl SettingsFormsPort for SlowPrepare {
            fn writable(&self) -> bool {
                true
            }
            fn describe_redacted(&self) -> Vec<SettingsDescriptor> {
                Vec::new()
            }
            async fn update(
                &self,
                _ns: &str,
                _patch: serde_json::Map<String, Value>,
                _expected_revision: Option<i64>,
            ) -> Result<(), SettingsWriteError> {
                unreachable!()
            }
            async fn replace(
                &self,
                _ns: &str,
                _section: serde_json::Map<String, Value>,
                _expected_revision: Option<i64>,
            ) -> Result<(), SettingsWriteError> {
                unreachable!()
            }
            async fn mutate(
                &self,
                _ns: &str,
                _ops: Vec<SettingsPathOpView>,
                _expected_revision: Option<i64>,
            ) -> Result<(), SettingsWriteError> {
                unreachable!()
            }
            async fn prepare_document(&self) -> Result<String, String> {
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                Ok("/tmp/cordis.patch.yml".to_owned())
            }
        }
        let opener = Arc::new(RecordingOpener::new());
        let controller = SettingsController::with_opener(
            Arc::new(StaticServiceLocator {
                settings: Some(Arc::new(SlowPrepare)),
                credentials: None,
            }),
            opener.clone(),
        );
        let token = CancelToken::new();
        let opening = controller.open_settings_document(token.clone());
        let canceller = token.clone();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            canceller.cancel();
        });
        let failure = opening.await.unwrap_err();
        assert_eq!(failure.code, "gateway/cancelled");
        assert!(opener.opened.lock().unwrap().is_empty());
    }
}
