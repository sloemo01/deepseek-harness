//! Native Rust implementation of the experimental voice-input client contribution.
//!
//! The unit is split into a wire/type layer, exact locale dictionaries, canonical
//! audio conversion and capture ownership, microphone/preparation presentation
//! logic, the click-to-record state machine, plugin lifecycle semantics, and a
//! typed native-view presentation model. The split keeps behavior reusable by a
//! GPUI adapter without embedding or invoking a browser runtime.

pub mod abort;
pub mod audio;
pub mod capture_session;
pub mod controller;
pub mod gpui;
pub mod lifecycle;
pub mod locale;
pub mod microphone;
pub mod mount;
pub mod picker;
pub mod preparation;
pub mod readiness;
pub mod remote;
pub mod style;
pub mod types;
pub mod view;

pub use abort::{VoiceAbortController, VoiceAbortSignal};
pub use audio::{
    CaptureDeviceInfo, CaptureLifecycle, Recording, RecordingError, RecordingErrorKind,
    VoiceFailure, WaveformBar, WaveformModel, audio_base64, canonical_pcm_frame, encode_wave,
    failure_text, input_level_active_bars, localized_failure_text, pcm16_to_f32, rms_amplitude,
    waveform_peaks,
};
pub use capture_session::{
    DraftInsertion, VoiceCaptureFinish, VoiceCaptureSession, begin_voice_capture,
};
pub use controller::{
    ActiveVoiceCapture, ConversionOutcome, TranscriptionOutcome, VoiceInputController,
    VoicePreferencesController, VoiceTriggerAction, VoiceUiPhase, setup_needs_installation,
    setup_prompt_should_dismiss, speech_usable,
};
pub use gpui::{
    NativeSelectEvents, PreparationCardEvents, TextTip, VoiceInputEvents, VoicePreferencesEvents,
    render_microphone_picker, render_native_select, render_preparation_card, render_setup_dialog,
    render_voice_input, render_voice_preferences, render_waveform_bars,
};
pub use lifecycle::{
    INJECT, PluginNavigationPresence, VOICE_BUNDLE_KEY, VOICE_SLOT_REGISTRATIONS,
    VoiceInputLifecycle, VoiceSlotComponent, VoiceSlotRegistration, apply, unwrap_remote_result,
};
pub use locale::{EN, NS, VoiceLocale, dictionary, interpolate, lookup, translate};
pub use microphone::{
    EnumeratedMicrophone, MICROPHONE_PREFERENCE_KEY, MemoryMicrophonePreferenceStorage,
    MicrophoneChoice, MicrophoneDevice, MicrophoneDeviceStore, MicrophoneEnumeration,
    MicrophonePreferenceStorage, PersistentMicrophoneDeviceStore, microphone_display_name,
    reconcile_microphones, valid_persisted_microphone, visible_microphone_choices,
};
pub use mount::{
    VoiceMountError, VoiceMountState, VoiceMountTransaction, VoiceRemoteContribution,
    VoiceUiRegistration,
};
pub use picker::{MicrophonePickerController, MicrophonePickerEffect, MicrophonePickerState};
pub use preparation::{
    PreparationCommand, PreparationInteraction, PreparationTone, VoicePreparationController,
    byte_text, can_cancel_preparation, can_prepare, decimal_gb, download_source_label,
    elapsed_text, language_name, preparation_failure_lines, preparation_metric,
    preparation_summary, preparation_tone, selected_download_source, setup_estimate_lines,
    step_tone,
};
pub use readiness::{SpeechReadinessMirror, SpeechReadinessStreamItem, drive_readiness_stream};
pub use remote::{SpeechRemoteTransport, VoiceRemoteActions};
pub use style::{VOICE_INPUT_CSS, VoiceCssRule};
pub use types::{
    RemoteResult, SpeechCatalog, SpeechDownloadFailure, SpeechDownloadFailureReason,
    SpeechPreparationOptions, SpeechPreparationPhase, SpeechPreparationState,
    SpeechPreparationStep, SpeechPreparationStepKind, SpeechPreparationStepStatus,
    SpeechProviderId, SpeechProviderLocation, SpeechProviderView, SpeechReadiness, SpeechSelection,
    SpeechSelectionPatch, SpeechSetupEstimate, TokenSpan, Transcript, TranscriptionRequest,
};
pub use view::{
    CaptureActionPresentation, CaptureContentPresentation, CaptureRowPresentation,
    DisclosurePresentation, PreparationButtonPresentation, PreparationCardPresentation,
    PreparationStepDetailPresentation, PreparationStepPresentation, ProgressPresentation,
    SetupDialogPresentation, SetupEstimatePresentation, SourceChoicePresentation,
    TriggerPresentation, VoiceIcon, VoiceInputPresentation, VoicePreferencesPresentation,
    preparation_card_presentation, setup_dialog_presentation, voice_input_presentation,
    voice_preferences_presentation,
};
