//! Provider preparation state, progress copy, source selection, and preferences logic.

use dsh_prelude::serde::{Deserialize, Serialize};

use crate::units::u077a::{
    locale::{VoiceLocale, translate},
    types::{
        SpeechDownloadFailure, SpeechPreparationPhase, SpeechPreparationState,
        SpeechPreparationStepStatus, SpeechProviderLocation, SpeechProviderView,
    },
};

/// Visual state used by the native replacement for `StateDot`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PreparationTone {
    Done,
    Error,
    Idle,
    Ongoing,
}

/// `ready`/`standby` are done, failure is error, inactive states are idle, and
/// every timed/downloading state is ongoing.
pub fn preparation_tone(state: &SpeechPreparationState) -> PreparationTone {
    match state.phase {
        SpeechPreparationPhase::Ready | SpeechPreparationPhase::Standby => PreparationTone::Done,
        SpeechPreparationPhase::Failed => PreparationTone::Error,
        SpeechPreparationPhase::Unprepared | SpeechPreparationPhase::Cancelled => {
            PreparationTone::Idle
        }
        _ => PreparationTone::Ongoing,
    }
}

fn megabytes(bytes: u64) -> String {
    format!("{:.1}", bytes as f64 / 1_000_000.0)
}

/// Measured byte progress. Percent is floored and unknown totals remain
/// indeterminate, matching the oracle exactly.
pub fn byte_text(state: &SpeechPreparationState, locale: VoiceLocale) -> String {
    if state.phase != SpeechPreparationPhase::Downloading {
        return String::new();
    }
    let completed = state.completed_bytes.unwrap_or(0);
    match state.total_bytes {
        None => translate(
            locale,
            "downloadUnknown",
            &[("completed", &megabytes(completed))],
        ),
        Some(total) => {
            let raw = (completed as f64 / total as f64) * 100.0;
            let floored = raw.floor();
            let percent = if floored.is_nan() {
                "NaN".to_owned()
            } else if floored.is_infinite() {
                if floored.is_sign_negative() {
                    "-Infinity".to_owned()
                } else {
                    "Infinity".to_owned()
                }
            } else {
                format!("{floored:.0}")
            };
            translate(
                locale,
                "downloadBytes",
                &[
                    ("completed", &megabytes(completed)),
                    ("total", &megabytes(total)),
                    ("percent", &percent),
                ],
            )
        }
    }
}

/// Live elapsed seconds, clamped at zero for clock skew.
pub fn elapsed_text(started_at: u64, now: u64, locale: VoiceLocale) -> String {
    let seconds = now.saturating_sub(started_at) / 1000;
    translate(locale, "elapsed", &[("seconds", &seconds.to_string())])
}

/// Metric shown in the collapsed and active-step status positions.
pub fn preparation_metric(state: &SpeechPreparationState, now: u64, locale: VoiceLocale) -> String {
    if state.phase == SpeechPreparationPhase::Downloading {
        return byte_text(state, locale);
    }
    if preparation_tone(state) == PreparationTone::Ongoing {
        if let Some(started_at) = state
            .current_step()
            .and_then(|step| step.started_at)
            .or(state.started_at)
        {
            return elapsed_text(started_at, now, locale);
        }
    }
    String::new()
}

fn step_key(kind: crate::units::u077a::types::SpeechPreparationStepKind) -> &'static str {
    use crate::units::u077a::types::SpeechPreparationStepKind as Kind;
    match kind {
        Kind::Check => "step.check",
        Kind::Model => "step.model",
        Kind::Vad => "step.vad",
        Kind::Verify => "step.verify",
        Kind::Load => "step.load",
    }
}

fn preparation_key(phase: SpeechPreparationPhase) -> &'static str {
    match phase {
        SpeechPreparationPhase::Unprepared => "preparation.unprepared",
        SpeechPreparationPhase::Ready => "preparation.ready",
        SpeechPreparationPhase::Standby => "preparation.standby",
        SpeechPreparationPhase::Cancelled => "preparation.cancelled",
        SpeechPreparationPhase::Downloading => "short.downloading",
        SpeechPreparationPhase::Checking => "preparation.checking",
        SpeechPreparationPhase::Loading => "preparation.loading",
        SpeechPreparationPhase::Waking => "preparation.waking",
        SpeechPreparationPhase::Cancelling => "preparation.cancelling",
        SpeechPreparationPhase::Failed => "short.failed",
    }
}

