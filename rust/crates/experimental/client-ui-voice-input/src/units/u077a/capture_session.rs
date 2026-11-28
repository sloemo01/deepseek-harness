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

/// Shared operation state. Interior mutability is deliberate: transcription is
/// asynchronous, but cancellation, device interruption, and window events must
/// remain able to mutate the state machine while that Remote future is pending.
#[derive(Debug, Default)]
struct VoiceCaptureState {
    controller: VoiceInputController,
    capture: Option<Recording>,
    abort: Option<(u64, crate::units::u077a::abort::VoiceAbortController)>,
}

/// Joined click-to-record operation state. The session deliberately does not
/// spawn timers or tasks: GPUI/window owners schedule maximum-duration stops,
/// cancellation signals, and animation frames using their native runtimes. It
/// is a clonable single-threaded UI handle; clones share one capture operation.
#[derive(Clone, Debug, Default)]
pub struct VoiceCaptureSession {
    state: std::rc::Rc<std::cell::RefCell<VoiceCaptureState>>,
}

impl VoiceCaptureSession {
    pub fn new() -> Self {
        Self::default()
    }

    /// Snapshot the visible controller state. Mutation remains method-owned so
    /// pending asynchronous transcription cannot alias it.
    pub fn controller_snapshot(&self) -> VoiceInputController {
        self.state.borrow().controller.clone()
    }

    /// Inspect the currently owned capture without escaping the state borrow.
    pub fn with_capture<R>(&self, inspect: impl FnOnce(&Recording) -> R) -> Option<R> {
        self.state
            .borrow()
            .capture
            .as_ref()
            .map(|capture| inspect(capture))
    }

    /// Feed native mono samples into the active fake/platform capture.
    pub fn push_capture_samples(&self, samples: &[f32]) -> bool {
        let mut state = self.state.borrow_mut();
        let Some(capture) = state.capture.as_mut() else {
            return false;
        };
        capture.push_samples(samples);
        true
    }

    /// Begin one permission/acquisition request. The composer span must be
    /// captured synchronously by the caller before opening the microphone.
    pub fn begin(
        &self,
        catalog: &SpeechCatalog,
        connected: bool,
        locked: bool,
        span: TokenSpan,
    ) -> Option<u64> {
        let mut state = self.state.borrow_mut();
        let active = state.controller.start(catalog, connected, locked, span)?;
        state.abort = Some((
            active.generation,
            crate::units::u077a::abort::VoiceAbortController::new(),
        ));
        Some(active.generation)
    }

    /// Current transcription cancellation signal for one generation.
    pub fn abort_signal(
        &self,
        generation: u64,
    ) -> Option<crate::units::u077a::abort::VoiceAbortSignal> {
        self.state
            .borrow()
            .abort
            .as_ref()
            .filter(|(active, _)| *active == generation)
            .map(|(_, controller)| controller.signal())
    }

    /// Publish a successfully acquired native capture. A late permission grant
    /// after cancellation/session replacement is rejected; the adapter must
    /// release that grant immediately, exactly as the browser object does.
    pub fn capture_started(&self, generation: u64, capture: Recording) -> bool {
        let mut state = self.state.borrow_mut();
        if !state.controller.recording_started(generation) {
            return false;
        }
        state.capture = Some(capture);
        true
    }

    /// Device acquisition or startup failed before recording became visible.
    pub fn acquisition_failed(
        &self,
        generation: u64,
        kind: RecordingErrorKind,
        locale: VoiceLocale,
    ) -> bool {
        let mut state = self.state.borrow_mut();
        state.capture = None;
        let published = state.controller.capture_failed(generation, kind, locale);
        if published {
            state.abort = None;
        }
        published
    }

