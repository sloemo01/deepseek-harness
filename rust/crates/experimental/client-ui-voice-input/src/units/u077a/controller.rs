//! Platform-neutral click-to-record state machine and transcription orchestration.

use dsh_prelude::serde::{Deserialize, Serialize};

use crate::units::u077a::{
    audio::{RecordingErrorKind, audio_base64, failure_text},
    locale::{VoiceLocale, translate},
    types::{
        SpeechCatalog, SpeechPreparationPhase, SpeechReadiness, SpeechSelection, TokenSpan,
        Transcript, TranscriptionRequest,
    },
};

/// Composer-visible capture phases (`idle` renders only the compact trigger).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VoiceUiPhase {
    #[default]
    Idle,
    Requesting,
    Recording,
    Transcribing,
    Feedback,
}

/// Whether the selected provider can accept a recording. `waking` is usable:
/// verified idle local resources wake automatically while capture proceeds.
pub fn speech_usable(readiness: &SpeechReadiness) -> bool {
    if !readiness.connected {
        return false;
    }
    let Some(catalog) = &readiness.catalog else {
        return false;
    };
    catalog.selected_provider().is_some_and(|provider| {
        matches!(
            provider.preparation.phase,
            SpeechPreparationPhase::Ready
                | SpeechPreparationPhase::Standby
                | SpeechPreparationPhase::Waking
        )
    })
}

/// Immutable facts captured when the user starts recording. Provider/language
/// intentionally remain fixed even if Host preferences change mid-recording.
#[derive(Clone, Debug, PartialEq)]
pub struct ActiveVoiceCapture {
    pub generation: u64,
    pub span: TokenSpan,
    pub selection: SpeechSelection,
    pub max_duration_seconds: f64,
    pub max_audio_bytes: usize,
}

/// The controller outcome after conversion of captured samples to canonical WAV.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConversionOutcome {
    Stale,
    TooLarge,
    Submit(TranscriptionRequest),
}

/// The controller outcome after one transcription settles.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TranscriptionOutcome {
    Stale,
    Empty,
    Failure(String),
    Inserted,
    Conflict { pending_text: String },
}

/// State machine backing `VoiceInput`. UI adapters invoke the explicit event
/// methods from capture callbacks, timers, keyboard/window events, and Remote
/// settlement; all externally visible transition and generation rules stay here.
#[derive(Clone, Debug, Default)]
pub struct VoiceInputController {
    pub phase: VoiceUiPhase,
    pub message: String,
    pub pending_text: String,
    pub setup_open: bool,
    generation: u64,
    active: Option<ActiveVoiceCapture>,
}

impl VoiceInputController {
    pub fn new() -> Self {
        Self::default()
    }
    pub const fn generation(&self) -> u64 {
        self.generation
    }
    pub fn active(&self) -> Option<&ActiveVoiceCapture> {
        self.active.as_ref()
    }
    pub fn expanded(&self) -> bool {
        self.phase != VoiceUiPhase::Idle
    }

    /// Whether a click starts capture; otherwise it opens the setup guidance dialog.
    pub fn trigger_action(&self, readiness: &SpeechReadiness, locked: bool) -> VoiceTriggerAction {
        if locked {
            VoiceTriggerAction::Disabled
        } else if speech_usable(readiness) {
            VoiceTriggerAction::StartRecording
        } else {
            VoiceTriggerAction::OpenSetup
        }
    }

    /// Begin one recording request. Repeated clicks are coalesced because an
    /// active capture already exists; locked/unusable clicks are ignored.
    pub fn start(
        &mut self,
        catalog: &SpeechCatalog,
        connected: bool,
        locked: bool,
        span: TokenSpan,
    ) -> Option<ActiveVoiceCapture> {
        let readiness = SpeechReadiness {
            catalog: Some(catalog.clone()),
            connected,
            error: None,
        };
        if locked || self.active.is_some() || !speech_usable(&readiness) {
            return None;
        }
        self.generation += 1;
        let active = ActiveVoiceCapture {
            generation: self.generation,
            span,
            selection: catalog.selection.clone(),
            max_duration_seconds: catalog.max_duration_seconds,
            max_audio_bytes: catalog.max_audio_bytes,
        };
        self.active = Some(active.clone());
        self.message.clear();
        self.pending_text.clear();
        self.phase = VoiceUiPhase::Requesting;
        Some(active)
    }