/// Collapsed disclosure summary, including disconnection and cloud-ready special cases.
pub fn preparation_summary(
    provider: &SpeechProviderView,
    connected: bool,
    locale: VoiceLocale,
) -> String {
    let state = &provider.preparation;
    if !connected {
        return translate(locale, "reconnecting", &[]);
    }
    if preparation_tone(state) == PreparationTone::Ongoing {
        if let Some(current) = state.current_step() {
            return translate(
                locale,
                step_key(current.kind),
                &[("name", provider.name.as_str())],
            );
        }
    }
    if state.phase == SpeechPreparationPhase::Failed {
        translate(locale, "short.failed", &[])
    } else if state.phase == SpeechPreparationPhase::Ready
        && provider.location == SpeechProviderLocation::Cloud
    {
        translate(locale, "cloudReady", &[])
    } else {
        translate(
            locale,
            preparation_key(state.phase),
            &[("name", provider.name.as_str())],
        )
    }
}

/// Download failure details. The detailed diagnostic suppresses the generic
/// failure message, exactly as the React component does.
pub fn preparation_failure_lines(
    message: Option<&str>,
    download: Option<&SpeechDownloadFailure>,
    locale: VoiceLocale,
) -> Vec<String> {
    match download {
        None => vec![translate(
            locale,
            "preparationFailed",
            &[("message", message.unwrap_or(""))],
        )],
        Some(failure) => {
            let reason = failure.reason.key();
            let mut lines = vec![
                translate(
                    locale,
                    &format!("download.{reason}"),
                    &[
                        ("resource", failure.resource.as_str()),
                        (
                            "status",
                            &failure.status.map_or_else(
                                || "undefined".to_owned(),
                                |status| status.to_string(),
                            ),
                        ),
                    ],
                ),
                translate(locale, &format!("downloadAdvice.{reason}"), &[]),
                translate(
                    locale,
                    "downloadSource",
                    &[("source", failure.source.as_str())],
                ),
            ];
            if let Some(code) = &failure.code {
                lines.push(translate(locale, "downloadCode", &[("code", code)]));
            }
            lines
        }
    }
}

/// Resolve the explicit source choice. One Host source is fixed and therefore
/// submitted as the manual choice; multiple sources start at automatic.
pub fn selected_download_source<'a>(sources: &'a [String], chosen: &str) -> Option<&'a str> {
    if sources.iter().any(|source| source == chosen) {
        Some(
            sources
                .iter()
                .find(|source| *source == chosen)
                .map(String::as_str)
                .unwrap(),
        )
    } else if sources.len() == 1 {
        sources.first().map(String::as_str)
    } else {
        None
    }
}

/// Display label for one download origin; unknown origins stay verbatim.
pub fn download_source_label(source: &str, locale: VoiceLocale) -> String {
    match source {
        "https://huggingface.co" => translate(locale, "sourceHuggingFace", &[]),
        "https://hf-mirror.com" => translate(locale, "sourceMirror", &[]),
        _ => source.to_owned(),
    }
}

/// Format a byte estimate with JavaScript `String(number)` semantics for the
/// decimal GB values used by setup estimates.
pub fn decimal_gb(bytes: u64) -> String {
    let value = bytes as f64 / 1_000_000_000.0;
    // JavaScript `Number.prototype.toString` uses ordinary decimal notation in
    // [1e-6, 1e21) and scientific notation outside that interval.
    if value != 0.0 && !(1e-6..1e21).contains(&value) {
        let scientific = format!("{value:e}");
        if let Some((mantissa, exponent)) = scientific.split_once('e') {
            if !exponent.starts_with('-') {
                return format!("{mantissa}e+{exponent}");
            }
        }
        return scientific;
    }
    format!("{value}")
}

/// The three setup-estimate rows in the unprepared host-local card.
pub fn setup_estimate_lines(
    provider: &SpeechProviderView,
    locale: VoiceLocale,
) -> Option<Vec<(String, String)>> {
    let estimate = provider.setup_estimate.as_ref()?;
    (provider.location == SpeechProviderLocation::HostLocal
        && provider.preparation.phase == SpeechPreparationPhase::Unprepared)
        .then(|| {
            vec![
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
            ]
        })
}

/// Recognition language names: known BCP-ish hints are localized, unknown Host
/// capabilities remain verbatim.
pub fn language_name(language: &str, locale: VoiceLocale) -> String {
    match language {
        "auto" | "zh" | "en" | "yue" | "ja" | "es" | "fr" | "de" | "ru" | "pt" | "ko" => {
            translate(locale, language, &[])
        }
        _ => language.to_owned(),
    }
}