    /// Stop, convert, transcribe, and insert one active recording. The state
    /// borrow is never held across the Remote await, so cancellation/session
    /// replacement can invalidate and abort the operation while it is pending.
    pub async fn finish<R, I>(
        &self,
        remote: &R,
        insertion: &mut I,
        locale: VoiceLocale,
    ) -> VoiceCaptureFinish
    where
        R: SpeechRemoteTransport,
        R::Error: Display,
        I: DraftInsertion,
    {
        enum Preflight {
            Done(VoiceCaptureFinish),
            Submit {
                generation: u64,
                span: TokenSpan,
                request: crate::units::u077a::types::TranscriptionRequest,
                signal: crate::units::u077a::abort::VoiceAbortSignal,
            },
        }

        let preflight = {
            let mut state = self.state.borrow_mut();
            let Some(generation) = state.controller.finish() else {
                return VoiceCaptureFinish::NotRecording;
            };
            let Some(active) = state.controller.active().cloned() else {
                return VoiceCaptureFinish::Stale;
            };
            let Some(capture) = state.capture.as_mut() else {
                return VoiceCaptureFinish::Stale;
            };
            let wav = match capture.stop(active.max_duration_seconds) {
                Ok(wav) => wav,
                Err(error) => {
                    state
                        .controller
                        .capture_failed(generation, error.kind, locale);
                    state.capture = None;
                    state.abort = None;
                    return VoiceCaptureFinish::ConversionFailed(error.kind);
                }
            };
            match state
                .controller
                .conversion_finished(generation, &wav, locale)
            {
                crate::units::u077a::controller::ConversionOutcome::Submit(request) => {
                    let Some(signal) = state
                        .abort
                        .as_ref()
                        .filter(|(active, _)| *active == generation)
                        .map(|(_, controller)| controller.signal())
                    else {
                        return VoiceCaptureFinish::Stale;
                    };
                    Preflight::Submit {
                        generation,
                        span: active.span,
                        request,
                        signal,
                    }
                }
                crate::units::u077a::controller::ConversionOutcome::TooLarge => {
                    state.capture = None;
                    state.abort = None;
                    Preflight::Done(VoiceCaptureFinish::TooLarge)
                }
                crate::units::u077a::controller::ConversionOutcome::Stale => {
                    if state.controller.active().is_none() {
                        if let Some(capture) = state.capture.as_mut() {
                            capture.dispose();
                        }
                        state.capture = None;
                        state.abort = None;
                    }
                    Preflight::Done(VoiceCaptureFinish::Stale)
                }
            }
        };
        let Preflight::Submit {
            generation,
            span,
            request,
            signal,
        } = preflight
        else {
            let Preflight::Done(outcome) = preflight else {
                unreachable!()
            };
            return outcome;
        };

        let result = remote.transcribe(request, signal).await;
        match result {
            RemoteResult::Err(error) => {
                let mut state = self.state.borrow_mut();
                if !state
                    .controller
                    .transcription_failed(generation, &error.to_string(), locale)
                {
                    if state.controller.active().is_none() {
                        if let Some(capture) = state.capture.as_mut() {
                            capture.dispose();
                        }
                        state.capture = None;
                        state.abort = None;
                    }
                    return VoiceCaptureFinish::Stale;
                }
                state.capture = None;
                state.abort = None;
                VoiceCaptureFinish::RemoteFailed
            }
            RemoteResult::Ok(transcript) => {
                let live = {
                    let state = self.state.borrow();
                    generation == state.controller.generation()
                        && state
                            .controller
                            .active()
                            .is_some_and(|active| active.generation == generation)
                };
                if !live {
                    let mut state = self.state.borrow_mut();
                    if let Some(capture) = state.capture.as_mut() {
                        capture.dispose();
                    }
                    state.capture = None;
                    state.abort = None;
                    return VoiceCaptureFinish::Stale;
                }
                let inserted =
                    !transcript.text.is_empty() && insertion.insert_text(&transcript.text, span);
                let mut state = self.state.borrow_mut();
                let outcome = state.controller.transcription_finished(
                    generation,
                    &transcript,
                    inserted,
                    locale,
                );
                state.capture = None;
                state.abort = None;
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
    pub fn insert_pending<I>(&self, insertion: &mut I, span: TokenSpan) -> bool
    where
        I: DraftInsertion,
    {
        let pending = self.state.borrow().controller.pending_text.clone();
        let inserted = !pending.is_empty() && insertion.insert_text(&pending, span);
        self.state.borrow_mut().controller.insert_pending(inserted)
    }

    /// Cancel/discard, abort in-flight transcription, and release capture.
    pub fn cancel(&self) -> bool {
        let mut state = self.state.borrow_mut();
        if let Some((_, abort)) = state.abort.take() {
            abort.abort("cancelled");
        }
        if let Some(capture) = state.capture.as_mut() {
            capture.dispose();
        }
        state.capture = None;
        state.controller.cancel()
    }

    /// Publish a device interruption immediately, even if platform resource
    /// closure continues asynchronously in the adapter.
    pub fn interrupted(&self, generation: u64, locale: VoiceLocale) -> bool {
        let mut state = self.state.borrow_mut();
        if !state.controller.interrupted(generation, locale) {
            return false;
        }
        if let Some((_, abort)) = state.abort.take() {
            abort.abort("interrupted");
        }
        if let Some(capture) = state.capture.as_mut() {
            capture.dispose();
        }
        state.capture = None;
        true
    }

    /// Unmount/session replacement joins cancellation and capture release.
    pub fn dispose(&self) {
        self.cancel();
    }
}

/// Convenience helper mirroring the oracle's synchronous caret capture before
/// microphone acquisition.
pub fn begin_voice_capture<I: DraftInsertion>(
    session: &VoiceCaptureSession,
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
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;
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
            _signal: crate::units::u077a::abort::VoiceAbortSignal,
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

    struct CancellationObservingRemote {
        started: dsh_prelude::tokio::sync::watch::Sender<bool>,
    }
    #[async_trait]
    impl SpeechRemoteTransport for CancellationObservingRemote {
        type Error = String;
        async fn transcribe(
            &self,
            _request: TranscriptionRequest,
            signal: crate::units::u077a::abort::VoiceAbortSignal,
        ) -> RemoteResult<Transcript, Self::Error> {
            self.started.send_replace(true);
            signal.cancelled().await;
            RemoteResult::Ok(Transcript {
                text: "late".into(),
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

    #[derive(Clone, Default)]
    struct SharedDraft {
        inserted: Rc<RefCell<Vec<String>>>,
        accept: Rc<Cell<bool>>,
    }
    impl DraftInsertion for SharedDraft {
        fn capture_insertion(&mut self) -> TokenSpan {
            TokenSpan {
                start: 2,
                end: 2,
                draft_rev: 1,
            }
        }
        fn insert_text(&mut self, text: &str, _span: TokenSpan) -> bool {
            self.inserted.borrow_mut().push(text.to_owned());
            self.accept.get()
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
            let session = VoiceCaptureSession::new();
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
            assert_eq!(session.controller_snapshot().phase, VoiceUiPhase::Idle);
        });
    }

    #[test]
    fn fake_device_conflict_preserves_text_until_explicit_insertion() {
        runtime().block_on(async {
            let catalog = catalog();
            let session = VoiceCaptureSession::new();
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
            assert_eq!(session.controller_snapshot().pending_text, "conflicted");
            draft.accept = true;
            let fresh = draft.capture_insertion();
            assert!(session.insert_pending(&mut draft, fresh));
            assert_eq!(session.controller_snapshot().phase, VoiceUiPhase::Idle);
        });
    }

    /// The oracle passes an AbortSignal into transcription. Cancellation must
    /// reach that signal while the Remote future is pending, then generation
    /// invalidation must suppress the late transcript and insertion.
    #[test]
    fn cancellation_aborts_pending_transcription_and_suppresses_late_insertion() {
        let runtime = runtime();
        let local = dsh_prelude::tokio::task::LocalSet::new();
        local.block_on(&runtime, async {
            let catalog = catalog();
            let session = VoiceCaptureSession::new();
            let mut acquisition_draft = SharedDraft::default();
            let generation =
                begin_voice_capture(&session, &catalog, true, false, &mut acquisition_draft)
                    .expect("ready catalog starts capture");
            let mut device = Recording::new("fake-usb");
            device.start().unwrap();
            device.push_samples(&[0.5; 16_000]);
            assert!(session.capture_started(generation, device));

            let (started, started_rx) = dsh_prelude::tokio::sync::watch::channel(false);
            let remote = CancellationObservingRemote { started };
            let finish_session = session.clone();
            let draft = SharedDraft::default();
            draft.accept.set(true);
            let mut insertion = draft.clone();
            let finish = dsh_prelude::tokio::task::spawn_local(async move {
                finish_session
                    .finish(&remote, &mut insertion, VoiceLocale::En)
                    .await
            });

            while !*started_rx.borrow() {
                dsh_prelude::tokio::task::yield_now().await;
            }
            assert!(session.cancel());
            assert_eq!(finish.await.unwrap(), VoiceCaptureFinish::Stale);
            assert!(draft.inserted.borrow().is_empty());
            assert_eq!(session.controller_snapshot().phase, VoiceUiPhase::Idle);
        });
    }

    #[test]
    fn wav_bytes_are_base64_encoded_only_after_byte_admission() {
        let wav = crate::units::u077a::audio::encode_wave(&[0.0, 0.5]);
        assert_eq!(audio_base64(&wav).len(), 64);
    }
}
