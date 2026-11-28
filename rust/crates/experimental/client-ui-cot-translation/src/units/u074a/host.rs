//! Host access to machine translation of displayed reasoning.

use std::sync::{Arc, RwLock};

use dsh_experimental_translator::units::u075b::{
    TranslationError, TranslationErrorCode, TranslationProvider, TranslationRequest,
    TranslationSpec,
};
use dsh_prelude::async_trait;
use dsh_prelude::serde::{Deserialize, Serialize};

use super::abort::{AbortError, AbortSignal};
use super::types::{CotTranslationPreferences, CotTranslationSnapshot, valid_language_preference};

/// Live preferences presented on the bundle's Plugins page.
#[derive(Debug)]
pub struct CotTranslationConfig {
    provider: RwLock<TranslationProvider>,
    target_language: RwLock<String>,
}

impl Clone for CotTranslationConfig {
    fn clone(&self) -> Self {
        Self {
            provider: RwLock::new(self.provider()),
            target_language: RwLock::new(self.target_language()),
        }
    }
}

impl Default for CotTranslationConfig {
    fn default() -> Self {
        Self {
            provider: RwLock::new(TranslationProvider::Bing),
            target_language: RwLock::new("auto".to_owned()),
        }
    }
}

impl CotTranslationConfig {
    /// Validated schema equivalent: provider defaults to Bing and language to `auto`.
    pub fn new(
        provider: Option<TranslationProvider>,
        target_language: Option<String>,
    ) -> Result<Self, String> {
        let target = target_language.unwrap_or_else(|| "auto".to_owned());
        if !valid_language_preference(&target) {
            return Err("targetLanguage does not match the accepted language pattern".to_owned());
        }
        Ok(Self {
            provider: RwLock::new(provider.unwrap_or(TranslationProvider::Bing)),
            target_language: RwLock::new(target),
        })
    }

    pub fn provider(&self) -> TranslationProvider {
        *self.provider.read().expect("provider preference poisoned")
    }

    pub fn target_language(&self) -> String {
        self.target_language
            .read()
            .expect("language preference poisoned")
            .clone()
    }

    /// Volatile provider update used by live configuration.
    pub fn set_provider(&self, provider: TranslationProvider) {
        *self.provider.write().expect("provider preference poisoned") = provider;
    }

    /// Volatile target-language update. Invalid deployment input is rejected loudly.
    pub fn set_target_language(&self, target_language: impl Into<String>) -> Result<(), String> {
        let value = target_language.into();
        if !valid_language_preference(&value) {
            return Err("targetLanguage does not match the accepted language pattern".to_owned());
        }
        *self
            .target_language
            .write()
            .expect("language preference poisoned") = value;
        Ok(())
    }

    pub fn preferences(&self) -> CotTranslationPreferences {
        CotTranslationPreferences {
            provider: self.provider(),
            target_language: self.target_language(),
        }
    }
}

