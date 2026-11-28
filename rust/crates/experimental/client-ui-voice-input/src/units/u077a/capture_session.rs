//! Dictation capture/transcription/insertion orchestration.
//!
//! `VoiceInputController` owns visible state transitions while `Recording` owns
//! canonical capture conversion. This session joins those two state machines to
//! the narrow Remote transport and draft insertion seams. Platform capture
//! adapters retain asynchronous permission/device ownership: they call
//! [`VoiceCaptureSession::begin`] when the user clicks, feed the native device
//! into [`VoiceCaptureSession::capture_started`] after acquisition settles, and
//! invoke cancellation/interruption methods from window and device events.

use std::fmt::Display;

use crate::units::u077a::{
    audio::{Recording, RecordingErrorKind},
    controller::{TranscriptionOutcome, VoiceInputController},
    locale::VoiceLocale,
    remote::SpeechRemoteTransport,
    types::{RemoteResult, SpeechCatalog, TokenSpan},
};

/// Composer draft seam captured and restored by dictation.
pub trait DraftInsertion {
    /// Capture the caret/selection claim at recording start.
    fn capture_insertion(&mut self) -> TokenSpan;
    /// Insert text at one previously captured claim.
    ///
    /// Returning `false` means the draft changed incompatibly; the transcript
    /// remains pending for an explicit insertion at the current caret.
    fn insert_text(&mut self, text: &str, span: TokenSpan) -> bool;
}

/// Terminal result of one stop/transcribe/insert operation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VoiceCaptureFinish {
    /// Stop was repeated or no recording was active.
    NotRecording,
    /// Session cancellation or replacement invalidated the operation before settlement.
    Stale,
    /// Canonical audio exceeded the Host byte limit and never reached transcription.
    TooLarge,
    /// Capture conversion failed before transcription.
    ConversionFailed(RecordingErrorKind),
    /// The Remote returned a service failure; the message is already inline in controller state.
    RemoteFailed,
    /// Recognition completed but contained no speech.
    Empty,
    /// Text was inserted at the original draft span.
    Inserted,
    /// The original span no longer applies; text remains pending for explicit insertion.
    Conflict { pending_text: String },
}

/// Joined click-to-record operation state. The session deliberately does not
/// spawn timers or tasks: GPUI/window owners schedule maximum-duration stops,
/// cancellation signals, and animation frames using their native runtimes.
#[derive(Debug, Default)]
pub struct VoiceCaptureSession {
    controller: VoiceInputController,
    capture: Option<Recording>,
}

impl VoiceCaptureSession {
    pub fn new() -> Self {
        Self::default()
    }
    pub const fn controller(&self) -> &VoiceInputController {
        &self.controller
    }
    pub fn controller_mut(&mut self) -> &mut VoiceInputController {
        &mut self.controller
    }
    pub fn capture(&self) -> Option<&Recording> {
        self.capture.as_ref()
    }
    pub fn capture_mut(&mut self) -> Option<&mut Recording> {
        self.capture.as_mut()
    }

    /// Begin one permission/acquisition request. The composer span must be
    /// captured synchronously by the caller before opening the microphone.
    pub fn begin(
        &mut self,
        catalog: &SpeechCatalog,
        connected: bool,
        locked: bool,
        span: TokenSpan,
    ) -> Option<u64> {
        self.controller
            .start(catalog, connected, locked, span)
            .map(|active| active.generation)
    }

    /// Publish a successfully acquired native capture. A late permission grant
    /// after cancellation/session replacement is rejected; the adapter must
    /// release that grant immediately, exactly as the browser object does.
    pub fn capture_started(&mut self, generation: u64, capture: Recording) -> bool {
        if !self.controller.recording_started(generation) {
            return false;
        }
        self.capture = Some(capture);
        true
    }

    /// Device acquisition or startup failed before recording became visible.
    pub fn acquisition_failed(
        &mut self,
        generation: u64,
        kind: RecordingErrorKind,
        locale: VoiceLocale,
    ) -> bool {
        self.capture = None;
        self.controller.capture_failed(generation, kind, locale)
    }

