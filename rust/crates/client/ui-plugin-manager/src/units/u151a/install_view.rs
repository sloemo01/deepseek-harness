//! Native rendering of the install wizard's states and dialogs.

use dsh_ui_prelude::{
    ActiveTheme,
    composer::ComposerInput,
    div,
    gpui::{AnyElement, App, Entity, FontWeight, Hsla, SharedString, prelude::*},
    metrics::radius,
    px,
};

use crate::units::u153b::{
    effects::Action as ManagerAction,
    offered_registries,
    state::{InstallPhase, InstallRun, InstallState, RegistryChoice},
};

use super::{
    page_model::{
        failure_text, input_problem_sentence, install_attempt_line, install_screen_facts,
        subject_lines,
    },
    page_view::{Dispatch, PageGesture, button, modal_shell, text, tr, tr0},
    style,
};

fn subject_card(
    install: &InstallState,
    locale: dsh_ui_prelude::Locale,
    cx: &App,
) -> Option<AnyElement> {
    let t = |key: &str, params: &[(&str, &str)]| tr(locale, key, params);
    let lines = subject_lines(install, &t)?;
    let p = cx.theme().palette;
    let mut card = div()
        .flex()
        .flex_col()
        .min_w_0()
        .gap(px(4.0))
        .p(px(12.0))
        .rounded(px(radius::MD))
        .bg(p.alias_bg_layer_2)
        .child(
            div()
                .text_size(px(14.0))
                .line_height(px(20.0))
                .font_weight(FontWeight::SEMIBOLD)
                .child(lines.title),
        );
    if let Some(description) = lines.description {
        card = card.child(text(description, 13.0, 20.0, p.alias_label_secondary));
    }
    if let Some(version) = lines.version {
        card = card.child(text(
            tr(locale, "installVersion", &[("version", &version)]),
            12.0,
            18.0,
            p.alias_label_tertiary,
        ));
    }
    if lines.show_spec {
        card = card.child(text(lines.spec, 12.0, 18.0, p.alias_label_tertiary));
    }
    Some(card.into_any_element())
}

fn terminal(
    run: &InstallRun,
    index: usize,
    total: usize,
    locale: dsh_ui_prelude::Locale,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    let lines: Vec<&str> = run.output.lines().collect();
    let omitted = lines.len().saturating_sub(12);
    let visible: Vec<String> = if lines.len() <= 12 {
        lines.iter().map(|line| (*line).to_owned()).collect()
    } else {
        let mut shown = lines[..6]
            .iter()
            .map(|line| (*line).to_owned())
            .collect::<Vec<_>>();
        shown.push(tr(locale, "terminalCollapse", &[]));
        shown.extend(
            lines[lines.len() - 6..]
                .iter()
                .map(|line| (*line).to_owned()),
        );
        shown
    };
    let status = if run.exit_code.is_none() {
        tr0(locale, "terminalRunning")
    } else {
        match run.exit_code.flatten() {
            Some(0) => tr0(locale, "terminalDone"),
            Some(code) => tr(locale, "terminalExitCode", &[("code", &code.to_string())]),
            None => tr0(locale, "terminalNoExitCode"),
        }
    };
    div()
        .flex()
        .flex_col()
        .min_w_0()
        .rounded(px(radius::SM))
        .bg(p.alias_bg_module_platform)
        .border(px(0.5))
        .border_color(p.alias_border_l2)
        .child(
            div()
                .flex()
                .justify_between()
                .px(px(10.0))
                .py(px(6.0))
                .text_size(px(11.0))
                .text_color(p.alias_label_tertiary)
                .child(format!("{} {index}/{total}", run.command))
                .child(status),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .px(px(10.0))
                .py(px(8.0))
                .font_family("monospace")
                .text_size(px(11.5))
                .line_height(px(17.0))
                .text_color(p.alias_label_secondary)
                .children(visible.into_iter().map(|line| div().min_w_0().child(line)))
                .when(omitted > 0, |el| el),
        )
        .into_any_element()
}

