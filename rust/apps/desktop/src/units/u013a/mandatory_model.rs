//! Text-only mandatory-policy rendering and interaction semantics.
//!
//! This is the platform-neutral oracle for the former renderer document. Every
//! privileged action remains shell-owned; this module only chooses exact copy,
//! visibility, busy state, and action labels.

use dsh_prelude::serde::{Deserialize, Serialize};

use crate::units::u012d::{
    DesktopUpdateOperation, DesktopUpdatePhase, DesktopUpdatePreparationFailureKind,
    DesktopUpdateState,
};

/// Locale copy consumed by `renderer/mandatory-update.js`.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default, crate = "dsh_prelude::serde")]
pub struct MandatoryUpdateMessages {
    pub mandatory_title: String,
    pub mandatory_continue: String,
    pub mandatory_detail: String,
    pub mandatory_ready: String,
    pub mandatory_deferred: String,
    pub mandatory_ready_detail: String,
    pub mandatory_version: String,
    pub mandatory_checking: String,
    pub mandatory_inspecting: String,
    pub mandatory_stopping: String,
    pub mandatory_restarting: String,
    pub mandatory_download_failed: String,
    pub mandatory_install_failed: String,
    pub mandatory_unavailable: String,
    pub mandatory_no_release: String,
    pub mandatory_refresh: String,
    pub mandatory_reopen: String,
    pub mandatory_page: String,
    pub mandatory_page_failed: String,
    pub mandatory_open_help: String,
    pub mandatory_copied: String,
    pub mandatory_copy: String,
    pub mandatory_copy_failed: String,
    pub mandatory_address: String,
    pub mandatory_action_failed: String,
    pub update_retry: String,
    pub update_download: String,
    pub update_downloading: String,
    pub update_verifying: String,
    pub update_checking: String,
    pub update_active_tasks: String,
    pub update_active_tasks_detail: String,
    pub update_stop_tasks: String,
    pub install_and_restart: String,
    pub update_installing: String,
    pub update_later: String,
    pub update_configuration_details: String,
    pub update_configuration_read: String,
    pub update_technical_details: String,
    pub update_stop_failed: String,
    pub update_tasks_changed: String,
    pub update_tasks_unavailable: String,
    pub update_fullscreen_timeout: String,
    pub policy_login_required: String,
    pub policy_login: String,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default, crate = "dsh_prelude::serde")]
pub struct MandatoryUpdateLocale {
    pub id: String,
    pub messages: MandatoryUpdateMessages,
}