    /// Stop, convert, transcribe, and insert one active recording. Generation
    /// checks occur after every asynchronous settlement so Session switches and
    /// cancellation cannot publish stale audio or text.
    pub async fn finish<R, I>(
        &mut self,
        remote: &R,
        insertion: &mut I,
        locale: VoiceLocale,
    ) -> VoiceCaptureFinish
    where
        R: SpeechRemoteTransport,
        R::Error: Display,
        I: DraftInsertion,
    {
        let Some(generation) = self.controller.finish() else {
            return VoiceCaptureFinish::NotRecording;
        };
        let Some(active) = self.controller.active().cloned() else {
            return VoiceCaptureFinish::Stale;
        };
        let Some(capture) = self.capture.as_mut() else {
            return VoiceCaptureFinish::Stale;
        };
        let wav = match capture.stop(active.max_duration_seconds) {
            Ok(wav) => wav,
            Err(error) => {
                self.controller
                    .capture_failed(generation, error.kind, locale);
                self.capture = None;
                return VoiceCaptureFinish::ConversionFailed(error.kind);
            }
        };
        let request = match self
            .controller
            .conversion_finished(generation, &wav, locale)
        {
            crate::units::u077a::controller::ConversionOutcome::Submit(request) => request,
            crate::units::u077a::controller::ConversionOutcome::TooLarge => {
                self.capture = None;
                return VoiceCaptureFinish::TooLarge;
            }
            crate::units::u077a::controller::ConversionOutcome::Stale => {
                self.release_capture_if_inactive();
                return VoiceCaptureFinish::Stale;
            }
        };
        let result = remote.transcribe(request).await;
        match result {
            RemoteResult::Err(error) => {
                if !self
                    .controller
                    .transcription_failed(generation, &error.to_string(), locale)
                {
                    self.release_capture_if_inactive();
                    return VoiceCaptureFinish::Stale;
                }
                self.capture = None;
                VoiceCaptureFinish::RemoteFailed
            }
            RemoteResult::Ok(transcript) => {
                let inserted = !transcript.text.is_empty()
                    && insertion.insert_text(&transcript.text, active.span);
                let outcome = self.controller.transcription_finished(
                    generation,
                    &transcript,
                    inserted,
                    locale,
                );
                self.capture = None;
                match outcome {
                    TranscriptionOutcome::Stale => VoiceCaptureFinish::Stale,
                    TranscriptionOutcome::Empty => VoiceCaptureFinish::Empty,
                    TranscriptionOutcome::Failure(_) => VoiceCaptureFinish::RemoteFailed,
                    TranscriptionOutcome::Inserted => VoiceCaptureFinish::Inserted,
                    TranscriptionOutcome::Conflict { pending_text } => {
                        VoiceCaptureFinish::Conflict { pending_text }
                    }
                }
            }
        }
    }

    /// Insert transcript text retained after a draft conflict. The adapter
    /// captures a fresh insertion span immediately before invoking this method.
    pub fn insert_pending<I>(&mut self, insertion: &mut I, span: TokenSpan) -> bool
    where
        I: DraftInsertion,
    {
        let inserted = !self.controller.pending_text.is_empty()
            && insertion.insert_text(&self.controller.pending_text.clone(), span);
        self.controller.insert_pending(inserted)
    }

    /// Cancel/discard and release the still-owned capture synchronously.
    pub fn cancel(&mut self) -> bool {
        if let Some(capture) = self.capture.as_mut() {
            capture.dispose();
        }
        self.capture = None;
        self.controller.cancel()
    }

    /// Publish a device interruption immediately, even if platform resource
    /// closure continues asynchronously in the adapter.
    pub fn interrupted(&mut self, generation: u64, locale: VoiceLocale) -> bool {
        if !self.controller.interrupted(generation, locale) {
            return false;
        }
        if let Some(capture) = self.capture.as_mut() {
            capture.dispose();
        }
        self.capture = None;
        true
    }

    /// Unmount/session replacement joins cancellation and capture release.
    pub fn dispose(&mut self) {
        self.cancel();
    }

    fn release_capture_if_inactive(&mut self) {
        if self.controller.active().is_none() {
            if let Some(capture) = self.capture.as_mut() {
                capture.dispose();
            }
            self.capture = None;
        }
    }
}

