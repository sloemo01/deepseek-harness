//! Localized labels for the native page, dialogs and toasts.

use super::{
    locales::message,
    protocol::{ErrorCode, IncompatiblePlugin, LocalizedText, Metadata, RestartReason},
    state::{BackgroundOutcome, FailedAction, Notice, NoticeKind, PackageRow, PackageView},
};
use dsh_ui_prelude::gpui::http_client::Url;

/// Translate function supplied by the locale seat.
pub type Translate<'a> = dyn Fn(&str, &[(&str, &str)]) -> String + 'a;

/// Lookup the original plugin-manager dictionary for the selected language.
pub fn translate(language: &str, key: &str, values: &[(&str, &str)]) -> String {
    message(language, key, values)
}

pub(super) fn js_whitespace(c: char) -> bool {
    matches!(c, '\u{0009}'..='\u{000D}' | '\u{0020}' | '\u{00A0}' | '\u{1680}' |
        '\u{2000}'..='\u{200A}' | '\u{2028}' | '\u{2029}' | '\u{202F}' | '\u{205F}' | '\u{3000}' | '\u{FEFF}')
}

pub(super) fn js_trim(value: &str) -> &str {
    value.trim_matches(js_whitespace)
}

/// Short technical name used for ordering, not the localized card title.
pub fn short_name(name: &str) -> &str {
    let unscoped = if name.starts_with('@') {
        name.split_once('/').map_or(name, |(_, tail)| tail)
    } else {
        name
    };
    unscoped.strip_prefix("dsh-").map_or(unscoped, |tail| {
        tail.strip_prefix("host-")
            .or_else(|| tail.strip_prefix("client-"))
            .unwrap_or(tail)
    })
}

const NPM_HOST: &str = "registry.npmjs.org";

/// Label and actual host separately; malformed remembered choices are displayed verbatim.
pub fn registry_text(
    registry: Option<&str>,
    resolved: Option<&str>,
    t: &Translate<'_>,
) -> (String, String) {
    let Some(raw) = registry.or(resolved) else {
        return (t("registryDefault", &[]), NPM_HOST.into());
    };
    let host = match Url::parse(raw) {
        Ok(url) => {
            let host = url.host_str().unwrap_or_default();
            url.port()
                .map_or_else(|| host.to_owned(), |port| format!("{host}:{port}"))
        }
        Err(_) => raw.to_owned(),
    };
    let label = match host.as_str() {
        NPM_HOST => t("registryOfficial", &[]),
        "registry.npmmirror.com" => t("registryNpmmirror", &[]),
        _ => host.clone(),
    };
    (label, host)
}