    /// Capture permission and recorder startup settled successfully.
    pub fn recording_started(&mut self, generation: u64) -> bool {
        if !self.live(generation) {
            return false;
        }
        self.phase = VoiceUiPhase::Recording;
        true
    }

    /// User stop or maximum-duration timer. Only a recording transition can
    /// finish; repeated stop clicks are coalesced before transcription starts.
    pub fn finish(&mut self) -> Option<u64> {
        if self.phase != VoiceUiPhase::Recording {
            return None;
        }
        self.phase = VoiceUiPhase::Transcribing;
        self.active.as_ref().map(|active| active.generation)
    }

    /// Process canonical WAV bytes after conversion. Byte admission happens
    /// before Remote submission; excessive audio never reaches transcription.
    pub fn conversion_finished(
        &mut self,
        generation: u64,
        wav: &[u8],
        locale: VoiceLocale,
    ) -> ConversionOutcome {
        let Some(active) = self.active.clone() else {
            return ConversionOutcome::Stale;
        };
        if generation != self.generation || generation != active.generation {
            return ConversionOutcome::Stale;
        }
        if wav.len() > active.max_audio_bytes {
            self.feedback_key(locale, "tooLarge");
            self.clear_active_if_live(generation);
            return ConversionOutcome::TooLarge;
        }
        ConversionOutcome::Submit(TranscriptionRequest {
            audio_base64: audio_base64(wav),
            provider_id: Some(active.selection.provider_id.clone()),
            language: Some(active.selection.language.clone()),
        })
    }

    /// Complete transcription after the adapter has attempted draft insertion.
    /// `inserted == false` preserves text for explicit insertion at the current caret.
    pub fn transcription_finished(
        &mut self,
        generation: u64,
        transcript: &Transcript,
        inserted: bool,
        locale: VoiceLocale,
    ) -> TranscriptionOutcome {
        if !self.live(generation) {
            return TranscriptionOutcome::Stale;
        }
        if transcript.text.is_empty() {
            self.feedback_key(locale, "empty");
            self.clear_active_if_live(generation);
            return TranscriptionOutcome::Empty;
        }
        if inserted {
            self.phase = VoiceUiPhase::Idle;
            self.pending_text.clear();
            self.message.clear();
            self.clear_active_if_live(generation);
            TranscriptionOutcome::Inserted
        } else {
            self.pending_text = transcript.text.clone();
            self.feedback_key(locale, "conflict");
            self.clear_active_if_live(generation);
            TranscriptionOutcome::Conflict {
                pending_text: transcript.text.clone(),
            }
        }
    }

    /// Publish a failed Remote transcription in the toolbar feedback row.
    pub fn transcription_failed(
        &mut self,
        generation: u64,
        message: &str,
        locale: VoiceLocale,
    ) -> bool {
        if !self.live(generation) {
            return false;
        }
        self.message = translate(locale, "failed", &[("message", message)]);
        self.phase = VoiceUiPhase::Feedback;
        self.clear_active_if_live(generation);
        true
    }

    /// Publish capture/conversion failure with RecordingError-kind localization.
    pub fn capture_failed(
        &mut self,
        generation: u64,
        kind: RecordingErrorKind,
        locale: VoiceLocale,
    ) -> bool {
        if !self.live(generation) {
            return false;
        }
        self.message = failure_text("", Some(kind), locale);
        self.phase = VoiceUiPhase::Feedback;
        self.clear_active_if_live(generation);
        true
    }

    /// Publish a non-categorized platform error using the stable failure template.
    pub fn platform_failed(&mut self, generation: u64, message: &str, locale: VoiceLocale) -> bool {
        if !self.live(generation) {
            return false;
        }
        self.message = failure_text(message, None, locale);
        self.phase = VoiceUiPhase::Feedback;
        self.clear_active_if_live(generation);
        true
    }

    /// Device interruption notification. Notifications after cancellation,
    /// Session switch, unmount, or entry into transcription are ignored.
    pub fn interrupted(&mut self, generation: u64, locale: VoiceLocale) -> bool {
        if !self.live(generation) || self.phase == VoiceUiPhase::Transcribing {
            return false;
        }
        self.active = None;
        self.message = translate(locale, "interrupted", &[]);
        self.phase = VoiceUiPhase::Feedback;
        true
    }