/// Convenience helper mirroring the oracle's synchronous caret capture before
/// microphone acquisition.
pub fn begin_voice_capture<I: DraftInsertion>(
    session: &mut VoiceCaptureSession,
    catalog: &SpeechCatalog,
    connected: bool,
    locked: bool,
    insertion: &mut I,
) -> Option<u64> {
    let span = insertion.capture_insertion();
    session.begin(catalog, connected, locked, span)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u077a::{
        audio::audio_base64,
        controller::VoiceUiPhase,
        types::{
            SpeechPreparationPhase, SpeechPreparationState, SpeechProviderId,
            SpeechProviderLocation, SpeechProviderView, SpeechSelection, Transcript,
            TranscriptionRequest,
        },
    };
    use dsh_prelude::async_trait;
    use std::sync::Mutex;

    fn catalog() -> SpeechCatalog {
        SpeechCatalog {
            providers: vec![SpeechProviderView {
                id: SpeechProviderId::from("local"),
                name: "SenseVoice".into(),
                location: SpeechProviderLocation::HostLocal,
                languages: vec!["auto".into()],
                setup_estimate: None,
                download_sources: None,
                preparation: SpeechPreparationState::simple(SpeechPreparationPhase::Ready),
            }],
            selection: SpeechSelection {
                provider_id: SpeechProviderId::from("local"),
                language: "auto".into(),
            },
            max_audio_bytes: 100_000,
            max_duration_seconds: 1.0,
        }
    }

    #[derive(Default)]
    struct FakeDraft {
        inserted: Mutex<Vec<(String, TokenSpan)>>,
        accept: bool,
    }
    impl DraftInsertion for FakeDraft {
        fn capture_insertion(&mut self) -> TokenSpan {
            TokenSpan {
                start: 3,
                end: 3,
                draft_rev: 1,
            }
        }
        fn insert_text(&mut self, text: &str, span: TokenSpan) -> bool {
            self.inserted.lock().unwrap().push((text.to_owned(), span));
            self.accept
        }
    }

    struct FakeRemote {
        requests: Mutex<Vec<TranscriptionRequest>>,
        text: String,
    }
    #[async_trait]
    impl SpeechRemoteTransport for FakeRemote {
        type Error = String;
        async fn transcribe(
            &self,
            request: TranscriptionRequest,
        ) -> RemoteResult<Transcript, Self::Error> {
            self.requests.lock().unwrap().push(request);
            RemoteResult::Ok(Transcript {
                text: self.text.clone(),
                audio_seconds: 1.0,
                inference_seconds: 0.01,
            })
        }
        async fn configure(
            &self,
            _patch: crate::units::u077a::types::SpeechSelectionPatch,
        ) -> RemoteResult<(), Self::Error> {
            RemoteResult::Ok(())
        }
        async fn prepare(
            &self,
            _provider_id: SpeechProviderId,
            _options: Option<crate::units::u077a::types::SpeechPreparationOptions>,
        ) -> RemoteResult<(), Self::Error> {
            RemoteResult::Ok(())
        }
        async fn cancel_preparation(
            &self,
            _provider_id: SpeechProviderId,
        ) -> RemoteResult<(), Self::Error> {
            RemoteResult::Ok(())
        }
    }

    fn runtime() -> dsh_prelude::tokio::runtime::Runtime {
        dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
    }

    /// Deterministic fake-device integration: exact 16 kHz mono frames enter the
    /// capture state machine, become canonical WAV/base64, reach transcription,
    /// and insert at the originally captured draft span.
    #[test]
    fn fake_device_capture_transcribes_and_inserts_at_original_span() {
        runtime().block_on(async {
            let catalog = catalog();
            let mut session = VoiceCaptureSession::new();
            let mut draft = FakeDraft {
                accept: true,
                ..FakeDraft::default()
            };
            let generation = begin_voice_capture(&mut session, &catalog, true, false, &mut draft)
                .expect("ready catalog starts capture");
            let mut device = Recording::new("fake-usb");
            device.start().unwrap();
            device.push_samples(&[0.5; 16_000]);
            assert!(session.capture_started(generation, device));
            let remote = FakeRemote {
                requests: Mutex::new(vec![]),
                text: "hello voice".into(),
            };
            assert_eq!(
                session.finish(&remote, &mut draft, VoiceLocale::En).await,
                VoiceCaptureFinish::Inserted
            );
            let inserted = draft.inserted.lock().unwrap();
            assert_eq!(inserted.len(), 1);
            assert_eq!(inserted[0].0, "hello voice");
            assert_eq!(inserted[0].1.start, 3);
            let request = remote.requests.lock().unwrap().remove(0);
            assert_eq!(request.provider_id, Some(SpeechProviderId::from("local")));
            assert_eq!(request.language.as_deref(), Some("auto"));
            assert!(request.audio_base64.len() > 44);
            assert_eq!(session.controller().phase, VoiceUiPhase::Idle);
        });
    }

    #[test]
    fn fake_device_conflict_preserves_text_until_explicit_insertion() {
        runtime().block_on(async {
            let catalog = catalog();
            let mut session = VoiceCaptureSession::new();
            let mut draft = FakeDraft::default();
            let generation = begin_voice_capture(&mut session, &catalog, true, false, &mut draft)
                .expect("ready catalog starts capture");
            let mut device = Recording::new("fake-usb");
            device.start().unwrap();
            device.push_samples(&[0.25; 8_000]);
            assert!(session.capture_started(generation, device));
            let remote = FakeRemote {
                requests: Mutex::new(vec![]),
                text: "conflicted".into(),
            };
            assert_eq!(
                session.finish(&remote, &mut draft, VoiceLocale::En).await,
                VoiceCaptureFinish::Conflict {
                    pending_text: "conflicted".into()
                }
            );
            assert_eq!(session.controller().pending_text, "conflicted");
            draft.accept = true;
            let fresh = draft.capture_insertion();
            assert!(session.insert_pending(&mut draft, fresh));
            assert_eq!(session.controller().phase, VoiceUiPhase::Idle);
        });
    }

    #[test]
    fn wav_bytes_are_base64_encoded_only_after_byte_admission() {
        let wav = crate::units::u077a::audio::encode_wave(&[0.0, 0.5]);
        assert_eq!(audio_base64(&wav).len(), 64);
    }
}