pub const EXPERIMENTAL_BUNDLES: &[&str] = &[
    "@deepseek-ai/dsh-cua-bundle",
    "@deepseek-ai/dsh-cua-mcp",
    "@deepseek-ai/dsh-timeline",
    "@deepseek-ai/dsh-experimental-terminal-bundle",
    "@deepseek-ai/dsh-experimental-voice-input-bundle",
    "@deepseek-ai/dsh-experimental-auto-review",
    "@deepseek-ai/dsh-experimental-inspector-profile",
    "@deepseek-ai/dsh-experimental-forge-bundle",
    "@deepseek-ai/dsh-experimental-tool-worktree",
    "@deepseek-ai/dsh-experimental-cot-translation-bundle",
    "@deepseek-ai/dsh-experimental-session-search",
    "@deepseek-ai/dsh-experimental-session-titles-bundle",
    "@deepseek-ai/dsh-experimental-badge-skill-bundle",
    "@deepseek-ai/dsh-experimental-ralph-bundle",
    "@deepseek-ai/dsh-experimental-plugin-market-bundle",
    "@deepseek-ai/dsh-experimental-liveshare",
    "@deepseek-ai/dsh-deepseek-chat-import",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DisplayText {
    pub title: String,
    pub description: Option<String>,
}

fn display_text(
    fallback: &str,
    metadata: Option<&Metadata>,
    resolve: impl Fn(&LocalizedText) -> String,
) -> DisplayText {
    DisplayText {
        title: metadata
            .and_then(|meta| meta.title.as_ref())
            .map_or_else(|| fallback.into(), &resolve),
        description: metadata
            .and_then(|meta| meta.description.as_ref())
            .map(resolve)
            .filter(|value| !value.is_empty()),
    }
}

/// Resolve metadata with the application's locale chain and independently mark experimental bundles.
pub fn package_text(
    package: &PackageView,
    resolve: impl Fn(&LocalizedText) -> String,
) -> (DisplayText, bool) {
    (
        display_text(&package.name, package.meta.as_ref(), resolve),
        EXPERIMENTAL_BUNDLES.contains(&package.name.as_str()),
    )
}

/// Resolve row metadata with its full module specifier as the final title fallback.
pub fn row_text(row: &PackageRow, resolve: impl Fn(&LocalizedText) -> String) -> DisplayText {
    display_text(
        &row.declared.module_name,
        row.declared.meta.as_ref(),
        resolve,
    )
}

/// Render a refusal, preserving diagnostics only where the Host's operation-error calls for them.
pub fn management_text(
    code: ErrorCode,
    diagnostic: Option<&str>,
    incompatible: &[IncompatiblePlugin],
    installing: bool,
    t: &Translate<'_>,
) -> String {
    let key = match code {
        ErrorCode::ManagementRequired => "reasonManagementRequired",
        ErrorCode::Unaddressable => "reasonUnaddressable",
        ErrorCode::UnknownPlugin => "reasonUnknownPlugin",
        ErrorCode::InvalidSpec => "reasonInvalidSpec",
        ErrorCode::AlreadyInstalled => "reasonAlreadyInstalled",
        ErrorCode::AmbiguousInstall => "reasonAmbiguousInstall",
        ErrorCode::NotBundle => "reasonNotBundle",
        ErrorCode::NotRemovable => "reasonNotRemovable",
        ErrorCode::StopProfile => "reasonStopProfile",
        ErrorCode::BundleInUse => "reasonBundleInUse",
        ErrorCode::StaleApproval => "reasonStaleApproval",
        ErrorCode::UnsupportedPlatform => "reasonUnsupportedPlatform",
        ErrorCode::UnexpectedPackage => "reasonUnexpectedPackage",
        ErrorCode::OperationError => {
            return diagnostic
                .filter(|s| !s.is_empty())
                .map_or_else(|| t("reasonOperationError", &[]), str::to_owned);
        }
        ErrorCode::IncompatibleVersion => {
            let mut sentences = Vec::new();
            if incompatible.is_empty() {
                sentences.push(t("reasonIncompatibleVersionUnnamed", &[]));
            }
            for item in incompatible {
                let name = format!("{}@{}", item.name, item.version);
                let requirements = item
                    .requirements
                    .iter()
                    .map(|(name, range)| format!("{name} {range}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                sentences.push(t(
                    "reasonIncompatibleVersion",
                    &[
                        ("plugin", &name),
                        ("runtime", &item.runtime_version),
                        ("requirements", &requirements),
                    ],
                ));
            }
            sentences.push(t(
                if installing {
                    "reasonIncompatibleInstall"
                } else {
                    "reasonIncompatibleInstalled"
                },
                &[],
            ));
            return sentences.join(&t("sentenceSeparator", &[]));
        }
    };
    t(key, &[])
}

/// Render either restart prompt; missing reasons do not leave a trailing space.
pub fn restart_text(key: &str, reason: Option<RestartReason>, t: &Translate<'_>) -> String {
    let name = reason
        .map(|reason| {
            t(
                match reason {
                    RestartReason::NoHmr => "restartReasonNoHmr",
                    RestartReason::PackageMoved => "restartReasonPackageMoved",
                    RestartReason::HostModule => "restartReasonHostModule",
                    RestartReason::UnmanagedPlugin => "restartReasonUnmanagedPlugin",
                    RestartReason::ModuleComparison => "restartReasonModuleComparison",
                },
                &[],
            )
        })
        .unwrap_or_default();
    t(key, &[("reason", &name)])
        .trim_end_matches(js_whitespace)
        .to_owned()
}

/// Produce the exact localized toast sentence for an action's outcome.
pub fn notice_text(notice: &Notice, t: &Translate<'_>) -> String {
    match &notice.kind {
        NoticeKind::Restart { reason, .. } => restart_text("restartNotice", *reason, t),
        NoticeKind::Overridden { package } => t("overriddenNotice", &[("name", package)]),
        NoticeKind::Cancelled => t("installCancelled", &[]),
        NoticeKind::RefreshFailed => t("refreshError", &[]),
        NoticeKind::Install(outcome) => t(
            match outcome {
                BackgroundOutcome::Done => "installBackgroundDone",
                BackgroundOutcome::Failed => "installBackgroundFailed",
                BackgroundOutcome::Unconfirmed => "installBackgroundUnconfirmed",
                BackgroundOutcome::Applying => "installBackgroundApplying",
                BackgroundOutcome::Unknown => "installBackgroundUnknown",
            },
            &[],
        ),
        NoticeKind::Failed {
            action,
            reason,
            code,
            incompatible,
            ..
        } => {
            let mut reason = code.map_or_else(
                || reason.clone(),
                |code| management_text(code, Some(reason), incompatible, false, t),
            );
            if reason.is_empty() {
                reason = t("reasonOperationError", &[]);
            }
            t(
                match action {
                    FailedAction::Enable => "failedEnable",
                    FailedAction::Disable => "failedDisable",
                    FailedAction::Uninstall => "failedUninstall",
                    FailedAction::RowEnable => "failedRowEnable",
                    FailedAction::RowDisable => "failedRowDisable",
                },
                &[("reason", &reason)],
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_labels_report_the_registry_pnpm_actually_names() {
        let t = |key: &str, _: &[(&str, &str)]| key.to_owned();
        assert_eq!(
            registry_text(None, None, &t),
            ("registryDefault".into(), NPM_HOST.into())
        );
        assert_eq!(
            registry_text(None, Some("https://REGISTRY.NPMJS.ORG:443"), &t),
            ("registryOfficial".into(), NPM_HOST.into())
        );
        assert_eq!(
            registry_text(Some("https://private.example:8443/a"), None, &t),
            ("private.example:8443".into(), "private.example:8443".into())
        );
    }

    #[test]
    fn localization_keeps_separator_and_host_diagnostic() {
        let t = |key: &str, args: &[(&str, &str)]| translate("zh", key, args);
        assert_eq!(translate("fr", "sentenceSeparator", &[]), "  ");
        assert_eq!(translate("zh", "sentenceSeparator", &[]), "");
        assert_eq!(
            management_text(
                ErrorCode::OperationError,
                Some("pnpm stderr"),
                &[],
                false,
                &t
            ),
            "pnpm stderr"
        );
        let text = management_text(ErrorCode::IncompatibleVersion, None, &[], true, &t);
        assert_eq!(
            text,
            format!(
                "{}{}",
                t("reasonIncompatibleVersionUnnamed", &[]),
                t("reasonIncompatibleInstall", &[])
            )
        );
    }
}