    /// Explicit cancel/discard. It invalidates permission settlement and any
    /// in-flight conversion/transcription generation.
    pub fn cancel(&mut self) -> bool {
        let was_active = self.active.is_some() || self.phase != VoiceUiPhase::Idle;
        self.generation += 1;
        self.active = None;
        self.pending_text.clear();
        self.message.clear();
        self.phase = VoiceUiPhase::Idle;
        self.setup_open = false;
        was_active
    }

    /// Window blur cancels only during live recording; requesting and
    /// transcribing survive it exactly as in the browser component.
    pub fn window_blurred(&mut self) -> bool {
        if self.phase == VoiceUiPhase::Recording {
            self.cancel()
        } else {
            false
        }
    }

    /// Page hiding cancels any capture except an in-flight transcription.
    pub fn page_hidden(&mut self) -> bool {
        if self.active.is_some() && self.phase != VoiceUiPhase::Transcribing {
            self.cancel()
        } else {
            false
        }
    }

    /// Escape cancels any active capture and is ignored when idle.
    pub fn escape_pressed(&mut self) -> bool {
        if self.active.is_some() {
            self.cancel()
        } else {
            false
        }
    }

    /// Session switches invalidate late conversion/transcription and release capture.
    pub fn session_changed(&mut self) -> bool {
        self.cancel()
    }

    /// Insert pending conflict text after the user chooses the explicit action.
    /// Failure leaves the pending row unchanged so the user can retry.
    pub fn insert_pending(&mut self, inserted: bool) -> bool {
        if inserted {
            self.pending_text.clear();
            self.message.clear();
            self.phase = VoiceUiPhase::Idle;
            true
        } else {
            false
        }
    }

    pub fn open_setup(&mut self) {
        self.setup_open = true;
    }
    pub fn dismiss_setup(&mut self) {
        self.setup_open = false;
    }
    /// Readiness moving to usable closes the setup prompt.
    pub fn readiness_changed(&mut self, readiness: &SpeechReadiness) {
        if speech_usable(readiness) {
            self.setup_open = false;
        }
    }

    fn live(&self, generation: u64) -> bool {
        generation == self.generation
            && self
                .active
                .as_ref()
                .is_some_and(|active| active.generation == generation)
    }
    fn clear_active_if_live(&mut self, generation: u64) {
        if self
            .active
            .as_ref()
            .is_some_and(|active| active.generation == generation)
        {
            self.active = None;
        }
    }
    fn feedback_key(&mut self, locale: VoiceLocale, key: &str) {
        self.message = translate(locale, key, &[]);
        self.phase = VoiceUiPhase::Feedback;
    }
}

/// Trigger behavior chosen by readiness and composer lock state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VoiceTriggerAction {
    Disabled,
    StartRecording,
    OpenSetup,
}

/// Whether activation guidance should be visible for the selected provider.
pub fn setup_needs_installation(readiness: &SpeechReadiness) -> bool {
    readiness.connected
        && readiness
            .catalog
            .as_ref()
            .and_then(|catalog| catalog.selected_provider())
            .is_some_and(|provider| {
                provider.location == crate::units::u077a::types::SpeechProviderLocation::HostLocal
                    && provider.preparation.phase == SpeechPreparationPhase::Unprepared
            })
}

