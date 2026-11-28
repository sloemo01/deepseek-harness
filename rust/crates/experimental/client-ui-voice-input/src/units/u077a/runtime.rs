//! Integrated capture, conversion, transcription, and draft-insertion runtime.
//!
//! The browser oracle performs these steps through promise continuations. This
//! module keeps the same operation ownership without prescribing a native
//! executor: a GPUI/platform adapter owns device I/O and Remote scheduling,
//! then reports each settlement edge here. Generation checks, capture release,
//! insertion spans, pending-conflict recovery, and cancellation invalidation
//! therefore have one deterministic implementation shared by every adapter.

use std::fmt::Display;

use crate::units::u077a::{
    audio::{Recording, RecordingError, VoiceFailure, WaveformModel},
    controller::{ConversionOutcome, TranscriptionOutcome, VoiceInputController},
    locale::VoiceLocale,
    types::{
        RemoteResult, SpeechCatalog, SpeechReadiness, TokenSpan, Transcript, TranscriptionRequest,
    },
    view::{VoiceInputPresentation, voice_input_presentation},
};

/// Narrow capture-device face consumed by the integrated voice runtime.
///
/// Native implementations may perform their real device work on a platform
/// executor; the settlement methods on [`VoiceInputRuntime`] remain the commit
/// points. The synchronous shape also makes fake-device tests deterministic.
pub trait VoiceCaptureDevice {
    /// Acquire the input and begin capture, or report the oracle's structured kind.
    fn start_capture(&mut self) -> Result<(), RecordingError>;
    /// Finish capture and return canonical PCM16 WAV bytes.
    fn stop_capture(&mut self, max_duration_seconds: f64) -> Result<Vec<u8>, RecordingError>;
    /// Current RMS input level used by the live waveform.
    fn amplitude(&self) -> f32;
    /// Release tracks, recorders, contexts, and pending permission grants.
    fn dispose_capture(&mut self);
}

impl VoiceCaptureDevice for Recording {
    fn start_capture(&mut self) -> Result<(), RecordingError> {
        self.start()
    }
    fn stop_capture(&mut self, max_duration_seconds: f64) -> Result<Vec<u8>, RecordingError> {
        self.stop(max_duration_seconds)
    }
    fn amplitude(&self) -> f32 {
        self.amplitude()
    }
    fn dispose_capture(&mut self) {
        self.dispose();
    }
}

/// Composer draft operations needed by dictation. The span is intentionally
/// captured at recording start, while conflict recovery captures a fresh span
/// at the explicit insert click.
pub trait VoiceDraftActions {
    fn capture_insertion(&mut self) -> TokenSpan;
    fn insert_text(&mut self, text: &str, span: TokenSpan) -> bool;
}

/// Result of converting a finished capture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RuntimeConversionOutcome {
    Stale,
    TooLarge,
    Submit(TranscriptionRequest),
    Failed,
}

/// Integrated runtime behind the native `VoiceInput` adapter.
///
/// Capture ownership is explicit: exactly one device object exists while
/// permission, recording, conversion, or transcription is associated with the
/// controller's live generation. Cancellation disposes that object immediately;
/// late settlement is ignored and cannot resurrect the row or insert text.
pub struct VoiceInputRuntime {
    controller: VoiceInputController,
    create_capture: Box<dyn FnMut() -> Box<dyn VoiceCaptureDevice>>,
    capture: Option<(u64, Box<dyn VoiceCaptureDevice>)>,
    waveform: WaveformModel,
}

impl core::fmt::Debug for VoiceInputRuntime {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter
            .debug_struct("VoiceInputRuntime")
            .field("controller", &self.controller)
            .field("capture_open", &self.capture.is_some())
            .finish_non_exhaustive()
    }
}

impl VoiceInputRuntime {
    /// Construct the runtime with a capture factory bound to the currently
    /// selected microphone. Selection changes made after `begin` affect only
    /// the next recording, matching `createRecording()` in the browser mount.
    pub fn new(create_capture: impl FnMut() -> Box<dyn VoiceCaptureDevice> + 'static) -> Self {
        Self {
            controller: VoiceInputController::new(),
            create_capture: Box::new(create_capture),
            capture: None,
            waveform: WaveformModel::default(),
        }
    }

