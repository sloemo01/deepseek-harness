//! Native-view presentation model for the voice controls.
//!
//! The browser oracle's JSX and stylesheet are represented here as typed,
//! platform-neutral view facts: exact copy, accessibility roles/labels, control
//! visibility, hit behavior, dimensions, spacing, colors and waveform geometry.
//! A GPUI adapter can render these facts one-to-one without reimplementing the
//! voice state machine or reverse-engineering presentation decisions.

use std::collections::BTreeMap;

use crate::units::u077a::{
    audio::WaveformBar,
    controller::{VoiceInputController, VoiceUiPhase, speech_usable},
    locale::{VoiceLocale, translate},
    preparation::{
        PreparationInteraction, PreparationTone, can_cancel_preparation, can_prepare, decimal_gb,
        download_source_label, language_name, preparation_failure_lines, preparation_metric,
        preparation_summary, preparation_tone, step_tone,
    },
    types::{SpeechPreparationPhase, SpeechProviderLocation, SpeechProviderView, SpeechReadiness},
};

/// Exact logical stylesheet values from `VoiceInput.module.css`. Colors refer
/// to semantic theme tokens by their oracle custom-property names.
pub mod css {
    pub const TRIGGER_WIDTH: f32 = 28.0;
    pub const ROUND_BUTTON_SIZE: f32 = 32.0;
    pub const CAPTURE_GAP: f32 = 12.0;
    pub const CAPTURE_MIN_HEIGHT: f32 = 34.0;
    pub const WAVEFORM_HEIGHT: f32 = 24.0;
    pub const WAVEFORM_MIN_WIDTH: f32 = 24.0;
    pub const ACTIVITY_MESSAGE_GAP: f32 = 8.0;
    pub const ACTIVITY_MESSAGE_FONT: f32 = 12.0;
    pub const PREPARATION_GAP: f32 = 10.0;
    pub const PREPARATION_PADDING: f32 = 14.0;
    pub const PREPARATION_MARGIN_Y: f32 = 12.0;
    pub const PREPARATION_RADIUS: f32 = 10.0;
    pub const PREPARATION_BORDER: f32 = 0.5;
    pub const PREPARATION_FONT: f32 = 13.0;
    pub const ACTIONS_GAP: f32 = 8.0;
    pub const SUMMARY_MIN_HEIGHT: f32 = 28.0;
    pub const SUMMARY_GAP: f32 = 4.0;
    pub const METRIC_FONT: f32 = 12.0;
    pub const PROGRESS_HEIGHT: f32 = 6.0;
    pub const STEPS_GAP: f32 = 14.0;
    pub const STEPS_PADDING_TOP: f32 = 16.0;
    pub const STEPS_PADDING_BOTTOM: f32 = 2.0;
    pub const STEP_GAP: f32 = 10.0;
    pub const STEP_LINE_HEIGHT: f32 = 18.0;
    pub const STEP_PROGRESS_GAP: f32 = 6.0;
    pub const STEP_PROGRESS_MARGIN_TOP: f32 = 6.0;
    pub const STEP_DETAIL_FONT: f32 = 11.0;
    pub const PREFERENCES_GAP: f32 = 12.0;
    pub const PREFERENCES_MARGIN_Y: f32 = 18.0;
    pub const FIELD_LABEL_COLUMN: f32 = 100.0;
    pub const FIELD_CONTROL_MIN: f32 = 120.0;
    pub const FIELD_CONTROL_MAX: f32 = 280.0;
    pub const FIELD_ROW_GAP: f32 = 12.0;
    pub const SELECT_RADIUS: f32 = 6.0;
    pub const SELECT_PADDING_Y: f32 = 6.0;
    pub const SELECT_PADDING_X: f32 = 10.0;
    pub const SETTINGS_CARD_PADDING: f32 = 16.0;
    pub const SETUP_ESTIMATE_GAP: f32 = 10.0;
    pub const SETUP_ESTIMATE_PADDING: f32 = 12.0;
    pub const SETUP_ESTIMATE_RADIUS: f32 = 8.0;
    pub const SETUP_ESTIMATE_DT_WIDTH: f32 = 72.0;
    pub const SETUP_ESTIMATE_ROW_GAP: f32 = 10.0;
    pub const DEVICE_METER_RIGHT: f32 = 24.0;
    pub const DEVICE_SELECT_METER_PADDING_RIGHT: f32 = 72.0;
    pub const INPUT_LEVEL_GAP: f32 = 3.0;
    pub const INPUT_LEVEL_BAR_WIDTH: f32 = 3.0;
    pub const INPUT_LEVEL_BAR_HEIGHT: f32 = 12.0;
    pub const INPUT_LEVEL_BAR_RADIUS: f32 = 1.0;
    pub const NARROW_BREAKPOINT: f32 = 480.0;