/// Whether a prepare button is offered for this phase.
pub const fn can_prepare(phase: SpeechPreparationPhase) -> bool {
    matches!(
        phase,
        SpeechPreparationPhase::Unprepared
            | SpeechPreparationPhase::Cancelled
            | SpeechPreparationPhase::Failed
    )
}

/// Whether cancellation is offered. Waking is an automatic recognizer transition
/// and intentionally has no explicit preparation cancellation control.
pub fn can_cancel_preparation(state: &SpeechPreparationState) -> bool {
    preparation_tone(state) == PreparationTone::Ongoing
        && state.phase != SpeechPreparationPhase::Waking
}

/// Prepare/cancel command selected by the card controls.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PreparationCommand {
    Prepare { download_source: Option<String> },
    Cancel,
}

/// Local interaction state retained across Host readiness updates.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PreparationInteraction {
    pub expanded: bool,
    pub chosen_source: String,
    pub submitting: bool,
    pub error: Option<String>,
}

impl PreparationInteraction {
    pub fn selected_source<'a>(&self, sources: &'a [String]) -> Option<&'a str> {
        selected_download_source(sources, &self.chosen_source)
    }
    pub fn prepare_command(&self, sources: &[String]) -> PreparationCommand {
        PreparationCommand::Prepare {
            download_source: self.selected_source(sources).map(str::to_owned),
        }
    }
    pub fn begin(&mut self) {
        self.error = None;
        self.submitting = true;
    }
    pub fn succeed(&mut self) {
        self.submitting = false;
    }
    pub fn fail(&mut self, message: impl Into<String>) {
        self.submitting = false;
        self.error = Some(message.into());
    }
}

/// Map a Host step status to the step-dot visual state.
pub const fn step_tone(status: SpeechPreparationStepStatus) -> PreparationTone {
    match status {
        SpeechPreparationStepStatus::Complete => PreparationTone::Done,
        SpeechPreparationStepStatus::Running => PreparationTone::Ongoing,
        SpeechPreparationStepStatus::Failed => PreparationTone::Error,
        _ => PreparationTone::Idle,
    }
}

/// Per-provider preparation card interaction owner. Provider cards are keyed
/// by Host provider id, so expansion, manual source choice, pending command and
/// inline failure each survive readiness refreshes exactly like React state on
/// keyed components.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VoicePreparationController {
    interactions: std::collections::BTreeMap<String, PreparationInteraction>,
}

impl VoicePreparationController {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn interactions(&self) -> &std::collections::BTreeMap<String, PreparationInteraction> {
        &self.interactions
    }
    pub fn interaction(&self, provider_id: &str) -> PreparationInteraction {
        self.interactions
            .get(provider_id)
            .cloned()
            .unwrap_or_default()
    }
    fn interaction_mut(&mut self, provider_id: &str) -> &mut PreparationInteraction {
        self.interactions.entry(provider_id.to_owned()).or_default()
    }

    /// Disclosure row toggle. The chevron exists only when Host steps exist,
    /// but this reducer is deliberately independent of presentation filtering.
    pub fn toggle_expanded(&mut self, provider_id: &str) -> bool {
        let interaction = self.interaction_mut(provider_id);
        interaction.expanded = !interaction.expanded;
        interaction.expanded
    }

    /// Persist a manual source choice locally. The Host catalog remains the
    /// authority and may later withdraw the choice; resolution happens in
    /// `selected_download_source` at command/presentation time.
    pub fn choose_source(&mut self, provider_id: &str, source: impl Into<String>) {
        self.interaction_mut(provider_id).chosen_source = source.into();
    }

    /// Begin prepare and return the exact command, including the fixed/manual
    /// download source when one is selected.
    pub fn begin_prepare(&mut self, provider_id: &str, sources: &[String]) -> PreparationCommand {
        let interaction = self.interaction_mut(provider_id);
        interaction.begin();
        interaction.prepare_command(sources)
    }

    /// Begin cancel. Cancellation has no additional options.
    pub fn begin_cancel(&mut self, provider_id: &str) -> PreparationCommand {
        self.interaction_mut(provider_id).begin();
        PreparationCommand::Cancel
    }

