//! Rust implementation of `packages/experimental/client-ui-cot-translation`.
//!
//! The unit covers both product faces in the assigned package: the Host routing
//! controller, cancellation and failure redaction, UTF-16 paragraph
//! fragmentation, sequential disclosure-owned translation, staged Plugins-page
//! preferences, the Remote metadata mirror, all eight locale dictionaries, and
//! native GPUI presentation. Browser/Cordis registry objects are represented as
//! narrow traits and injected callbacks because those integration crates are
//! outside this unit's ownership boundary.

pub mod abort;
pub mod client;
pub mod form;
pub mod host;
pub mod locales;
pub mod translation;
pub mod types;
pub mod view;

pub use abort::{AbortController, AbortError, AbortSignal};
pub use client::{
    CotClientError, CotTranslationClient, CotTranslationRemote, InvalidationCallback,
};
pub use form::{
    SettingsFieldState, SettingsFormPathOp, SettingsFormScope, SettingsFormScopeSnapshot,
    SettingsFormShell, SettingsFormStatus, SnapshotStore, TranslationFormInjected,
    TranslationFormState, TranslationPreferencesForm,
};
pub use host::{
    CotBackendError, CotTranslationConfig, CotTranslationController, CotTranslationError,
    CotTranslationRemoteError, CotTranslatorBackend, SessionActivator,
};
pub use locales::{COT_TRANSLATION_KEYS, NS, form_labels, interpolate, lookup};
pub use translation::{
    Fragment, PublishTranslation, ReasoningTranslation, TranslateText, TranslationSelection,
    TranslationState, reasoning_fragments,
};
pub use types::{
    CotProvider, CotTranslationPreferences, CotTranslationSnapshot, LANGUAGE_PREFERENCE_PATTERN,
    PROVIDER_PREFERENCE_NAMES, PROVIDER_PREFERENCES, TranslationProvider, parse_provider,
    utf16_len, valid_language_preference, valid_provider,
};
pub use view::{
    ReasoningContentLabels, ReasoningContentRenderer, ReasoningContentRequest, TranslationBodyView,
    TranslationInputRenderer, TranslationInputSpec, TranslationSettingsActions,
    TranslationSettingsView, provider_label,
};

/// Compatibility view state from the first shallow migration. The production
/// state machine is [`ReasoningTranslation`] plus [`TranslationBodyView`]; this
/// small type remains useful to integrators that only need display projection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CotTranslationStatus {
    Original,
    Loading,
    Translated,
    Failed,
    Cancelled,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CotTranslationViewState {
    pub status: CotTranslationStatus,
    pub original: String,
    pub translated: Option<String>,
    pub error: Option<String>,
    pub expanded: bool,
}

impl CotTranslationViewState {
    pub fn new(original: String) -> Self {
        Self {
            status: CotTranslationStatus::Original,
            original,
            translated: None,
            error: None,
            expanded: false,
        }
    }
    pub fn begin(&mut self) {
        self.status = CotTranslationStatus::Loading;
        self.error = None;
    }
    pub fn succeed(&mut self, text: String) {
        self.status = CotTranslationStatus::Translated;
        self.translated = Some(text);
    }
    pub fn fail(&mut self, error: String) {
        self.status = CotTranslationStatus::Failed;
        self.error = Some(error);
    }
    /// Failure deliberately reveals no provider details and displays original text.
    pub fn visible_text(&self) -> &str {
        if self.status == CotTranslationStatus::Translated {
            self.translated.as_deref().unwrap_or(&self.original)
        } else {
            &self.original
        }
    }
}