    pub const COLOR_SELECTOR: &str = "var(--dsw-specific-selector)";
    pub const COLOR_INTERACTIVE_HOVER_SOLID: &str = "var(--dsw-alias-interactive-bg-hover-solid)";
    pub const COLOR_LABEL_SECONDARY: &str = "var(--dsw-alias-label-secondary)";
    pub const COLOR_LABEL_TERTIARY: &str = "var(--dsw-alias-label-tertiary)";
    pub const COLOR_BORDER_L1: &str = "var(--dsw-alias-border-l1)";
    pub const COLOR_ERROR: &str = "var(--dsw-alias-state-error-primary)";
    pub const COLOR_PROGRESS_ACCENT: &str = "var(--dsw-alias-state-business-primary)";
    pub const COLOR_SUCCESS: &str = "var(--dsw-alias-state-success-primary)";
    pub const COLOR_HOVER: &str = "var(--dsw-alias-interactive-bg-hover)";
}

/// Product glyph names already owned by the native icon foundation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VoiceIcon {
    MicrophoneOutline,
    CloseOutline,
    StopFill,
    ChevronDownOutline,
}

/// Trigger or expanded capture row chosen by the controller.
#[derive(Clone, Debug, PartialEq)]
pub enum VoiceInputPresentation {
    Trigger(TriggerPresentation),
    Capture(CaptureRowPresentation),
}