    /// Command completion clears only the pending bit; the next command clears
    /// any prior inline error, matching the oracle's `run` helper.
    pub fn command_succeeded(&mut self, provider_id: &str) {
        self.interaction_mut(provider_id).succeed();
    }
    pub fn command_failed(&mut self, provider_id: &str, message: impl Into<String>) {
        self.interaction_mut(provider_id).fail(message);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u077a::types::{
        SpeechDownloadFailureReason, SpeechPreparationStep, SpeechPreparationStepKind,
        SpeechProviderId, SpeechSelection,
    };

    #[test]
    fn byte_progress_matches_oracle_copy() {
        let state = SpeechPreparationState::downloading("model.pt", 638_000_000, Some(936_000_000));
        assert_eq!(
            byte_text(&state, VoiceLocale::Zh),
            "下载：638.0 / 936.0 MB，68%"
        );
        let unknown = SpeechPreparationState::downloading("model.pt", 638_000_000, None);
        assert_eq!(byte_text(&unknown, VoiceLocale::Zh), "已下载 638.0 MB");
    }

    #[test]
    fn active_step_uses_its_started_time() {
        let mut state = SpeechPreparationState::timed(SpeechPreparationPhase::Checking, 0);
        state.steps = Some(vec![
            SpeechPreparationStep {
                kind: SpeechPreparationStepKind::Verify,
                status: SpeechPreparationStepStatus::Running,
                started_at: Some(0),
            },
            SpeechPreparationStep {
                kind: SpeechPreparationStepKind::Load,
                status: SpeechPreparationStepStatus::Pending,
                started_at: None,
            },
        ]);
        assert_eq!(
            preparation_metric(&state, 5_000, VoiceLocale::Zh),
            "已等待 5 秒"
        );
    }

    #[test]
    fn download_failure_uses_structured_details() {
        let failure = SpeechDownloadFailure {
            resource: "model.int8.onnx".into(),
            source: "https://mirror.example".into(),
            reason: SpeechDownloadFailureReason::Dns,
            code: Some("ENOTFOUND".into()),
            status: None,
        };
        let lines =
            preparation_failure_lines(Some("fetch failed"), Some(&failure), VoiceLocale::Zh);
        assert!(lines[0].contains("无法解析下载地址"));
        assert!(
            lines
                .iter()
                .any(|line| line.contains("https://mirror.example"))
        );
        assert!(lines.iter().any(|line| line.contains("ENOTFOUND")));
        assert!(!lines.join("\n").contains("fetch failed"));
    }

    #[test]
    fn fixed_private_source_is_manual_and_multiple_sources_start_auto() {
        let one = vec!["https://private.example".to_string()];
        assert_eq!(
            selected_download_source(&one, ""),
            Some("https://private.example")
        );
        let two = vec![
            "https://huggingface.co".to_string(),
            "https://hf-mirror.com".to_string(),
        ];
        assert_eq!(selected_download_source(&two, ""), None);
        assert_eq!(
            selected_download_source(&two, "https://hf-mirror.com"),
            Some("https://hf-mirror.com")
        );
    }

    #[test]
    fn decimal_gb_uses_javascript_number_formatting() {
        assert_eq!(decimal_gb(5_000_000_000), "5");
        assert_eq!(decimal_gb(2_500_000_000), "2.5");
        assert_eq!(decimal_gb(1_000_000), "0.001");
        assert_eq!(decimal_gb(1), "1e-9");
    }

    #[test]
    fn controller_keyed_interactions_survive_readiness_refreshes() {
        let mut controller = VoicePreparationController::new();
        assert!(controller.toggle_expanded("local"));
        controller.choose_source("local", "https://hf-mirror.com");
        let sources = vec![
            "https://huggingface.co".to_string(),
            "https://hf-mirror.com".to_string(),
        ];
        assert_eq!(
            controller.begin_prepare("local", &sources),
            PreparationCommand::Prepare {
                download_source: Some("https://hf-mirror.com".into())
            }
        );
        assert!(controller.interaction("local").submitting);
        controller.command_failed("local", "offline");
        assert_eq!(
            controller.interaction("local").error.as_deref(),
            Some("offline")
        );
        controller.begin_cancel("local");
        assert_eq!(controller.interaction("local").error, None);
        controller.command_succeeded("local");
        assert!(!controller.interaction("local").submitting);
        assert!(controller.interaction("local").expanded);
        assert_eq!(
            controller.interaction("other"),
            PreparationInteraction::default()
        );
    }

    #[test]
    fn selection_serializes_camel_case() {
        let selection = SpeechSelection {
            provider_id: SpeechProviderId::from("local"),
            language: "auto".into(),
        };
        let json = dsh_prelude::serde_json::to_value(selection).unwrap();
        assert_eq!(json["providerId"], "local");
    }
}