/// Backend failure. The structured translator variant preserves its error code
/// so only a real `TRANSLATION_SESSION_INACTIVE` joins Session activation.
#[derive(Debug, thiserror::Error)]
pub enum CotBackendError {
    #[error("{0}")]
    Translation(#[from] TranslationError),
    #[error("{0}")]
    Message(String),
}

impl CotBackendError {
    pub fn message(message: impl Into<String>) -> Self {
        Self::Message(message.into())
    }
}

/// The translator service surface consumed by this controller.
#[async_trait]
pub trait CotTranslatorBackend: Send + Sync {
    fn max_text_chars(&self) -> usize;
    async fn available_providers(
        &self,
        signal: AbortSignal,
    ) -> Result<Vec<TranslationProvider>, CotBackendError>;
    fn resolve(&self, request: TranslationRequest) -> Result<TranslationSpec, CotBackendError>;
    async fn translate(
        &self,
        spec: TranslationSpec,
        signal: AbortSignal,
    ) -> Result<String, CotBackendError>;
}

/// Ordinary GUI Session activation. Success means the Session is owned or
/// activated; no model turn or inference is represented by this seam.
#[async_trait]
pub trait SessionActivator: Send + Sync {
    async fn resolve_agent(&self, session_id: &str) -> Result<(), String>;
}

/// Redacted Remote error visible to the browser.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, thiserror::Error)]
#[error("{message}")]
pub struct CotTranslationRemoteError {
    pub code: String,
    pub message: String,
    pub details: serde_json::Map<String, serde_json::Value>,
}

impl CotTranslationRemoteError {
    pub fn failed() -> Self {
        Self {
            code: "cotTranslation/failed".to_owned(),
            message: "Translation failed".to_owned(),
            details: serde_json::Map::new(),
        }
    }
}

/// Public controller error. Cancellation retains the caller's exact reason;
/// provider, activation, and routing failures are redacted in `translate`.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum CotTranslationError {
    #[error("{0}")]
    Aborted(#[from] AbortError),
    #[error("{0}")]
    Remote(#[from] CotTranslationRemoteError),
    #[error("{0}")]
    Backend(String),
}

enum InternalFailure {
    Aborted(AbortError),
    Failed,
}

impl From<AbortError> for InternalFailure {
    fn from(value: AbortError) -> Self {
        Self::Aborted(value)
    }
}

type WarningSink = Arc<dyn Fn(&str) + Send + Sync>;

fn no_warning(_: &str) {}

/// Optional reasoning translation delegates Session-bound storage to the translator.
pub struct CotTranslationController {
    config: CotTranslationConfig,
    translator: Arc<dyn CotTranslatorBackend>,
    activator: Arc<dyn SessionActivator>,
    warn: WarningSink,
}

impl CotTranslationController {
    pub fn new(
        config: CotTranslationConfig,
        translator: Arc<dyn CotTranslatorBackend>,
        activator: Arc<dyn SessionActivator>,
    ) -> Self {
        Self::with_warning_sink(config, translator, activator, Arc::new(no_warning))
    }

    pub fn with_warning_sink(
        config: CotTranslationConfig,
        translator: Arc<dyn CotTranslatorBackend>,
        activator: Arc<dyn SessionActivator>,
        warn: WarningSink,
    ) -> Self {
        Self {
            config,
            translator,
            activator,
            warn,
        }
    }

    pub fn config(&self) -> &CotTranslationConfig {
        &self.config
    }

    /// Read accepted translation preferences and the current request limit without sending text.
    pub async fn limits(
        &self,
        signal: AbortSignal,
    ) -> Result<CotTranslationSnapshot, CotTranslationError> {
        signal.throw_if_aborted()?;
        let available_providers = self
            .translator
            .available_providers(signal.clone())
            .await
            .map_err(|error| CotTranslationError::Backend(error.to_string()))?;
        signal.throw_if_aborted()?;
        Ok(CotTranslationSnapshot {
            max_text_chars: self.translator.max_text_chars(),
            preferences: self.config.preferences(),
            available_providers,
        })
    }

    /// Translate one displayed fragment through the reader's selected provider.
    ///
    /// Failures omit the source and provider response. Cancellation stops this
    /// caller's wait, not shared Session activation.
    pub async fn translate(
        &self,
        request: TranslationRequest,
        signal: AbortSignal,
    ) -> Result<String, CotTranslationError> {
        match self.translate_inner(request, signal.clone()).await {
            Ok(text) => Ok(text),
            Err(InternalFailure::Aborted(error)) => Err(error.into()),
            Err(InternalFailure::Failed) => {
                if signal.is_aborted() {
                    Err(signal
                        .throw_if_aborted()
                        .expect_err("aborted signal")
                        .into())
                } else {
                    Err(CotTranslationRemoteError::failed().into())
                }
            }
        }
    }

    async fn translate_inner(
        &self,
        request: TranslationRequest,
        signal: AbortSignal,
    ) -> Result<String, InternalFailure> {
        signal.throw_if_aborted()?;
        let spec = self
            .resolve_selected(request)
            .map_err(|_| InternalFailure::Failed)?;
        match self
            .translator
            .translate(spec.clone(), signal.clone())
            .await
        {
            Ok(text) => return Ok(text),
            Err(error) => {
                let inactive = matches!(
                    error,
                    CotBackendError::Translation(TranslationError {
                        code: TranslationErrorCode::SessionInactive,
                        ..
                    })
                );
                if !inactive || spec.session_id.is_none() {
                    return Err(InternalFailure::Failed);
                }
            }
        }

        signal.throw_if_aborted()?;
        let session_id = spec
            .session_id
            .clone()
            .expect("inactive translation with a session was checked");
        let activator = self.activator.clone();
        let activation_signal = signal.clone();
        let warn = self.warn.clone();
        let mut activation = tokio::spawn(async move {
            let result = activator.resolve_agent(&session_id).await;
            if result.is_err() && activation_signal.is_aborted() {
                warn("Reasoning translation Session activation failed after cancellation");
            }
            result
        });

        tokio::select! {
            _ = signal.cancelled() => {
                return Err(signal.throw_if_aborted().expect_err("aborted signal").into());
            }
            settled = &mut activation => {
                match settled {
                    Ok(Ok(())) => {}
                    Ok(Err(_)) | Err(_) => return Err(InternalFailure::Failed),
                }
            }
        }
        signal.throw_if_aborted()?;

        let retry_request = TranslationRequest {
            text: spec.text.clone(),
            target_language: spec.target_language.clone(),
            source_language: Some(spec.source_language.clone()),
            provider: Some(spec.provider),
            session_id: spec.session_id.clone(),
        };
        let retry_spec = self
            .resolve_selected(retry_request)
            .map_err(|_| InternalFailure::Failed)?;
        self.translator
            .translate(retry_spec, signal)
            .await
            .map_err(|_| InternalFailure::Failed)
    }

    /// Enforce accepted routing before the translator's saved-result lookup or dispatch.
    pub fn resolve_selected(
        &self,
        mut request: TranslationRequest,
    ) -> Result<TranslationSpec, String> {
        let accepted = self.config.provider();
        let provider = request.provider.unwrap_or(accepted);
        if provider != accepted {
            return Err("Translation provider is not selected".to_owned());
        }
        let target_language = self.config.target_language();
        if target_language != "auto" && request.target_language != target_language {
            return Err("Translation language is not selected".to_owned());
        }
        request.provider = Some(provider);
        self.translator
            .resolve(request)
            .map_err(|error| error.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::super::abort::AbortController;
    use super::*;
    use std::sync::Mutex;

    #[derive(Default)]
    struct Backend {
        resolve_calls: Mutex<Vec<TranslationRequest>>,
        translate_calls: Mutex<Vec<TranslationSpec>>,
        inactive_once: Mutex<bool>,
    }

    #[async_trait]
    impl CotTranslatorBackend for Backend {
        fn max_text_chars(&self) -> usize {
            32
        }
        async fn available_providers(
            &self,
            _signal: AbortSignal,
        ) -> Result<Vec<TranslationProvider>, CotBackendError> {
            Ok(vec![TranslationProvider::Bing, TranslationProvider::Google])
        }
        fn resolve(&self, request: TranslationRequest) -> Result<TranslationSpec, CotBackendError> {
            self.resolve_calls.lock().unwrap().push(request.clone());
            Ok(TranslationSpec {
                text: request.text,
                target_language: request.target_language,
                source_language: request.source_language.unwrap_or_else(|| "auto".into()),
                provider: request.provider.unwrap_or(TranslationProvider::Bing),
                session_id: request.session_id,
            })
        }
        async fn translate(
            &self,
            spec: TranslationSpec,
            _signal: AbortSignal,
        ) -> Result<String, CotBackendError> {
            self.translate_calls.lock().unwrap().push(spec);
            let mut inactive = self.inactive_once.lock().unwrap();
            if *inactive {
                *inactive = false;
                return Err(TranslationError::new(
                    TranslationErrorCode::SessionInactive,
                    "Session is inactive",
                )
                .into());
            }
            Ok("translated".to_owned())
        }
    }

    struct Activator {
        calls: Mutex<Vec<String>>,
    }

    #[async_trait]
    impl SessionActivator for Activator {
        async fn resolve_agent(&self, session_id: &str) -> Result<(), String> {
            self.calls.lock().unwrap().push(session_id.to_owned());
            Ok(())
        }
    }

    fn fixture(
        provider: TranslationProvider,
    ) -> (CotTranslationController, Arc<Backend>, Arc<Activator>) {
        let backend = Arc::new(Backend::default());
        let activator = Arc::new(Activator {
            calls: Mutex::new(Vec::new()),
        });
        (
            CotTranslationController::new(
                CotTranslationConfig::new(Some(provider), None).unwrap(),
                backend.clone(),
                activator.clone(),
            ),
            backend,
            activator,
        )
    }

    #[tokio::test]
    async fn limits_do_not_translate_and_use_preferences() {
        let (controller, backend, _) = fixture(TranslationProvider::Google);
        let snapshot = controller
            .limits(AbortController::new().signal())
            .await
            .unwrap();
        assert_eq!(snapshot.max_text_chars, 32);
        assert_eq!(snapshot.preferences.provider, TranslationProvider::Google);
        assert_eq!(
            snapshot.available_providers,
            vec![TranslationProvider::Bing, TranslationProvider::Google]
        );
        assert!(backend.translate_calls.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn rejects_unselected_provider_before_lookup_or_dispatch() {
        let (controller, backend, _) = fixture(TranslationProvider::Bing);
        let error = controller
            .translate(
                TranslationRequest {
                    text: "private original".into(),
                    target_language: "ja".into(),
                    source_language: None,
                    provider: Some(TranslationProvider::Google),
                    session_id: None,
                },
                AbortController::new().signal(),
            )
            .await
            .unwrap_err();
        assert!(matches!(
            error,
            CotTranslationError::Remote(remote)
                if remote.code == "cotTranslation/failed"
                    && remote.message == "Translation failed"
                    && remote.details.is_empty()
        ));
        assert!(backend.resolve_calls.lock().unwrap().is_empty());
        assert!(backend.translate_calls.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn inactive_session_activates_and_retries_once() {
        let (controller, backend, activator) = fixture(TranslationProvider::Bing);
        *backend.inactive_once.lock().unwrap() = true;
        let result = controller
            .translate(
                TranslationRequest {
                    text: "original".into(),
                    target_language: "zh".into(),
                    source_language: None,
                    provider: None,
                    session_id: Some("source".into()),
                },
                AbortController::new().signal(),
            )
            .await
            .unwrap();
        assert_eq!(result, "translated");
        assert_eq!(activator.calls.lock().unwrap().as_slice(), ["source"]);
        let calls = backend.translate_calls.lock().unwrap();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0], calls[1]);
    }

    #[tokio::test]
    async fn accepted_explicit_language_is_rechecked() {
        let (controller, backend, activator) = fixture(TranslationProvider::Bing);
        controller
            .config
            .set_target_language("ja".to_owned())
            .unwrap();
        let error = controller
            .translate(
                TranslationRequest {
                    text: "private original".into(),
                    target_language: "zh".into(),
                    source_language: None,
                    provider: Some(TranslationProvider::Bing),
                    session_id: None,
                },
                AbortController::new().signal(),
            )
            .await
            .unwrap_err();
        assert!(matches!(error, CotTranslationError::Remote(_)));
        assert!(backend.resolve_calls.lock().unwrap().is_empty());
        assert!(activator.calls.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn pre_cancelled_translation_preserves_reason() {
        let (controller, backend, _) = fixture(TranslationProvider::Bing);
        let error = controller
            .translate(
                TranslationRequest {
                    text: "private original".into(),
                    target_language: "ja".into(),
                    source_language: None,
                    provider: None,
                    session_id: None,
                },
                AbortSignal::aborted("cancelled"),
            )
            .await
            .unwrap_err();
        assert!(matches!(
            error,
            CotTranslationError::Aborted(abort) if abort.reason == "cancelled"
        ));
        assert!(backend.translate_calls.lock().unwrap().is_empty());
    }
}