#[derive(Clone, Debug, PartialEq)]
pub struct TriggerPresentation {
    pub tooltip: String,
    pub tooltip_enabled: bool,
    pub aria_label: String,
    pub aria_haspopup_dialog: bool,
    pub disabled: bool,
    pub prevent_default_on_mouse_down: bool,
    pub icon: VoiceIcon,
    pub width_px: f32,
    pub setup_dialog: SetupDialogPresentation,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CaptureRowPresentation {
    pub activity: VoiceUiPhase,
    pub cancel_label: String,
    pub content: CaptureContentPresentation,
    pub trailing_action: Option<CaptureActionPresentation>,
    pub gap_px: f32,
    pub min_height_px: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum CaptureContentPresentation {
    Waveform {
        label: String,
        height_px: f32,
        min_width_px: f32,
        bars: Vec<WaveformBar>,
    },
    Status {
        text: String,
        title: String,
        ongoing: bool,
        font_px: f32,
        ellipsis: bool,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum CaptureActionPresentation {
    Stop { label: String },
    Insert { label: String },
    Retry { label: String, disabled: bool },
}

/// Modal presentation facts; the details button is absent when navigation is unavailable.
#[derive(Clone, Debug, PartialEq)]
pub struct SetupDialogPresentation {
    pub open: bool,
    pub title: String,
    pub description: String,
    pub close_label: String,
    pub later_label: String,
    pub details_label: Option<String>,
    pub autofocus_details: bool,
}

/// Build the exact trigger/capture presentation for one controller state.
pub fn voice_input_presentation(
    controller: &VoiceInputController,
    readiness: &SpeechReadiness,
    locked: bool,
    plugin_navigation: bool,
    waveform_bars: Vec<WaveformBar>,
    locale: VoiceLocale,
) -> VoiceInputPresentation {
    let usable = speech_usable(readiness);
    if controller.phase == VoiceUiPhase::Idle {
        let needs_installation = readiness.connected
            && readiness
                .catalog
                .as_ref()
                .and_then(|catalog| catalog.selected_provider())
                .is_some_and(|provider| {
                    provider.location == SpeechProviderLocation::HostLocal
                        && provider.preparation.phase == SpeechPreparationPhase::Unprepared
                });
        return VoiceInputPresentation::Trigger(TriggerPresentation {
            tooltip: translate(locale, "dictate", &[]),
            tooltip_enabled: usable,
            aria_label: translate(
                locale,
                if usable {
                    "start"
                } else {
                    "setupPrompt.trigger"
                },
                &[],
            ),
            aria_haspopup_dialog: !usable,
            disabled: locked,
            prevent_default_on_mouse_down: true,
            icon: VoiceIcon::MicrophoneOutline,
            width_px: css::TRIGGER_WIDTH,
            setup_dialog: setup_dialog_presentation(
                controller.setup_open && !usable,
                needs_installation,
                plugin_navigation,
                locale,
            ),
        });
    }

    let pending = !controller.pending_text.is_empty();
    let provider_waking = readiness
        .catalog
        .as_ref()
        .and_then(|catalog| catalog.selected_provider())
        .is_some_and(|provider| provider.preparation.phase == SpeechPreparationPhase::Waking);
    let content = if controller.phase == VoiceUiPhase::Recording {
        CaptureContentPresentation::Waveform {
            label: translate(locale, "recording", &[]),
            height_px: css::WAVEFORM_HEIGHT,
            min_width_px: css::WAVEFORM_MIN_WIDTH,
            bars: waveform_bars,
        }
    } else {
        let text = if controller.phase == VoiceUiPhase::Feedback {
            controller.message.clone()
        } else if controller.phase == VoiceUiPhase::Requesting {
            translate(locale, "requesting", &[])
        } else if provider_waking {
            translate(locale, "wakingShort", &[])
        } else {
            translate(locale, "transcribingShort", &[])
        };
        CaptureContentPresentation::Status {
            title: if pending {
                controller.pending_text.clone()
            } else {
                controller.message.clone()
            },
            text,
            ongoing: matches!(
                controller.phase,
                VoiceUiPhase::Requesting | VoiceUiPhase::Transcribing
            ),
            font_px: css::ACTIVITY_MESSAGE_FONT,
            ellipsis: true,
        }
    };
    let trailing_action = match controller.phase {
        VoiceUiPhase::Recording => Some(CaptureActionPresentation::Stop {
            label: translate(locale, "stop", &[]),
        }),
        VoiceUiPhase::Feedback if pending => Some(CaptureActionPresentation::Insert {
            label: translate(locale, "insert", &[]),
        }),
        VoiceUiPhase::Feedback => Some(CaptureActionPresentation::Retry {
            label: translate(locale, "retryRecording", &[]),
            disabled: !usable || locked,
        }),
        _ => None,
    };
    VoiceInputPresentation::Capture(CaptureRowPresentation {
        activity: controller.phase,
        cancel_label: translate(locale, if pending { "discard" } else { "cancel" }, &[]),
        content,
        trailing_action,
        gap_px: css::CAPTURE_GAP,
        min_height_px: css::CAPTURE_MIN_HEIGHT,
    })
}

/// Shared modal copy for activation guidance and unavailable recognition.
pub fn setup_dialog_presentation(
    open: bool,
    needs_installation: bool,
    navigation_available: bool,
    locale: VoiceLocale,
) -> SetupDialogPresentation {
    SetupDialogPresentation {
        open,
        title: translate(
            locale,
            if needs_installation {
                "setupPrompt.title"
            } else {
                "setupPrompt.unavailableTitle"
            },
            &[],
        ),
        description: translate(
            locale,
            if needs_installation {
                "setupPrompt.body"
            } else {
                "setupPrompt.unavailableBody"
            },
            &[],
        ),
        close_label: translate(locale, "cancel", &[]),
        later_label: translate(locale, "setupPrompt.later", &[]),
        details_label: navigation_available.then(|| {
            translate(
                locale,
                if needs_installation {
                    "setupPrompt.open"
                } else {
                    "setupPrompt.details"
                },
                &[],
            )
        }),
        autofocus_details: true,
    }
}

/// One ordered preparation step row.
#[derive(Clone, Debug, PartialEq)]
pub struct PreparationStepPresentation {
    pub key: &'static str,
    pub status_key: &'static str,
    pub label: String,
    pub aria_label: String,
    pub tone: PreparationTone,
    pub active_detail: Option<PreparationStepDetailPresentation>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PreparationStepDetailPresentation {
    pub metric: String,
    pub progress: Option<ProgressPresentation>,
    pub resource: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ProgressPresentation {
    pub label: String,
    pub value: u64,
    pub max: u64,
    pub height_px: f32,
}

/// Full preparation-card presentation independent of the retained interaction callbacks.
#[derive(Clone, Debug, PartialEq)]
pub struct PreparationCardPresentation {
    pub provider_id: String,
    pub provider_name: String,
    pub setup_estimate: Option<SetupEstimatePresentation>,
    pub disclosure: DisclosurePresentation,
    pub collapsed_progress: Option<ProgressPresentation>,
    pub failure_lines: Vec<String>,
    pub source_choice: Option<SourceChoicePresentation>,
    pub prepare: Option<PreparationButtonPresentation>,
    pub cancel: Option<PreparationButtonPresentation>,
    pub command_error: Option<String>,
    pub padding_px: f32,
    pub radius_px: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SetupEstimatePresentation {
    pub intro: String,
    pub rows: Vec<(String, String)>,
    pub note: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DisclosurePresentation {
    pub open: bool,
    pub expandable: bool,
    pub title: String,
    pub collapsed_metric: String,
    pub chevron: bool,
    pub tone: PreparationTone,
    pub steps: Vec<PreparationStepPresentation>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PreparationButtonPresentation {
    pub label: String,
    pub disabled: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SourceChoicePresentation {
    pub label: String,
    pub selected: String,
    pub disabled: bool,
    pub options: Vec<(String, String)>,
    pub help: String,
}

fn step_kind_key(
    kind: crate::units::u077a::types::SpeechPreparationStepKind,
) -> (&'static str, &'static str) {
    use crate::units::u077a::types::SpeechPreparationStepKind as Kind;
    match kind {
        Kind::Check => ("check", "step.check"),
        Kind::Model => ("model", "step.model"),
        Kind::Vad => ("vad", "step.vad"),
        Kind::Verify => ("verify", "step.verify"),
        Kind::Load => ("load", "step.load"),
    }
}
fn step_status_key(
    status: crate::units::u077a::types::SpeechPreparationStepStatus,
) -> &'static str {
    use crate::units::u077a::types::SpeechPreparationStepStatus as Status;
    match status {
        Status::Pending => "stepStatus.pending",
        Status::Running => "stepStatus.running",
        Status::Complete => "stepStatus.complete",
        Status::Failed => "stepStatus.failed",
        Status::Cancelled => "stepStatus.cancelled",
    }
}

fn progress_view(
    state: &crate::units::u077a::types::SpeechPreparationState,
    locale: VoiceLocale,
) -> Option<ProgressPresentation> {
    (state.phase == SpeechPreparationPhase::Downloading)
        .then(|| {
            state.total_bytes.map(|max| ProgressPresentation {
                label: translate(locale, "downloadProgress", &[]),
                value: state.completed_bytes.unwrap_or(0),
                max,
                height_px: css::PROGRESS_HEIGHT,
            })
        })
        .flatten()
}

/// Build the exact visible preparation card for a provider and interaction state.
pub fn preparation_card_presentation(
    provider: &SpeechProviderView,
    connected: bool,
    expanded: bool,
    chosen_source: &str,
    submitting: bool,
    command_error: Option<&str>,
    now_ms: u64,
    locale: VoiceLocale,
) -> PreparationCardPresentation {
    let state = &provider.preparation;
    let metric = preparation_metric(state, now_ms, locale);
    let progress = progress_view(state, locale);
    let steps = state.steps.clone().unwrap_or_default();
    let step_views = steps
        .iter()
        .map(|step| {
            let (kind_key, label_key) = step_kind_key(step.kind);
            let label = translate(locale, label_key, &[("name", provider.name.as_str())]);
            let status_label = translate(locale, step_status_key(step.status), &[]);
            let active_detail = (step.status
                == crate::units::u077a::types::SpeechPreparationStepStatus::Running)
                .then(|| PreparationStepDetailPresentation {
                    metric: metric.clone(),
                    progress: progress.clone(),
                    resource: (state.phase == SpeechPreparationPhase::Downloading)
                        .then(|| state.resource.clone())
                        .flatten(),
                });
            let _ = kind_key;
            PreparationStepPresentation {
                key: match step.kind {
                    crate::units::u077a::types::SpeechPreparationStepKind::Check => "check",
                    crate::units::u077a::types::SpeechPreparationStepKind::Model => "model",
                    crate::units::u077a::types::SpeechPreparationStepKind::Vad => "vad",
                    crate::units::u077a::types::SpeechPreparationStepKind::Verify => "verify",
                    crate::units::u077a::types::SpeechPreparationStepKind::Load => "load",
                },
                status_key: step_status_key(step.status),
                aria_label: format!("{label} · {status_label}"),
                label,
                tone: step_tone(step.status),
                active_detail,
            }
        })
        .collect();
    let estimate = if state.phase == SpeechPreparationPhase::Unprepared
        && provider.location == SpeechProviderLocation::HostLocal
    {
        provider
            .setup_estimate
            .as_ref()
            .map(|estimate| SetupEstimatePresentation {
                intro: translate(locale, "setup.local", &[]),
                rows: vec![
                    (
                        translate(locale, "setup.disk", &[]),
                        translate(
                            locale,
                            "setup.diskValue",
                            &[("gb", &decimal_gb(estimate.recommended_disk_bytes))],
                        ),
                    ),
                    (
                        translate(locale, "setup.memory", &[]),
                        translate(
                            locale,
                            "setup.memoryValue",
                            &[("gb", &decimal_gb(estimate.expected_memory_bytes))],
                        ),
                    ),
                    (
                        translate(locale, "setup.time", &[]),
                        translate(
                            locale,
                            "setup.timeValue",
                            &[
                                ("min", &estimate.minimum_minutes.to_string()),
                                ("max", &estimate.maximum_minutes.to_string()),
                            ],
                        ),
                    ),
                ],
                note: translate(locale, "setup.estimateNote", &[]),
            })
    } else {
        None
    };
    let failure_lines = if state.phase == SpeechPreparationPhase::Failed {
        preparation_failure_lines(state.message.as_deref(), state.download.as_ref(), locale)
    } else {
        Vec::new()
    };
    let sources = provider.download_sources.clone().unwrap_or_default();
    let selected = if sources.iter().any(|source| source == chosen_source) {
        chosen_source.to_owned()
    } else if sources.len() == 1 {
        sources[0].clone()
    } else {
        String::new()
    };
    let source_choice = (can_prepare(state.phase) && !sources.is_empty()).then(|| {
        let mut options = Vec::new();
        if sources.len() > 1 {
            options.push((String::new(), translate(locale, "sourceAuto", &[])));
        }
        options.extend(
            sources
                .iter()
                .map(|source| (source.clone(), download_source_label(source, locale))),
        );
        SourceChoicePresentation {
            label: translate(locale, "sourceChoice", &[]),
            disabled: !connected || submitting || sources.len() == 1,
            selected: selected.clone(),
            options,
            help: translate(
                locale,
                if selected.is_empty() {
                    "sourceAutoHelp"
                } else {
                    "sourceManualHelp"
                },
                &[],
            ),
        }
    });
    PreparationCardPresentation {
        provider_id: provider.id.to_string(),
        provider_name: provider.name.clone(),
        setup_estimate: estimate,
        disclosure: DisclosurePresentation {
            open: expanded,
            expandable: !steps.is_empty(),
            title: if expanded {
                translate(locale, "preparationSteps", &[])
            } else {
                preparation_summary(provider, connected, locale)
            },
            collapsed_metric: metric,
            chevron: state.steps.is_some(),
            tone: preparation_tone(state),
            steps: step_views,
        },
        collapsed_progress: if expanded { None } else { progress },
        failure_lines,
        source_choice,
        prepare: can_prepare(state.phase).then(|| PreparationButtonPresentation {
            label: translate(
                locale,
                if state.phase == SpeechPreparationPhase::Unprepared {
                    "prepare"
                } else {
                    "retryPrepare"
                },
                &[],
            ),
            disabled: !connected || submitting,
        }),
        cancel: can_cancel_preparation(state).then(|| PreparationButtonPresentation {
            label: translate(locale, "cancelPrepare", &[]),
            disabled: !connected || submitting || state.phase == SpeechPreparationPhase::Cancelling,
        }),
        command_error: command_error
            .map(|message| translate(locale, "failed", &[("message", message)])),
        padding_px: css::PREPARATION_PADDING,
        radius_px: css::PREPARATION_RADIUS,
    }
}

/// Voice preference rows rendered above provider cards.
#[derive(Clone, Debug, PartialEq)]
pub struct VoicePreferencesPresentation {
    pub provider_label: String,
    pub provider_options: Vec<(String, String)>,
    pub selected_provider: String,
    pub language_label: String,
    pub language_options: Vec<(String, String)>,
    pub selected_language: String,
    pub location_copy: String,
    pub disabled: bool,
}

/// Build provider/language select contents exactly in Host catalog order.
pub fn voice_preferences_presentation(
    readiness: &SpeechReadiness,
    saving: bool,
    locale: VoiceLocale,
) -> Option<VoicePreferencesPresentation> {
    let catalog = readiness.catalog.as_ref()?;
    let selected = catalog.selected_provider();
    Some(VoicePreferencesPresentation {
        provider_label: translate(locale, "provider", &[]),
        provider_options: catalog
            .providers
            .iter()
            .map(|provider| (provider.id.to_string(), provider.name.clone()))
            .collect(),
        selected_provider: catalog.selection.provider_id.to_string(),
        language_label: translate(locale, "language", &[]),
        language_options: selected
            .map(|provider| {
                provider
                    .languages
                    .iter()
                    .map(|language| (language.clone(), language_name(language, locale)))
                    .collect()
            })
            .unwrap_or_default(),
        selected_language: catalog.selection.language.clone(),
        location_copy: translate(
            locale,
            if selected.is_some_and(|provider| provider.location == SpeechProviderLocation::Cloud) {
                "cloud"
            } else {
                "local"
            },
            &[],
        ),
        disabled: !readiness.connected || saving,
    })
}

/// One rendered option in the native select control.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SelectOptionPresentation {
    pub value: String,
    pub label: String,
    pub disabled: bool,
    pub selected: bool,
}

/// Eight-bar input-level meter; bars are ordered left-to-right.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InputLevelPresentation {
    pub aria_label: String,
    pub active: [bool; 8],
}

/// Exact device-row presentation: label, select, overlaid meter, and adjacent error.
#[derive(Clone, Debug, PartialEq)]
pub struct MicrophonePickerPresentation {
    pub label: String,
    pub control_id: &'static str,
    pub selected_value: String,
    pub options: Vec<SelectOptionPresentation>,
    pub meter: Option<InputLevelPresentation>,
    pub meter_offsets_select_padding: bool,
    pub error: Option<String>,
    pub label_column_px: f32,
    pub row_gap_px: f32,
}

/// Build the microphone picker view facts from reconciled picker state.
pub fn microphone_picker_presentation(
    controller: &crate::units::u077a::picker::MicrophonePickerController,
    selected: &crate::units::u077a::microphone::MicrophoneDevice,
    amplitude: f32,
    locale: VoiceLocale,
) -> MicrophonePickerPresentation {
    use crate::units::u077a::{
        audio::input_level_active_bars, microphone::microphone_display_name,
    };
    let choices = controller.visible_choices(&selected.id);
    let options = choices
        .iter()
        .enumerate()
        .map(|(index, device)| SelectOptionPresentation {
            value: device.id.clone(),
            label: microphone_display_name(device, index, selected, locale),
            disabled: device.unavailable,
            selected: device.id == selected.id,
        })
        .collect();
    let meter = controller.meter_visible(selected).then(|| {
        let count = input_level_active_bars(amplitude, 8);
        let mut active = [false; 8];
        for (index, bar) in active.iter_mut().enumerate() {
            *bar = index < count;
        }
        InputLevelPresentation {
            aria_label: translate(locale, "inputLevel", &[]),
            active,
        }
    });
    let error = if let Some(kind) = controller.state.error_kind {
        Some(translate(locale, kind.key(), &[]))
    } else {
        controller
            .state
            .error_message
            .as_deref()
            .map(|message| translate(locale, "failed", &[("message", message)]))
    };
    MicrophonePickerPresentation {
        label: translate(locale, "inputDevice", &[]),
        control_id: "voice-input-device",
        selected_value: selected.id.clone(),
        options,
        meter_offsets_select_padding: meter.is_some(),
        meter,
        error,
        label_column_px: css::FIELD_LABEL_COLUMN,
        row_gap_px: css::FIELD_ROW_GAP,
    }
}

/// Complete voice settings/bundle-details presentation. Loading, configuration
/// errors, preference selects, microphone preview and every provider card are
/// siblings in the same order as the React oracle.
#[derive(Clone, Debug, PartialEq)]
pub struct VoicePreparationPagePresentation {
    pub preferences: Option<VoicePreferencesPresentation>,
    pub microphone: Option<MicrophonePickerPresentation>,
    pub configuration_error: Option<String>,
    pub cards: Vec<PreparationCardPresentation>,
    pub loading: Option<String>,
    pub readiness_error: Option<String>,
}

/// Input state retained for each independently keyed provider card.
pub fn voice_preparation_page_presentation(
    readiness: &SpeechReadiness,
    saving: bool,
    configuration_error: Option<&str>,
    microphone: Option<MicrophonePickerPresentation>,
    interactions: &BTreeMap<String, PreparationInteraction>,
    now_ms: u64,
    locale: VoiceLocale,
) -> VoicePreparationPagePresentation {
    let cards = readiness
        .catalog
        .as_ref()
        .map(|catalog| {
            catalog
                .providers
                .iter()
                .map(|provider| {
                    let key = provider.id.to_string();
                    let interaction = interactions.get(&key).cloned().unwrap_or_default();
                    preparation_card_presentation(
                        provider,
                        readiness.connected,
                        interaction.expanded,
                        &interaction.chosen_source,
                        interaction.submitting,
                        interaction.error.as_deref(),
                        now_ms,
                        locale,
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    VoicePreparationPagePresentation {
        preferences: voice_preferences_presentation(readiness, saving, locale),
        microphone: microphone.filter(|_| readiness.catalog.is_some()),
        configuration_error: configuration_error
            .filter(|_| readiness.catalog.is_some())
            .map(|message| translate(locale, "failed", &[("message", message)])),
        cards,
        loading: (readiness.catalog.is_none()).then(|| translate(locale, "loading", &[])),
        readiness_error: readiness
            .error
            .as_deref()
            .map(|message| translate(locale, "failed", &[("message", message)])),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u077a::{
        controller::VoiceInputController,
        types::{
            SpeechCatalog, SpeechPreparationState, SpeechProviderId, SpeechProviderView,
            SpeechSelection, TokenSpan,
        },
    };

    fn readiness(phase: SpeechPreparationPhase) -> SpeechReadiness {
        SpeechReadiness {
            catalog: Some(SpeechCatalog {
                providers: vec![SpeechProviderView {
                    id: SpeechProviderId::from("local"),
                    name: "SenseVoice".into(),
                    location: SpeechProviderLocation::HostLocal,
                    languages: vec!["auto".into(), "zh".into()],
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
            }),
            connected: true,
            error: None,
        }
    }

    #[test]
    fn trigger_uses_setup_copy_when_unavailable() {
        let controller = VoiceInputController::new();
        let presentation = voice_input_presentation(
            &controller,
            &readiness(SpeechPreparationPhase::Unprepared),
            false,
            true,
            vec![],
            VoiceLocale::Zh,
        );
        let VoiceInputPresentation::Trigger(trigger) = presentation else {
            panic!("expected trigger")
        };
        assert_eq!(trigger.aria_label, "打开语音输入引导");
        assert!(trigger.aria_haspopup_dialog);
        assert_eq!(trigger.width_px, 28.0);
        assert_eq!(
            trigger.setup_dialog.details_label.as_deref(),
            Some("前往安装")
        );
    }

    #[test]
    fn capture_row_uses_exact_controls_and_copy() {
        let ready = readiness(SpeechPreparationPhase::Ready);
        let catalog = ready.catalog.clone().unwrap();
        let mut controller = VoiceInputController::new();
        let active = controller
            .start(
                &catalog,
                true,
                false,
                TokenSpan {
                    start: 0,
                    end: 0,
                    draft_rev: 0,
                },
            )
            .unwrap();
        controller.recording_started(active.generation);
        let presentation =
            voice_input_presentation(&controller, &ready, false, true, vec![], VoiceLocale::Zh);
        let VoiceInputPresentation::Capture(row) = presentation else {
            panic!("expected capture")
        };
        assert_eq!(row.cancel_label, "取消");
        assert_eq!(
            row.trailing_action,
            Some(CaptureActionPresentation::Stop {
                label: "停止并识别".into()
            })
        );
        assert!(matches!(
            row.content,
            CaptureContentPresentation::Waveform { .. }
        ));
    }

    #[test]
    fn preferences_preserve_host_order_and_language_names() {
        let preferences = voice_preferences_presentation(
            &readiness(SpeechPreparationPhase::Ready),
            false,
            VoiceLocale::Zh,
        )
        .unwrap();
        assert_eq!(preferences.language_options[0].1, "自动识别");
        assert_eq!(preferences.language_options[1].1, "中文");
    }
}