fn guide_example(
    key: &'static str,
    title_key: &'static str,
    example_key: &'static str,
    hint_key: &'static str,
    locale: dsh_ui_prelude::Locale,
    checking: bool,
    dispatch: Dispatch,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    let example = tr0(locale, example_key);
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .py(px(8.0))
        .child(
            div()
                .flex()
                .flex_col()
                .min_w_0()
                .gap(px(3.0))
                .child(text(
                    tr0(locale, title_key),
                    12.5,
                    18.0,
                    p.alias_label_primary,
                ))
                .child(text(
                    tr0(locale, hint_key),
                    12.0,
                    17.0,
                    p.alias_label_tertiary,
                ))
                .child(
                    div()
                        .font_family("monospace")
                        .text_size(px(12.0))
                        .text_color(p.alias_label_secondary)
                        .child(example.clone()),
                ),
        )
        .child(button(
            SharedString::from(format!("install-guide-{key}")),
            tr0(locale, "installGuideFill"),
            false,
            !checking,
            PageGesture::Manager(ManagerAction::EditInstall(example)),
            dispatch,
            cx,
        ))
        .into_any_element()
}

/// Render the complete install wizard for its current phase.
pub fn install_dialog(
    install: &InstallState,
    locale: dsh_ui_prelude::Locale,
    guide_open: bool,
    spec_editor: Option<Entity<ComposerInput>>,
    registry_editor: Option<Entity<ComposerInput>>,
    dispatch: Dispatch,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    let facts = install_screen_facts(install);
    let spec_screen = matches!(install.phase, InstallPhase::Idle | InstallPhase::Checking);
    let checking = install.phase == InstallPhase::Checking;
    let heading = tr0(locale, &facts.heading_key);
    let close_label = tr0(
        locale,
        if facts.cancellable {
            "installCloseCancels"
        } else {
            "close"
        },
    );
    let mut body = div()
        .flex()
        .flex_col()
        .min_w_0()
        .gap(px(style::install::BODY_GAP));
    let mut footer = div().flex().items_center().justify_end().gap(px(8.0));

    if spec_screen {
        let input_color: Hsla = if install.spec.is_empty() {
            p.alias_label_tertiary.into()
        } else {
            p.alias_label_primary.into()
        };
        body = body
            .child(text(
                tr0(locale, "installDescription"),
                13.0,
                20.0,
                p.alias_label_secondary,
            ))
            .child(
                div()
                    .h(px(style::install::INPUT_HEIGHT))
                    .px(px(style::install::INPUT_PAD_X))
                    .rounded(px(radius::MD))
                    .border(px(0.5))
                    .border_color::<Hsla>(if install.input_error.is_some() {
                        p.alias_state_error_primary.into()
                    } else {
                        p.alias_border_l2.into()
                    })
                    .text_size(px(style::install::INPUT_FONT))
                    .line_height(px(style::install::INPUT_HEIGHT - 1.0))
                    .text_color(input_color)
                    .child(
                        spec_editor
                            .map(IntoElement::into_any_element)
                            .unwrap_or_else(|| {
                                (if install.spec.is_empty() {
                                    tr0(locale, "installSpecPlaceholder")
                                } else {
                                    install.spec.clone()
                                })
                                .into_any_element()
                            }),
                    ),
            );
        if let Some(error) = &install.input_error {
            let sentence = input_problem_sentence(
                &error.problem,
                &error.reason,
                error.registries.as_deref(),
                install
                    .registries
                    .as_ref()
                    .and_then(|r| r.resolved.as_deref()),
                &|key, params| tr(locale, key, params),
            );
            body = body.child(text(sentence, 12.0, 18.0, p.alias_state_error_primary));
        }
        if install.mirror_recovery {
            body = body.child(text(
                tr0(locale, "installGithubFailedDescription"),
                12.0,
                18.0,
                p.alias_state_warn_label,
            ));
        }
        let mut options = div().flex().items_center().gap(px(10.0));
        let guide_dispatch = dispatch.clone();
        let guide_label = tr0(
            locale,
            if guide_open {
                "installGuideHide"
            } else {
                "installGuideToggle"
            },
        );
        options = options.child(button(
            "install-guide-toggle",
            guide_label,
            false,
            true,
            PageGesture::InstallGuideToggle,
            guide_dispatch,
            cx,
        ));
        options = options.child(button(
            "install-registry-toggle",
            tr(locale, "registryToggle", &[]),
            false,
            !checking,
            PageGesture::Manager(ManagerAction::ToggleRegistry),
            dispatch.clone(),
            cx,
        ));
        body = body.child(options);
        if guide_open {
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .rounded(px(radius::MD))
                    .bg(p.alias_bg_layer_2)
                    .p(px(8.0))
                    .child(guide_example(
                        "git",
                        "installGuideGitTitle",
                        "installGuideGitExample",
                        "installGuideGitHint",
                        locale,
                        checking,
                        dispatch.clone(),
                        cx,
                    ))
                    .child(guide_example(
                        "path",
                        "installGuidePathTitle",
                        "installGuidePathExample",
                        "installGuidePathHint",
                        locale,
                        checking,
                        dispatch.clone(),
                        cx,
                    ))
                    .child(guide_example(
                        "id",
                        "installGuideIdTitle",
                        "installGuideIdExample",
                        "installGuideIdHint",
                        locale,
                        checking,
                        dispatch.clone(),
                        cx,
                    ))
                    .child(text(
                        tr0(locale, "installGuideSafety"),
                        12.0,
                        18.0,
                        p.alias_label_tertiary,
                    )),
            );
        }
        if install.registry_open && install.phase == InstallPhase::Idle {
            let mut panel = div()
                .flex()
                .flex_col()
                .gap(px(style::install::REGISTRY_OPTION_GAP))
                .rounded(px(radius::MD))
                .border(px(0.5))
                .border_color(p.alias_border_l2)
                .bg(p.alias_bg_layer_1)
                .p(px(style::install::REGISTRY_PAD));
            for registry in offered_registries(install.registries.as_ref()) {
                let checked = matches!(&install.registry, RegistryChoice::Offered(current) if current == &registry);
                let label = crate::units::u153b::presentation::registry_text(
                    registry.as_deref(),
                    install
                        .registries
                        .as_ref()
                        .and_then(|r| r.resolved.as_deref()),
                    &|key, params| tr(locale, key, params),
                )
                .0;
                panel = panel.child(button(
                    SharedString::from(format!(
                        "install-registry-{}",
                        registry.clone().unwrap_or_default()
                    )),
                    format!("{} {}", if checked { "●" } else { "○" }, label),
                    false,
                    true,
                    PageGesture::Manager(ManagerAction::ChooseRegistry(RegistryChoice::Offered(
                        registry.clone(),
                    ))),
                    dispatch.clone(),
                    cx,
                ));
            }
            if let Some(editor) = registry_editor {
                panel = panel.child(
                    div()
                        .h(px(32.0))
                        .px(px(8.0))
                        .rounded(px(radius::SM))
                        .border(px(0.5))
                        .border_color::<Hsla>(if install.registry_error {
                            p.alias_state_error_primary.into()
                        } else {
                            p.alias_border_l2.into()
                        })
                        .child(editor),
                );
            } else {
                panel = panel.child(text(
                    format!(
                        "{} — {}",
                        tr0(locale, "registryCustom"),
                        tr0(locale, "registryCustomHint")
                    ),
                    12.0,
                    18.0,
                    p.alias_label_secondary,
                ));
            }
            if install.registry_error {
                panel = panel.child(text(
                    tr0(locale, "registryCustomInvalid"),
                    12.0,
                    18.0,
                    p.alias_state_error_primary,
                ));
            }
            body = body.child(panel);
        }
        footer = footer
            .child(button(
                "install-cancel-spec",
                tr0(locale, "cancel"),
                false,
                true,
                PageGesture::Manager(ManagerAction::CloseInstall),
                dispatch.clone(),
                cx,
            ))
            .child(button(
                "install-run",
                tr0(
                    locale,
                    if checking {
                        "installChecking"
                    } else {
                        "install"
                    },
                ),
                true,
                !checking && !install.spec.trim().is_empty(),
                PageGesture::Manager(ManagerAction::RunInstall),
                dispatch.clone(),
                cx,
            ));
    } else {
        if let Some(card) = subject_card(install, locale, cx) {
            body = body.child(card);
        }
        if install.phase == InstallPhase::Failed {
            body = body.child(text(
                failure_text(install.failure.as_ref(), install, &|key, params| {
                    tr(locale, key, params)
                }),
                13.0,
                20.0,
                p.alias_state_error_primary,
            ));
        }
        if let Some(attempt) = install_attempt_line(install, &|key, params| tr(locale, key, params))
        {
            body = body.child(text(attempt, 12.0, 18.0, p.alias_label_tertiary));
        }
        if install.phase == InstallPhase::Unknown {
            body = body.child(text(
                tr0(locale, "installUnknownDescription"),
                13.0,
                20.0,
                p.alias_label_secondary,
            ));
        }
        if install.phase == InstallPhase::Done && install.restart_required {
            body = body.child(text(
                tr0(locale, "installDoneRestart"),
                13.0,
                20.0,
                p.alias_state_warn_label,
            ));
        }
        if facts.approvable {
            let builds = install
                .failure
                .as_ref()
                .map_or(&[][..], |f| f.pending_builds.as_slice());
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .rounded(px(radius::MD))
                    .border(px(0.5))
                    .border_color(p.alias_state_warn_label)
                    .p(px(12.0))
                    .child(text(
                        tr0(locale, "installApprovalTitle"),
                        14.0,
                        20.0,
                        p.alias_label_primary,
                    ))
                    .child(text(
                        tr0(locale, "installApprovalDescription"),
                        13.0,
                        20.0,
                        p.alias_label_secondary,
                    ))
                    .child(
                        div()
                            .font_family("monospace")
                            .children(builds.iter().map(|name| div().child(name.clone()))),
                    )
                    .child(text(
                        tr0(locale, "installApprovalConsequence"),
                        12.0,
                        18.0,
                        p.alias_label_tertiary,
                    ))
                    .child(text(
                        tr0(locale, "installApprovalCaution"),
                        12.0,
                        18.0,
                        p.alias_state_warn_label,
                    )),
            );
            footer = footer.child(button(
                "install-approve-builds",
                tr0(locale, "installApproveAndRetry"),
                true,
                true,
                PageGesture::Manager(ManagerAction::ApproveBuildsAndRetry),
                dispatch.clone(),
                cx,
            ));
        }
        if install.details_open {
            let total = install.runs.len().max(1);
            let mut details = div().flex().flex_col().gap(px(8.0));
            if let Some(first) = install.runs.first() {
                details = details.child(text(
                    tr(locale, "installLocation", &[("dir", &first.cwd)]),
                    12.0,
                    18.0,
                    p.alias_label_tertiary,
                ));
            } else if facts.settled_details {
                details = details.child(text(
                    tr0(locale, "installDetailsNoOutput"),
                    12.0,
                    18.0,
                    p.alias_label_tertiary,
                ));
            }
            for (index, run) in install.runs.iter().enumerate() {
                details = details.child(terminal(run, index + 1, total, locale, cx));
            }
            if let Some(path) = &install.log_path {
                details = details.child(text(
                    tr(locale, "installLogPath", &[("path", path)]),
                    12.0,
                    18.0,
                    p.alias_label_tertiary,
                ));
            }
            body = body.child(details);
        }
        footer = footer.child(button(
            "install-details-toggle",
            tr0(
                locale,
                if install.details_open {
                    "installDetailsHide"
                } else {
                    "installDetailsShow"
                },
            ),
            false,
            true,
            PageGesture::Manager(ManagerAction::ToggleInstallDetails),
            dispatch.clone(),
            cx,
        ));
        if facts.pending {
            footer = footer.child(button(
                "install-cancel-run",
                tr0(
                    locale,
                    if install.phase == InstallPhase::Cancelling {
                        "installCancelling"
                    } else {
                        "installCancel"
                    },
                ),
                false,
                facts.cancellable,
                PageGesture::Manager(ManagerAction::CancelInstall),
                dispatch.clone(),
                cx,
            ));
        }
        if install.phase == InstallPhase::Failed && !facts.approvable {
            if facts.changeable_registry {
                footer = footer.child(button(
                    "install-change-registry",
                    tr0(locale, "installChangeRegistry"),
                    false,
                    true,
                    PageGesture::Manager(ManagerAction::ChangeRegistry),
                    dispatch.clone(),
                    cx,
                ));
            }
            footer = footer.child(button(
                "install-retry",
                tr0(locale, "installRetry"),
                true,
                true,
                PageGesture::Manager(ManagerAction::RunInstall),
                dispatch.clone(),
                cx,
            ));
        }
        if install.phase == InstallPhase::Done {
            if install.installed.is_some()
                && install
                    .subject
                    .as_ref()
                    .is_some_and(|subject| subject.selection.is_none())
            {
                footer = footer.child(button(
                    "install-enable-now",
                    tr0(locale, "installEnableNow"),
                    true,
                    !install.enabling,
                    PageGesture::Manager(ManagerAction::EnableInstalled),
                    dispatch.clone(),
                    cx,
                ));
            } else {
                footer = footer.child(button(
                    "install-close-done",
                    tr0(locale, "installClose"),
                    true,
                    true,
                    PageGesture::Manager(ManagerAction::CloseInstall),
                    dispatch.clone(),
                    cx,
                ));
            }
        }
    }

    modal_shell(
        "plugin-install-dialog",
        heading,
        close_label,
        true,
        style::install::DIALOG_WIDTH,
        body,
        footer,
        PageGesture::Manager(ManagerAction::CloseInstall),
        dispatch,
        cx,
    )
}