    pub const fn controller(&self) -> &VoiceInputController {
        &self.controller
    }
    pub fn controller_mut(&mut self) -> &mut VoiceInputController {
        &mut self.controller
    }

    /// Live capture for amplitude sampling and adapter-owned device operations.
    pub fn capture(&self) -> Option<&dyn VoiceCaptureDevice> {
        self.capture.as_ref().map(|(_, capture)| &**capture)
    }
    pub fn capture_mut(&mut self) -> Option<&mut (dyn VoiceCaptureDevice + '_)> {
        self.capture
            .as_mut()
            .map(|(_, capture)| &mut **capture as &mut (dyn VoiceCaptureDevice + '_))
    }

    /// Capture the draft insertion claim, pin provider/language/limits, and
    /// create the device for one recording request. The adapter then starts
    /// the device and reports [`VoiceInputRuntime::settle_capture_start`].
    pub fn begin(
        &mut self,
        catalog: &SpeechCatalog,
        connected: bool,
        locked: bool,
        draft: &mut impl VoiceDraftActions,
    ) -> Option<u64> {
        let span = draft.capture_insertion();
        let active = self.controller.start(catalog, connected, locked, span)?;
        self.capture = Some((active.generation, (self.create_capture)()));
        Some(active.generation)
    }

    /// Commit device startup. Cancelled/stale permission settlement releases
    /// the device and is otherwise invisible; startup failure becomes local
    /// toolbar feedback and never reaches transcription.
    pub fn settle_capture_start(
        &mut self,
        generation: u64,
        result: Result<(), VoiceFailure>,
        locale: VoiceLocale,
    ) -> bool {
        if !self.live(generation) {
            self.dispose_capture_for(generation);
            return false;
        }
        match result {
            Ok(()) => {
                if self.controller.recording_started(generation) {
                    self.waveform.reset();
                    true
                } else {
                    self.dispose_capture();
                    false
                }
            }
            Err(VoiceFailure::Recording(kind)) => {
                self.dispose_capture();
                self.controller.capture_failed(generation, kind, locale)
            }
            Err(VoiceFailure::Message(message)) => {
                self.dispose_capture();
                self.controller
                    .platform_failed(generation, &message, locale)
            }
        }
    }

    /// User stop or the maximum-duration timer. The returned generation is the
    /// conversion correlation token; repeated stops are coalesced.
    pub fn finish(&mut self) -> Option<u64> {
        self.controller.finish()
    }

    /// Commit capture conversion. Successful WAV bytes are admitted before a
    /// Remote request is constructed; conversion failure and over-limit audio
    /// stay inside the toolbar. Device resources are released either way,
    /// mirroring the browser `stop(...).finally(dispose)` path.
    pub fn settle_conversion(
        &mut self,
        generation: u64,
        result: Result<Vec<u8>, VoiceFailure>,
        locale: VoiceLocale,
    ) -> RuntimeConversionOutcome {
        self.dispose_capture_for(generation);
        if !self.live(generation) {
            return RuntimeConversionOutcome::Stale;
        }
        match result {
            Ok(wav) => match self
                .controller
                .conversion_finished(generation, &wav, locale)
            {
                ConversionOutcome::Stale => RuntimeConversionOutcome::Stale,
                ConversionOutcome::TooLarge => RuntimeConversionOutcome::TooLarge,
                ConversionOutcome::Submit(request) => RuntimeConversionOutcome::Submit(request),
            },
            Err(VoiceFailure::Recording(kind)) => {
                self.controller.capture_failed(generation, kind, locale);
                RuntimeConversionOutcome::Failed
            }
            Err(VoiceFailure::Message(message)) => {
                self.controller
                    .platform_failed(generation, &message, locale);
                RuntimeConversionOutcome::Failed
            }
        }
    }

    /// Finish and convert synchronously when a platform device already exposes
    /// a settled `stop` operation. Asynchronous adapters use [`Self::finish`]
    /// and [`Self::settle_conversion`] separately.
    pub fn finish_capture_now(&mut self, locale: VoiceLocale) -> RuntimeConversionOutcome {
        let Some(generation) = self.finish() else {
            return RuntimeConversionOutcome::Stale;
        };
        let Some(active) = self.controller.active().cloned() else {
            return RuntimeConversionOutcome::Stale;
        };
        let Some(capture) = self.capture_mut() else {
            return RuntimeConversionOutcome::Stale;
        };
        let result = capture
            .stop_capture(active.max_duration_seconds)
            .map_err(VoiceFailure::from);
        self.settle_conversion(generation, result, locale)
    }

    /// Advance the live waveform clock and build the exact native presentation
    /// consumed by the GPUI adapter. During all non-recording phases the oracle
    /// unmounts the waveform; retaining the model here only preserves silence
    /// for the next fresh recording, never stale measured audio.
    pub fn presentation(
        &mut self,
        readiness: &SpeechReadiness,
        locked: bool,
        plugin_navigation: bool,
        now_ms: f64,
        locale: VoiceLocale,
    ) -> VoiceInputPresentation {
        let amplitude =
            if self.controller.phase == crate::units::u077a::controller::VoiceUiPhase::Recording {
                self.capture().map_or(0.0, |capture| capture.amplitude())
            } else {
                0.0
            };
        self.waveform.advance(now_ms, amplitude);
        voice_input_presentation(
            &self.controller,
            readiness,
            locked,
            plugin_navigation,
            self.waveform.bars(),
            locale,
        )
    }

    /// Commit one Remote transcription and attempt insertion at the span
    /// captured when recording started. Empty transcripts are never inserted;
    /// insertion conflicts preserve the text for explicit user recovery.
    pub fn settle_transcription<E: Display>(
        &mut self,
        generation: u64,
        result: &RemoteResult<Transcript, E>,
        draft: &mut impl VoiceDraftActions,
        locale: VoiceLocale,
    ) -> TranscriptionOutcome {
        match result {
            RemoteResult::Err(error) => {
                if self
                    .controller
                    .transcription_failed(generation, &error.to_string(), locale)
                {
                    TranscriptionOutcome::Failure(error.to_string())
                } else {
                    TranscriptionOutcome::Stale
                }
            }
            RemoteResult::Ok(transcript) => {
                let Some(active) = self.controller.active().cloned() else {
                    return TranscriptionOutcome::Stale;
                };
                let inserted =
                    !transcript.text.is_empty() && draft.insert_text(&transcript.text, active.span);
                self.controller
                    .transcription_finished(generation, transcript, inserted, locale)
            }
        }
    }

    /// Explicitly insert conflict-pending text at a newly captured caret/selection.
    /// Failure leaves the pending row visible so the user can retry or discard it.
    pub fn insert_pending(&mut self, draft: &mut impl VoiceDraftActions) -> bool {
        if self.controller.pending_text.is_empty() {
            return false;
        }
        let span = draft.capture_insertion();
        let inserted = draft.insert_text(&self.controller.pending_text.clone(), span);
        self.controller.insert_pending(inserted)
    }

    /// Device interruption while requesting or recording. Notifications after
    /// cancellation, session switch, unmount, or entry into transcription are ignored.
    pub fn device_interrupted(&mut self, generation: u64, locale: VoiceLocale) -> bool {
        let interrupted = self.controller.interrupted(generation, locale);
        if interrupted {
            self.dispose_capture();
        }
        interrupted
    }

    /// Cancel/discard the visible operation and invalidate every late settlement.
    pub fn cancel(&mut self) -> bool {
        self.dispose_capture();
        self.controller.cancel()
    }
    pub fn window_blurred(&mut self) -> bool {
        if self.controller.phase == crate::units::u077a::controller::VoiceUiPhase::Recording {
            self.cancel()
        } else {
            false
        }
    }
    pub fn page_hidden(&mut self) -> bool {
        if self.controller.active().is_some()
            && self.controller.phase != crate::units::u077a::controller::VoiceUiPhase::Transcribing
        {
            self.cancel()
        } else {
            false
        }
    }
    pub fn escape_pressed(&mut self) -> bool {
        if self.controller.active().is_some() {
            self.cancel()
        } else {
            false
        }
    }
    pub fn session_changed(&mut self) -> bool {
        self.cancel()
    }

    fn live(&self, generation: u64) -> bool {
        self.controller
            .active()
            .is_some_and(|active| active.generation == generation)
    }
    fn dispose_capture(&mut self) {
        if let Some((_, capture)) = &mut self.capture {
            capture.dispose_capture();
        }
        self.capture = None;
    }
    fn dispose_capture_for(&mut self, generation: u64) {
        if self
            .capture
            .as_ref()
            .is_some_and(|(capture_generation, _)| *capture_generation == generation)
        {
            self.dispose_capture();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u077a::{
        audio::RecordingErrorKind,
        controller::VoiceUiPhase,
        types::{
            SpeechPreparationState, SpeechProviderId, SpeechProviderLocation, SpeechProviderView,
            SpeechSelection,
        },
    };

    #[derive(Default)]
    struct FakeCapture {
        samples: Vec<f32>,
        start_error: Option<RecordingErrorKind>,
        disposed: bool,
    }
    impl VoiceCaptureDevice for FakeCapture {
        fn start_capture(&mut self) -> Result<(), RecordingError> {
            match self.start_error {
                Some(kind) => Err(RecordingError::new(kind)),
                None => Ok(()),
            }
        }
        fn stop_capture(&mut self, max_duration_seconds: f64) -> Result<Vec<u8>, RecordingError> {
            let frames = (max_duration_seconds * 16_000.0) as usize;
            Ok(crate::units::u077a::audio::encode_wave(
                &self.samples[..frames.min(self.samples.len())],
            ))
        }
        fn amplitude(&self) -> f32 {
            0.5
        }
        fn dispose_capture(&mut self) {
            self.disposed = true;
        }
    }

    struct FakeDraft {
        insert_succeeds: bool,
        calls: Vec<(String, TokenSpan)>,
        next_span: TokenSpan,
    }
    impl Default for FakeDraft {
        fn default() -> Self {
            Self {
                insert_succeeds: false,
                calls: Vec::new(),
                next_span: span(0, 0),
            }
        }
    }
    impl VoiceDraftActions for FakeDraft {
        fn capture_insertion(&mut self) -> TokenSpan {
            self.next_span
        }
        fn insert_text(&mut self, text: &str, span: TokenSpan) -> bool {
            self.calls.push((text.to_owned(), span));
            self.insert_succeeds
        }
    }

    fn catalog(language: &str) -> SpeechCatalog {
        SpeechCatalog {
            providers: vec![SpeechProviderView {
                id: SpeechProviderId::from("local"),
                name: "SenseVoice".into(),
                location: SpeechProviderLocation::HostLocal,
                languages: vec!["auto".into(), "zh".into()],
                setup_estimate: None,
                download_sources: None,
                preparation: SpeechPreparationState::simple(
                    crate::units::u077a::types::SpeechPreparationPhase::Ready,
                ),
            }],
            selection: SpeechSelection {
                provider_id: SpeechProviderId::from("local"),
                language: language.into(),
            },
            max_audio_bytes: 40_000,
            max_duration_seconds: 1.0,
        }
    }
    fn span(start: usize, rev: u64) -> TokenSpan {
        TokenSpan {
            start,
            end: start,
            draft_rev: rev,
        }
    }
    fn transcript(text: &str) -> Transcript {
        Transcript {
            text: text.into(),
            audio_seconds: 1.0,
            inference_seconds: 0.2,
        }
    }

    #[test]
    fn deterministic_fake_device_transcribes_and_inserts_at_captured_span() {
        let mut runtime = VoiceInputRuntime::new(|| {
            Box::new(FakeCapture {
                samples: vec![0.25; 16_000],
                ..FakeCapture::default()
            }) as Box<dyn VoiceCaptureDevice>
        });
        let mut draft = FakeDraft {
            insert_succeeds: true,
            next_span: span(3, 1),
            ..FakeDraft::default()
        };
        let catalog = catalog("auto");
        let generation = runtime.begin(&catalog, true, false, &mut draft).unwrap();
        assert!(runtime.capture_mut().unwrap().start_capture().is_ok());
        assert!(runtime.settle_capture_start(generation, Ok(()), VoiceLocale::En));
        let RuntimeConversionOutcome::Submit(request) = runtime.finish_capture_now(VoiceLocale::En)
        else {
            panic!("expected transcription request")
        };
        assert_eq!(request.language.as_deref(), Some("auto"));
        assert_eq!(request.provider_id, Some(SpeechProviderId::from("local")));
        assert!(request.audio_base64.len() > 40_000);
        let result = RemoteResult::<Transcript, String>::Ok(transcript("检查 TypeScript 类型"));
        assert_eq!(
            runtime.settle_transcription(generation, &result, &mut draft, VoiceLocale::En),
            TranscriptionOutcome::Inserted
        );
        assert_eq!(
            draft.calls,
            vec![("检查 TypeScript 类型".to_owned(), span(3, 1))]
        );
        assert_eq!(runtime.controller().phase, VoiceUiPhase::Idle);
    }

    #[test]
    fn conflict_preserves_text_and_explicit_insert_uses_fresh_span() {
        let mut runtime = VoiceInputRuntime::new(|| {
            Box::new(FakeCapture {
                samples: vec![0.1; 100],
                ..FakeCapture::default()
            }) as Box<dyn VoiceCaptureDevice>
        });
        let mut draft = FakeDraft {
            insert_succeeds: false,
            next_span: span(3, 1),
            ..FakeDraft::default()
        };
        let catalog = catalog("zh");
        let generation = runtime.begin(&catalog, true, false, &mut draft).unwrap();
        runtime.settle_capture_start(generation, Ok(()), VoiceLocale::En);
        assert!(matches!(
            runtime.finish_capture_now(VoiceLocale::En),
            RuntimeConversionOutcome::Submit(_)
        ));
        let result = RemoteResult::<Transcript, String>::Ok(transcript(" conflict text "));
        assert_eq!(
            runtime.settle_transcription(generation, &result, &mut draft, VoiceLocale::En),
            TranscriptionOutcome::Conflict {
                pending_text: " conflict text ".into()
            }
        );
        draft.next_span = span(9, 4);
        assert!(!runtime.insert_pending(&mut draft));
        draft.insert_succeeds = true;
        assert!(runtime.insert_pending(&mut draft));
        assert_eq!(
            draft.calls.last(),
            Some(&(" conflict text ".to_owned(), span(9, 4)))
        );
        assert_eq!(runtime.controller().phase, VoiceUiPhase::Idle);
    }

    #[test]
    fn cancellation_invalidates_pending_permission_and_late_conversion() {
        let mut runtime = VoiceInputRuntime::new(|| {
            Box::new(FakeCapture::default()) as Box<dyn VoiceCaptureDevice>
        });
        let mut draft = FakeDraft::default();
        let catalog = catalog("auto");
        let generation = runtime.begin(&catalog, true, false, &mut draft).unwrap();
        assert!(runtime.cancel());
        assert!(!runtime.settle_capture_start(generation, Ok(()), VoiceLocale::En));
        assert!(runtime.capture().is_none());

        let generation = runtime.begin(&catalog, true, false, &mut draft).unwrap();
        runtime.settle_capture_start(generation, Ok(()), VoiceLocale::En);
        assert_eq!(runtime.finish(), Some(generation));
        assert!(runtime.session_changed());
        assert_eq!(
            runtime.settle_conversion(generation, Ok(vec![0; 48]), VoiceLocale::En),
            RuntimeConversionOutcome::Stale
        );
        assert!(draft.calls.is_empty());
    }

    #[test]
    fn startup_and_conversion_failures_are_local_feedback() {
        let mut runtime = VoiceInputRuntime::new(|| {
            Box::new(FakeCapture {
                start_error: Some(RecordingErrorKind::Permission),
                ..FakeCapture::default()
            }) as Box<dyn VoiceCaptureDevice>
        });
        let mut draft = FakeDraft::default();
        let catalog = catalog("auto");
        let generation = runtime.begin(&catalog, true, false, &mut draft).unwrap();
        assert!(runtime.settle_capture_start(
            generation,
            Err(VoiceFailure::Recording(RecordingErrorKind::Permission)),
            VoiceLocale::En,
        ));
        assert_eq!(runtime.controller().phase, VoiceUiPhase::Feedback);
        assert!(draft.calls.is_empty());
    }

    #[test]
    fn interruption_during_recording_releases_device_and_prevents_transcription() {
        let mut runtime = VoiceInputRuntime::new(|| {
            Box::new(FakeCapture::default()) as Box<dyn VoiceCaptureDevice>
        });
        let mut draft = FakeDraft::default();
        let catalog = catalog("auto");
        let generation = runtime.begin(&catalog, true, false, &mut draft).unwrap();
        runtime.settle_capture_start(generation, Ok(()), VoiceLocale::En);
        assert!(runtime.device_interrupted(generation, VoiceLocale::En));
        assert!(runtime.capture().is_none());
        assert_eq!(runtime.finish(), None);
        assert_eq!(
            runtime.settle_conversion(generation, Ok(vec![0; 48]), VoiceLocale::En),
            RuntimeConversionOutcome::Stale
        );
    }

    #[test]
    fn late_settlement_cannot_dispose_a_replacement_capture() {
        let mut runtime = VoiceInputRuntime::new(|| {
            Box::new(FakeCapture::default()) as Box<dyn VoiceCaptureDevice>
        });
        let mut draft = FakeDraft::default();
        let catalog = catalog("auto");
        let first = runtime.begin(&catalog, true, false, &mut draft).unwrap();
        assert!(runtime.cancel());
        let second = runtime.begin(&catalog, true, false, &mut draft).unwrap();
        assert!(!runtime.settle_capture_start(first, Ok(()), VoiceLocale::En));
        assert!(runtime.capture().is_some());
        assert_eq!(
            runtime.settle_conversion(first, Ok(vec![0; 48]), VoiceLocale::En),
            RuntimeConversionOutcome::Stale
        );
        assert!(runtime.capture().is_some());
        assert!(runtime.settle_capture_start(second, Ok(()), VoiceLocale::En));
    }

    #[test]
    fn presentation_integrates_live_waveform_amplitude_and_dialog_state() {
        let mut runtime = VoiceInputRuntime::new(|| {
            Box::new(FakeCapture::default()) as Box<dyn VoiceCaptureDevice>
        });
        let mut draft = FakeDraft::default();
        let catalog = catalog("auto");
        let readiness = SpeechReadiness {
            catalog: Some(catalog.clone()),
            connected: true,
            error: None,
        };
        let generation = runtime.begin(&catalog, true, false, &mut draft).unwrap();
        runtime.settle_capture_start(generation, Ok(()), VoiceLocale::En);
        let presentation = runtime.presentation(&readiness, false, true, 0.0, VoiceLocale::En);
        let crate::units::u077a::view::VoiceInputPresentation::Capture(row) = presentation else {
            panic!("expected capture row")
        };
        let crate::units::u077a::view::CaptureContentPresentation::Waveform { bars, .. } =
            row.content
        else {
            panic!("expected live waveform")
        };
        assert_eq!(bars[79].y1, 2.0);
        assert_eq!(bars[79].y2, 38.0);

        runtime.cancel();
        runtime.controller_mut().open_setup();
        let offline = SpeechReadiness {
            catalog: None,
            connected: false,
            error: Some("offline".into()),
        };
        let presentation = runtime.presentation(&offline, false, true, 100.0, VoiceLocale::En);
        let crate::units::u077a::view::VoiceInputPresentation::Trigger(trigger) = presentation
        else {
            panic!("expected trigger")
        };
        assert!(trigger.setup_dialog.open);
        assert_eq!(
            trigger.setup_dialog.details_label.as_deref(),
            Some("Open voice plugin settings")
        );
    }
}