/// Policy decision published by the main shell.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", default, crate = "dsh_prelude::serde")]
pub struct MandatoryPolicyView {
    pub blocking: bool,
    pub checking: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<MandatoryPolicyError>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case", crate = "dsh_prelude::serde")]
pub enum MandatoryPolicyError {
    Unavailable,
    AuthenticationRequired,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct MandatoryConfirmationView {
    pub version: String,
    pub active: bool,
    pub revision: u64,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case", crate = "dsh_prelude::serde")]
pub enum MandatoryRestart {
    StoppingTasks,
    Preparing,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase", crate = "dsh_prelude::serde")]
pub enum MandatoryPageNavigation {
    Requested,
    Failed,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase", crate = "dsh_prelude::serde")]
pub enum MandatoryCopyNavigation {
    Copied,
    Failed,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct MandatoryNavigationView {
    pub page: MandatoryPageNavigation,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub copy: Option<MandatoryCopyNavigation>,
}

/// Combined view rendered as text by the shell-owned surface.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", crate = "dsh_prelude::serde")]
pub struct MandatoryUpdateView {
    pub locale: MandatoryUpdateLocale,
    pub policy: MandatoryPolicyView,
    pub update: DesktopUpdateState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub confirmation: Option<MandatoryConfirmationView>,
    pub deferred: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub restart: Option<MandatoryRestart>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub navigation: Option<MandatoryNavigationView>,
}

/// `{key}` replacement with unknown keys preserved exactly.
pub fn format_mandatory_message(message: &str, values: &[(&str, &str)]) -> String {
    let mut output = String::new();
    let mut rest = message;
    while let Some(start) = rest.find('{') {
        output.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        if let Some(end) = after.find('}') {
            let key = &after[..end];
            if key.contains('{') || key.contains('}') {
                output.push('{');
                rest = after;
                continue;
            }
            if let Some((_, value)) = values.iter().find(|(candidate, _)| *candidate == key) {
                output.push_str(value);
            } else {
                output.push('{');
                output.push_str(key);
                output.push('}');
            }
            rest = &after[end + 1..];
        } else {
            output.push_str(&rest[start..]);
            rest = "";
            break;
        }
    }
    output.push_str(rest);
    output
}

/// Exact semantic state of every element in the oracle render tree.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct MandatoryRenderModel {
    pub visible: bool,
    pub lang: String,
    pub document_title: String,
    pub title: String,
    pub detail: String,
    pub status: String,
    pub version: String,
    pub progress_hidden: bool,
    pub progress_value: i64,
    pub progress_aria_label: String,
    pub error: String,
    pub error_hidden: bool,
    pub technical_details: String,
    pub technical_details_hidden: bool,
    pub technical_details_open: bool,
    pub technical_details_label: String,
    pub update_hidden: bool,
    pub update_label: String,
    pub update_action: String,
    pub update_disabled: bool,
    pub later_label: String,
    pub later_hidden: bool,
    pub refresh_label: String,
    pub refresh_hidden: bool,
    pub refresh_disabled: bool,
    pub page_label: String,
    pub page_hidden: bool,
    pub actions_hidden: bool,
    pub fallback_hidden: bool,
    pub browser_message: String,
    pub copy_label: String,
    pub copy_message: String,
    pub manual_copy_hidden: bool,
    pub address_label: String,
    pub address: String,
    pub blur_update: bool,
}

/// Render one published view. `was_confirming`, `busy`, `local_error`, and the
/// previous technical disclosure are renderer-local state in the oracle.
pub fn render_mandatory_update(
    view: &MandatoryUpdateView,
    was_confirming: bool,
    busy: bool,
    local_error: Option<&str>,
    technical_was_open: bool,
    previous_technical_details: &str,
) -> MandatoryRenderModel {
    let mut model = MandatoryRenderModel {
        visible: view.policy.blocking,
        progress_hidden: true,
        error_hidden: true,
        technical_details_hidden: true,
        update_hidden: true,
        later_hidden: true,
        refresh_hidden: true,
        page_hidden: true,
        actions_hidden: true,
        fallback_hidden: true,
        manual_copy_hidden: true,
        ..Default::default()
    };
    if !view.policy.blocking {
        return model;
    }
    let messages = &view.locale.messages;
    let confirming = view.confirmation.is_some();
    let failed = view.update.phase == DesktopUpdatePhase::Error;
    let configuration_error =
        failed && view.update.failed_operation == Some(DesktopUpdateOperation::Configuration);
    let ready = view.update.phase == DesktopUpdatePhase::Ready
        || (failed && view.update.failed_operation == Some(DesktopUpdateOperation::Install));
    let downloadable = view.update.phase == DesktopUpdatePhase::Available
        || (failed && view.update.failed_operation == Some(DesktopUpdateOperation::Download));
    let authentication_required =
        view.policy.error == Some(MandatoryPolicyError::AuthenticationRequired);
    let fallback = failed || view.update.phase == DesktopUpdatePhase::Idle || view.error.is_some();
    let mut title = view
        .policy
        .title
        .clone()
        .unwrap_or_else(|| messages.mandatory_title.clone());
    let mut detail = view
        .policy
        .detail
        .clone()
        .unwrap_or_else(|| messages.mandatory_detail.clone());
    let mut primary = String::new();
    let mut action = String::new();
    let mut status = String::new();
    if downloadable {
        primary = if failed {
            messages.update_retry.clone()
        } else {
            messages.update_download.clone()
        };
        action = "download".into();
    }
    if ready {
        primary = if view.deferred {
            messages.mandatory_continue.clone()
        } else {
            messages.update_retry.clone()
        };
        action = "install".into();
    }
    if view.deferred {
        title = messages.mandatory_ready.clone();
        detail = messages.mandatory_deferred.clone();
    }
    if view.update.phase == DesktopUpdatePhase::Downloading {
        status = format_mandatory_message(
            &messages.update_downloading,
            &[(
                "percent",
                &view.update.percent.unwrap_or(0.0).floor().to_string(),
            )],
        );
    }
    if view.update.phase == DesktopUpdatePhase::Verifying {
        status = messages.update_verifying.clone();
    }
    if view.update.phase == DesktopUpdatePhase::Installing {
        status = messages.mandatory_inspecting.clone();
    }
    if view.update.phase == DesktopUpdatePhase::Checking
        || (view.policy.checking
            && matches!(
                view.update.phase,
                DesktopUpdatePhase::Idle | DesktopUpdatePhase::Error
            ))
    {
        status = messages.update_checking.clone();
    }
    if let Some(confirmation) = &view.confirmation {
        title = if confirmation.active {
            messages.update_active_tasks.clone()
        } else {
            messages.mandatory_ready.clone()
        };
        detail = if confirmation.active {
            messages.update_active_tasks_detail.clone()
        } else {
            messages.mandatory_ready_detail.clone()
        };
        primary = if confirmation.active {
            messages.update_stop_tasks.clone()
        } else {
            messages.install_and_restart.clone()
        };
        action = "install".into();
        status.clear();
    }
    if let Some(restart) = view.restart {
        title = messages.update_installing.clone();
        detail = match restart {
            MandatoryRestart::StoppingTasks => messages.mandatory_stopping.clone(),
            MandatoryRestart::Preparing => messages.mandatory_restarting.clone(),
        };
        status.clear();
        primary.clear();
        action.clear();
    }
    let preparation = view
        .update
        .preparation_failure
        .and_then(|failure| match failure {
            DesktopUpdatePreparationFailureKind::StopFailed => {
                Some(messages.update_stop_failed.clone())
            }
            DesktopUpdatePreparationFailureKind::TasksChanged => {
                Some(messages.update_tasks_changed.clone())
            }
            DesktopUpdatePreparationFailureKind::TasksUnavailable => {
                Some(messages.update_tasks_unavailable.clone())
            }
            DesktopUpdatePreparationFailureKind::FullscreenTimeout => {
                Some(messages.update_fullscreen_timeout.clone())
            }
        });
    let error = local_error
        .map(str::to_string)
        .or_else(|| view.error.clone())
        .or_else(|| {
            if configuration_error {
                Some(messages.update_configuration_read.clone())
            } else if authentication_required {
                Some(messages.policy_login_required.clone())
            } else if failed {
                match view.update.failed_operation {
                    Some(DesktopUpdateOperation::Download) => {
                        Some(messages.mandatory_download_failed.clone())
                    }
                    Some(DesktopUpdateOperation::Install) => {
                        preparation.or_else(|| Some(messages.mandatory_install_failed.clone()))
                    }
                    _ => Some(messages.mandatory_unavailable.clone()),
                }
            } else if view.update.phase == DesktopUpdatePhase::Idle && !view.policy.checking {
                Some(messages.mandatory_no_release.clone())
            } else {
                None
            }
        });
    let technical_details = if failed && !configuration_error {
        view.update
            .technical_details
            .clone()
            .or_else(|| view.update.message.clone())
            .unwrap_or_default()
    } else {
        String::new()
    };
    model.lang = view.locale.id.clone();
    model.document_title = messages.mandatory_title.clone();
    model.title = title;
    model.detail = detail;
    model.status = status.clone();
    model.version = view
        .update
        .version
        .as_ref()
        .map(|version| {
            format_mandatory_message(&messages.mandatory_version, &[("version", version)])
        })
        .unwrap_or_default();
    model.progress_hidden = view.update.phase != DesktopUpdatePhase::Downloading;
    model.progress_value = view.update.percent.unwrap_or(0.0).floor() as i64;
    model.progress_aria_label = status;
    model.error = error.clone().unwrap_or_default();
    model.error_hidden = error.is_none() || confirming;
    model.technical_details = technical_details.clone();
    model.technical_details_hidden = technical_details.is_empty() || confirming;
    model.technical_details_open =
        technical_was_open && previous_technical_details == technical_details;
    model.technical_details_label = messages.update_technical_details.clone();
    model.update_hidden = primary.is_empty();
    model.update_label = primary;
    model.update_action = action;
    model.update_disabled = busy && !confirming;
    model.later_label = messages.update_later.clone();
    model.later_hidden = !view
        .confirmation
        .as_ref()
        .is_some_and(|confirmation| confirmation.active);
    model.refresh_label = if configuration_error {
        messages.update_configuration_details.clone()
    } else if authentication_required {
        messages.policy_login.clone()
    } else {
        messages.mandatory_refresh.clone()
    };
    model.refresh_hidden = confirming
        || view.restart.is_some()
        || (!authentication_required && (!model.update_label.is_empty() || !fallback));
    model.refresh_disabled = busy || view.policy.checking;
    model.page_label = if view.navigation.is_some() {
        messages.mandatory_reopen.clone()
    } else {
        messages.mandatory_page.clone()
    };
    model.page_hidden = !fallback || confirming || view.policy.page.is_none();
    model.actions_hidden =
        model.update_hidden && model.refresh_hidden && model.page_hidden && model.later_hidden;
    model.fallback_hidden =
        view.navigation.is_none() || !fallback || confirming || view.policy.page.is_none();
    model.browser_message = match view.navigation.map(|navigation| navigation.page) {
        Some(MandatoryPageNavigation::Failed) => messages.mandatory_page_failed.clone(),
        _ => messages.mandatory_open_help.clone(),
    };
    model.copy_label = match view.navigation.and_then(|navigation| navigation.copy) {
        Some(MandatoryCopyNavigation::Copied) => messages.mandatory_copied.clone(),
        _ => messages.mandatory_copy.clone(),
    };
    model.copy_message = match view.navigation.and_then(|navigation| navigation.copy) {
        Some(MandatoryCopyNavigation::Failed) => messages.mandatory_copy_failed.clone(),
        _ => String::new(),
    };
    model.manual_copy_hidden = view.navigation.and_then(|navigation| navigation.copy)
        != Some(MandatoryCopyNavigation::Failed);
    model.address_label = messages.mandatory_address.clone();
    model.address = if view.navigation.and_then(|navigation| navigation.copy)
        == Some(MandatoryCopyNavigation::Failed)
    {
        view.policy.page.clone().unwrap_or_default()
    } else {
        String::new()
    };
    model.blur_update = confirming && !was_confirming;
    model
}

/// Actions exposed by the narrow mandatory-update bridge.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "lowercase", crate = "dsh_prelude::serde")]
pub enum MandatoryUpdateAction {
    Refresh,
    Download,
    Install,
    Later,
    Page,
    Copy,
}

impl MandatoryUpdateAction {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Refresh => "refresh",
            Self::Download => "download",
            Self::Install => "install",
            Self::Later => "later",
            Self::Page => "page",
            Self::Copy => "copy",
        }
    }
}

/// Renderer-local busy/error behavior around shell actions.
#[derive(Default)]
pub struct MandatoryUpdateInteraction {
    pub busy: bool,
    pub local_action_failed: bool,
}

impl MandatoryUpdateInteraction {
    /// Returns whether the action may start. Navigation actions do not busy; install/later
    /// are allowed during an active installation confirmation even if another action is busy.
    pub fn begin(&mut self, action: MandatoryUpdateAction, confirming: bool) -> bool {
        let navigation = matches!(
            action,
            MandatoryUpdateAction::Page | MandatoryUpdateAction::Copy
        );
        let confirmation = confirming
            && matches!(
                action,
                MandatoryUpdateAction::Install | MandatoryUpdateAction::Later
            );
        if self.busy && !navigation && !confirmation {
            return false;
        }
        if !navigation {
            self.busy = true;
        }
        self.local_action_failed = false;
        true
    }

    pub fn finish(&mut self, action: MandatoryUpdateAction, ok: bool) {
        if !matches!(
            action,
            MandatoryUpdateAction::Page | MandatoryUpdateAction::Copy
        ) {
            self.busy = false;
        }
        self.local_action_failed = !ok;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn messages() -> MandatoryUpdateMessages {
        MandatoryUpdateMessages {
            mandatory_title: "title".into(),
            mandatory_continue: "continue".into(),
            mandatory_detail: "detail".into(),
            mandatory_ready: "ready".into(),
            mandatory_deferred: "deferred".into(),
            mandatory_ready_detail: "ready detail".into(),
            mandatory_version: "Version {version}".into(),
            mandatory_inspecting: "inspecting".into(),
            mandatory_stopping: "stopping".into(),
            mandatory_restarting: "restarting".into(),
            mandatory_download_failed: "download failed".into(),
            mandatory_install_failed: "install failed".into(),
            mandatory_unavailable: "unavailable".into(),
            mandatory_no_release: "no release".into(),
            mandatory_refresh: "refresh".into(),
            mandatory_reopen: "reopen".into(),
            mandatory_page: "page".into(),
            mandatory_page_failed: "page failed".into(),
            mandatory_open_help: "open help".into(),
            mandatory_copied: "copied".into(),
            mandatory_copy: "copy".into(),
            mandatory_copy_failed: "copy failed".into(),
            mandatory_address: "address".into(),
            mandatory_action_failed: "action failed".into(),
            update_retry: "retry".into(),
            update_download: "download".into(),
            update_downloading: "{percent}%".into(),
            update_verifying: "verifying".into(),
            update_checking: "checking".into(),
            update_active_tasks: "active".into(),
            update_active_tasks_detail: "active detail".into(),
            update_stop_tasks: "stop".into(),
            install_and_restart: "install".into(),
            update_installing: "installing".into(),
            update_later: "later".into(),
            update_configuration_details: "config details".into(),
            update_configuration_read: "config read".into(),
            update_technical_details: "technical".into(),
            update_stop_failed: "stop failed".into(),
            update_tasks_changed: "tasks changed".into(),
            update_tasks_unavailable: "tasks unavailable".into(),
            update_fullscreen_timeout: "fullscreen".into(),
            policy_login_required: "login required".into(),
            policy_login: "login".into(),
            mandatory_checking: String::new(),
        }
    }

    fn view(update: DesktopUpdateState) -> MandatoryUpdateView {
        MandatoryUpdateView {
            locale: MandatoryUpdateLocale {
                id: "en_US".into(),
                messages: messages(),
            },
            policy: MandatoryPolicyView {
                blocking: true,
                checking: false,
                title: None,
                detail: None,
                page: Some("https://help.example/".into()),
                error: None,
            },
            update,
            error: None,
            confirmation: None,
            deferred: false,
            restart: None,
            navigation: None,
        }
    }

    #[test]
    fn available_update_projects_exact_labels_and_progress_fallback() {
        let model = render_mandatory_update(
            &view(DesktopUpdateState {
                phase: DesktopUpdatePhase::Available,
                version: Some("1.2.3".into()),
                ..Default::default()
            }),
            false,
            false,
            None,
            false,
            "",
        );
        assert_eq!(model.update_label, "download");
        assert_eq!(model.update_action, "download");
        assert!(!model.page_hidden);
        assert_eq!(model.version, "Version 1.2.3");
        assert_eq!(
            format_mandatory_message("x {missing} {percent}", &[("percent", "4")]),
            "x {missing} 4"
        );
    }

    #[test]
    fn confirmation_overrides_progress_and_hides_error() {
        let mut input = view(DesktopUpdateState {
            phase: DesktopUpdatePhase::Error,
            failed_operation: Some(DesktopUpdateOperation::Install),
            message: Some("raw".into()),
            ..Default::default()
        });
        input.confirmation = Some(MandatoryConfirmationView {
            version: "1".into(),
            active: true,
            revision: 2,
        });
        let model = render_mandatory_update(&input, false, true, None, false, "");
        assert_eq!(model.title, "active");
        assert_eq!(model.update_label, "stop");
        assert!(!model.update_disabled);
        assert!(!model.later_hidden);
        assert!(model.error_hidden);
        assert!(model.technical_details_hidden);
        assert!(model.blur_update);
    }
}