/// Setup-prompt dismissal rule: unknown/checking state waits; every other state
/// except required local installation dismisses the activation guidance.
pub fn setup_prompt_should_dismiss(readiness: &SpeechReadiness) -> bool {
    if !readiness.connected {
        return false;
    }
    let Some(provider) = readiness
        .catalog
        .as_ref()
        .and_then(|catalog| catalog.selected_provider())
    else {
        return false;
    };
    provider.preparation.phase != SpeechPreparationPhase::Checking
        && !setup_needs_installation(readiness)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u077a::types::{
        SpeechPreparationState, SpeechProviderId, SpeechProviderLocation, SpeechProviderView,
    };

    fn catalog(phase: SpeechPreparationPhase) -> SpeechCatalog {
        SpeechCatalog {
            providers: vec![SpeechProviderView {
                id: SpeechProviderId::from("local"),
                name: "SenseVoice".into(),
                location: SpeechProviderLocation::HostLocal,
                languages: vec!["auto".into()],
                setup_estimate: None,
                download_sources: None,
                preparation: SpeechPreparationState::simple(phase),
            }],
            selection: SpeechSelection {
                provider_id: SpeechProviderId::from("local"),
                language: "auto".into(),
            },
            max_audio_bytes: 100,
            max_duration_seconds: 120.0,
        }
    }
    fn span() -> TokenSpan {
        TokenSpan {
            start: 3,
            end: 3,
            draft_rev: 1,
        }
    }

    #[test]
    fn waking_is_usable_and_capture_pins_selection() {
        let catalog = catalog(SpeechPreparationPhase::Waking);
        let mut controller = VoiceInputController::new();
        let active = controller.start(&catalog, true, false, span()).unwrap();
        assert_eq!(active.selection.language, "auto");
        assert_eq!(controller.phase, VoiceUiPhase::Requesting);
        assert!(controller.recording_started(active.generation));
        assert_eq!(controller.phase, VoiceUiPhase::Recording);
    }

    #[test]
    fn finish_is_coalesced_and_byte_limit_precedes_remote() {
        let catalog = catalog(SpeechPreparationPhase::Ready);
        let mut controller = VoiceInputController::new();
        let active = controller.start(&catalog, true, false, span()).unwrap();
        controller.recording_started(active.generation);
        assert!(controller.finish().is_some());
        assert!(controller.finish().is_none());
        let outcome = controller.conversion_finished(active.generation, &[0; 101], VoiceLocale::En);
        assert_eq!(outcome, ConversionOutcome::TooLarge);
        assert_eq!(controller.phase, VoiceUiPhase::Feedback);
    }

    #[test]
    fn cancellation_invalidates_late_transcription() {
        let catalog = catalog(SpeechPreparationPhase::Ready);
        let mut controller = VoiceInputController::new();
        let active = controller.start(&catalog, true, false, span()).unwrap();
        controller.recording_started(active.generation);
        controller.finish();
        assert!(controller.cancel());
        let transcript = Transcript {
            text: "hello".into(),
            audio_seconds: 1.0,
            inference_seconds: 0.1,
        };
        assert_eq!(
            controller.transcription_finished(
                active.generation,
                &transcript,
                true,
                VoiceLocale::En
            ),
            TranscriptionOutcome::Stale
        );
    }

    #[test]
    fn window_visibility_rules_match_browser() {
        let catalog = catalog(SpeechPreparationPhase::Ready);
        let mut controller = VoiceInputController::new();
        let active = controller.start(&catalog, true, false, span()).unwrap();
        assert!(!controller.window_blurred());
        controller.recording_started(active.generation);
        assert!(controller.window_blurred());
        let active = controller.start(&catalog, true, false, span()).unwrap();
        controller.recording_started(active.generation);
        controller.finish();
        assert!(!controller.page_hidden());
    }

    #[test]
    fn setup_guidance_waits_for_checking_and_only_local_unprepared_installs() {
        let catalog = catalog(SpeechPreparationPhase::Checking);
        let readiness = SpeechReadiness {
            catalog: Some(catalog),
            connected: true,
            error: None,
        };
        assert!(!setup_needs_installation(&readiness));
        assert!(!setup_prompt_should_dismiss(&readiness));
        let catalog = super::tests::catalog(SpeechPreparationPhase::Unprepared);
        let readiness = SpeechReadiness {
            catalog: Some(catalog),
            connected: true,
            error: None,
        };
        assert!(setup_needs_installation(&readiness));
        assert!(!setup_prompt_should_dismiss(&readiness));
    }
}

/// Saving state for provider/language preference writes in `VoicePreparation`.
/// The control is disabled while a write is pending; failures stay inline and
/// the next write clears them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VoicePreferencesController {
    pub saving: bool,
    pub error: Option<String>,
}

impl VoicePreferencesController {
    pub fn begin_configure(&mut self) {
        self.saving = true;
        self.error = None;
    }
    pub fn configure_succeeded(&mut self) {
        self.saving = false;
    }
    pub fn configure_failed(&mut self, message: impl Into<String>) {
        self.saving = false;
        self.error = Some(message.into());
    }
    pub const fn disabled(&self, connected: bool) -> bool {
        !connected || self.saving
    }
}

#[cfg(test)]
mod preference_tests {
    use super::VoicePreferencesController;
    #[test]
    fn preference_write_failure_stays_inline_until_next_write() {
        let mut controller = VoicePreferencesController::default();
        assert!(!controller.disabled(true));
        controller.begin_configure();
        assert!(controller.disabled(true));
        controller.configure_failed("settings are read-only");
        assert_eq!(controller.error.as_deref(), Some("settings are read-only"));
        assert!(!controller.disabled(true));
        controller.begin_configure();
        assert_eq!(controller.error, None);
        controller.configure_succeeded();
        assert!(!controller.saving);
    }
}
