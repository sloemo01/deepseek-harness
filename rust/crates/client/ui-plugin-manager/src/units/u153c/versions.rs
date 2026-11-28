//! Presentation of Host-owned version checks and update progress.

use std::{f32::consts::TAU, rc::Rc, time::Duration};

use dsh_ui_prelude::gpui::{
    Animation, AnimationExt, AnyElement, App, Context, Div, ElementId, FontWeight, Rgba, Stateful,
    Transformation, Window, prelude::*, radians, svg,
};
use dsh_ui_prelude::icons::{IconWeight, icon_asset_path};
use dsh_ui_prelude::{ActiveTheme, FocusRing, div, icon, px};

/// Null denotes the registry named by the profile's pnpm configuration.
pub type Registry = Option<String>;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Problem {
    Network,
    NotFound,
    Unknown,
    NotUpdatable,
}

impl Problem {
    fn key(self) -> &'static str {
        match self {
            Self::Network => "versionsProblemNetwork",
            Self::NotFound => "versionsProblemNotFound",
            Self::Unknown | Self::NotUpdatable => "versionsProblemUnknown",
        }
    }
}

pub struct Attempt {
    pub registry: Registry,
    pub problem: Option<Problem>,
    pub reason: Option<String>,
}

pub struct Incompatible {
    pub version: String,
    pub runtime_version: String,
    pub requirements: Vec<(String, String)>,
}

impl Incompatible {
    fn peers(&self) -> String {
        self.requirements
            .iter()
            .map(|(name, range)| format!("{name} {range}"))
            .collect::<Vec<_>>()
            .join(", ")
    }
}

pub struct Version {
    pub version: String,
    /// Host publication timestamp converted to YYYY-MM-DD in the local timezone.
    pub published_day: Option<String>,
    pub tags: Vec<String>,
    pub prerelease: bool,
    pub deprecated: Option<String>,
    pub bundle: bool,
    pub incompatible: Option<Incompatible>,
}

impl Version {
    pub fn installable(&self) -> bool {
        self.bundle && self.incompatible.is_none()
    }
}

pub struct Listed {
    pub installed: String,
    pub registry: Registry,
    pub attempts: Vec<Attempt>,
    /// Host order, newest first.
    pub versions: Vec<Version>,
    pub omitted: usize,
}

impl Listed {
    pub fn candidate(&self) -> Option<&Version> {
        self.versions
            .iter()
            .find(|v| v.installable() && !v.prerelease && v.deprecated.is_none())
    }
}

pub enum Check {
    Checking,
    Refused {
        problem: Problem,
        reason: String,
        attempts: Vec<Attempt>,
    },
    Listed {
        list: Listed,
        local_time: String,
    },
}

/// Adapters for shared Plugins presentation, not another transport or update implementation.
pub trait CopyContext {
    fn text(&self, key: &str, args: &[(&str, &str)]) -> String;
    fn registry_name(&self, registry: &Registry) -> String;
    fn management_error(&self, error: Option<&ManagementError>) -> String;
    fn restart_notice(&self, reason: Option<&str>) -> String;
}

#[derive(Clone, Copy)]
enum Tone {
    Neutral,
    Info,
    Success,
    Warn,
    Error,
}

struct Summary {
    tone: Tone,
    title: String,
    detail: Option<String>,
    count: usize,
}

fn summary(check: &Check, copy: &impl CopyContext) -> Summary {
    let local = |key| copy.text(key, &[]);
    let (tone, title, detail, count) = match check {
        Check::Checking => (Tone::Neutral, local("versionsChecking"), None, 0),
        Check::Refused {
            problem,
            reason,
            attempts,
        } => {
            let detail = attempts
                .last()
                .and_then(|a| {
                    Some(format!(
                        "{} {}",
                        copy.registry_name(&a.registry),
                        local(a.problem?.key())
                    ))
                })
                .unwrap_or_else(|| reason.clone());
            (
                Tone::Error,
                local(if *problem == Problem::Network {
                    "versionsFailedNetwork"
                } else {
                    "versionsFailedOther"
                }),
                Some(detail),
                0,
            )
        }
        Check::Listed { list, local_time } => {
            let count = list.versions.len();
            if let Some(candidate) = list.candidate() {
                (
                    Tone::Info,
                    copy.text("versionsAvailable", &[("version", &candidate.version)]),
                    candidate
                        .published_day
                        .as_ref()
                        .map(|d| copy.text("versionsPublished", &[("date", d)])),
                    count,
                )
            } else if count == 0 {
                (
                    Tone::Success,
                    local("versionsLatest"),
                    Some(copy.text("versionsCheckedAt", &[("time", local_time)])),
                    0,
                )
            } else if let Some(blocked) = list
                .versions
                .iter()
                .filter(|v| !v.prerelease)
                .find_map(|v| v.incompatible.as_ref())
            {
                (
                    Tone::Warn,
                    local("versionsBlocked"),
                    Some(copy.text(
                        "versionsBlockedDetail",
                        &[
                            ("version", &blocked.version),
                            ("peers", &blocked.peers()),
                            ("runtime", &blocked.runtime_version),
                        ],
                    )),
                    count,
                )
            } else {
                (
                    Tone::Warn,
                    local("versionsNoneInstallable"),
                    Some(local("versionsNoneInstallableDetail")),
                    count,
                )
            }
        }
    };
    Summary {
        tone,
        title,
        detail,
        count,
    }
}

/// The list owner keeps these two switches per mounted Versions section.
#[derive(Default)]
pub struct Disclosure {
    pub open: bool,
    pub prereleases: bool,
}

impl Disclosure {
    pub fn toggle(&mut self) {
        self.open = !self.open;
        if !self.open {
            self.prereleases = false;
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Toggle,
    TogglePrereleases,
    Recheck,
    Update(String),
    Run,
    Close,
    ToggleOutput,
}

pub type Dispatch = Rc<dyn Fn(Action, &mut Window, &mut App)>;

fn interactive(
    id: impl Into<ElementId>,
    base: Div,
    action: Action,
    dispatch: &Dispatch,
    cx: &App,
) -> Stateful<Div> {
    let p = cx.theme().palette;
    let key_action = action.clone();
    let click = dispatch.clone();
    let key = dispatch.clone();
    base.id(id)
        .focusable()
        .tab_index(0)
        .focus_ring(cx)
        .cursor_pointer()
        .hover(move |s| s.bg(p.alias_interactive_bg_hover))
        .active(move |s| s.bg(p.alias_interactive_bg_active))
        .on_click(move |_, window, cx| click(action.clone(), window, cx))
        .on_key_down(move |event, window, cx| {
            if !event.is_held && matches!(event.keystroke.key.as_str(), "enter" | "space") {
                cx.stop_propagation();
                key(key_action.clone(), window, cx);
            }
        })
}

#[derive(Clone, Copy)]
enum ButtonStyle {
    Ghost,
    Outline,
    Primary,
}

fn button(
    id: impl Into<ElementId>,
    content: impl IntoElement,
    style: ButtonStyle,
    disabled: bool,
    action: Action,
    dispatch: &Dispatch,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    let mut b = div()
        .flex()
        .items_center()
        .justify_center()
        .h(px(28.))
        .px(px(10.))
        .rounded(px(8.))
        .text_size(px(12.))
        .child(content);
    match style {
        ButtonStyle::Ghost => {}
        ButtonStyle::Outline => b = b.border(px(0.5)).border_color(p.alias_border_l1),
        ButtonStyle::Primary => {
            b = b
                .bg(p.alias_button_primary_fill)
                .text_color(p.alias_label_primary_inverted)
        }
    }
    if disabled {
        b.opacity(0.45).into_any_element()
    } else {
        interactive(id, b, action, dispatch, cx).into_any_element()
    }
}

fn tag(text: String, cx: &App) -> Div {
    let p = cx.theme().palette;
    div()
        .px(px(6.))
        .rounded_full()
        .border(px(0.5))
        .border_color(p.alias_border_l1)
        .text_size(px(11.))
        .line_height(px(16.))
        .text_color(p.alias_label_secondary)
        .child(text)
}

fn glyph(tone: Tone, cx: &App) -> Div {
    let p = cx.theme().palette;
    let (color, alpha, glyph) = match tone {
        Tone::Neutral => (p.alias_label_secondary, 0.0, None),
        Tone::Info => (
            p.alias_state_business_primary,
            0.10,
            Some("download-outline"),
        ),
        Tone::Success => (p.alias_state_success_primary, 0.10, Some("check-outline")),
        Tone::Warn => (p.alias_state_warn_primary, 0.12, Some("warning-outline")),
        Tone::Error => (p.alias_state_error_primary, 0.10, Some("close-outline")),
    };
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(32.))
        .rounded_full()
        .bg(if glyph.is_some() {
            Rgba { a: alpha, ..color }
        } else {
            p.alias_bg_module_platform
        })
        .text_color(color)
        .when_some(glyph, |row, name| row.child(icon(name).size(14.)))
        .when(glyph.is_none(), |row| {
            row.child(spinner("versions-loading", 14., cx))
        })
}

fn spinner(id: &'static str, edge: f32, cx: &App) -> AnyElement {
    svg()
        .path(icon_asset_path("loading-outline", IconWeight::Regular))
        .size(px(edge))
        .text_color(cx.theme().palette.alias_label_tertiary)
        .with_animation(
            id,
            Animation::new(Duration::from_millis(1500)).repeat(),
            |image, progress| {
                image.with_transformation(Transformation::rotate(radians(progress * TAU)))
            },
        )
        .into_any_element()
}

struct FallbackTooltip(String);

impl Render for FallbackTooltip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        div()
            .max_w(px(300.))
            .px(px(8.))
            .py(px(4.))
            .rounded(px(8.))
            .text_size(px(12.))
            .line_height(px(18.))
            .bg(p.alias_tooltip_bg)
            .text_color(p.alias_tooltip_label)
            .child(self.0.clone())
    }
}

fn summary_text(title: String, detail: Option<String>, cx: &App) -> Div {
    div()
        .min_w_0()
        .flex_1()
        .flex()
        .flex_col()
        .gap(px(2.))
        .child(div().text_size(px(14.)).line_height(px(20.)).child(title))
        .when_some(detail, |row, detail| {
            row.child(
                div()
                    .text_size(px(12.))
                    .line_height(px(18.))
                    .text_color(cx.theme().palette.alias_label_tertiary)
                    .child(detail),
            )
        })
}

fn fact(label: String, value: impl IntoElement, cx: &App) -> Div {
    let p = cx.theme().palette;
    div()
        .flex()
        .flex_wrap()
        .gap(px(6.))
        .text_size(px(12.))
        .line_height(px(18.))
        .child(div().text_color(p.alias_label_tertiary).child(label))
        .child(div().text_color(p.alias_label_secondary).child(value))
}

/// Registry-only section. The page calls its ensure action on mount/package change.
pub fn render_section(
    check: &Check,
    disclosure: &Disclosure,
    busy: bool,
    copy: &impl CopyContext,
    dispatch: &Dispatch,
    cx: &App,
) -> Div {
    let local = |key| copy.text(key, &[]);
    let p = cx.theme().palette;
    let result = summary(check, copy);
    let refused = matches!(check, Check::Refused { .. });
    let expandable = result.count > 0
        || matches!(check, Check::Refused { attempts, .. } if !attempts.is_empty());
    let expanded = expandable && disclosure.open;
    let mut row = div()
        .flex()
        .items_center()
        .gap(px(12.))
        .min_h(px(64.))
        .px(px(16.))
        .py(px(12.))
        .when(expanded, |row| row.bg(p.alias_bg_module_platform))
        .child(glyph(result.tone, cx))
        .child(summary_text(result.title, result.detail, cx));
    let disclosure_label = |text| {
        div()
            .flex()
            .items_center()
            .gap(px(6.))
            .text_size(px(12.))
            .text_color(p.alias_label_secondary)
            .child(text)
            .child(
                icon(if expanded {
                    "chevron-up-outline"
                } else {
                    "chevron-down-outline"
                })
                .size(14.),
            )
    };
    let summary = if result.count > 0 {
        row = row.child(disclosure_label(if expanded {
            local("versionsCollapse")
        } else {
            copy.text(
                "versionsNewerCount",
                &[("count", &result.count.to_string())],
            )
        }));
        interactive("versions-disclosure", row, Action::Toggle, dispatch, cx).into_any_element()
    } else {
        if refused {
            if expandable {
                row = row.child(interactive(
                    "versions-attempts",
                    disclosure_label(local("versionsDetails")),
                    Action::Toggle,
                    dispatch,
                    cx,
                ));
            }
            row = row.child(button(
                "versions-retry",
                local("retry"),
                ButtonStyle::Outline,
                false,
                Action::Recheck,
                dispatch,
                cx,
            ));
        }
        row.into_any_element()
    };
    div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(px(14.))
                        .font_weight(FontWeight::MEDIUM)
                        .child(local("versionsTitle")),
                )
                .when(!refused, |head| {
                    head.child(button(
                        "versions-recheck",
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(icon("refresh-outline").size(13.))
                            .child(local("versionsRecheck")),
                        ButtonStyle::Ghost,
                        matches!(check, Check::Checking),
                        Action::Recheck,
                        dispatch,
                        cx,
                    ))
                }),
        )
        .child(
            div()
                .rounded(px(20.))
                .overflow_hidden()
                .border(px(0.5))
                .border_color(p.alias_border_l4)
                .bg(p.alias_bg_layer_2)
                .child(summary)
                .when(expanded, |panel| {
                    panel.child(render_expanded(check, disclosure, busy, copy, dispatch, cx))
                }),
        )
}

fn render_expanded(
    check: &Check,
    disclosure: &Disclosure,
    busy: bool,
    copy: &impl CopyContext,
    dispatch: &Dispatch,
    cx: &App,
) -> Div {
    let p = cx.theme().palette;
    let local = |key| copy.text(key, &[]);
    let row = || {
        div()
            .flex()
            .items_center()
            .gap(px(12.))
            .py(px(12.))
            .min_h(px(28.))
            .border_b(px(0.5))
            .border_color(p.alias_border_l1)
    };
    let title = |version: String, blocked| {
        div()
            .text_size(px(13.))
            .line_height(px(20.))
            .font_family("monospace")
            .when(blocked, |d| d.text_color(p.alias_label_tertiary))
            .child(version)
    };
    let mut body = div().px(px(16.)).flex().flex_col();
    match check {
        Check::Checking => {}
        Check::Refused { attempts, .. } => {
            for (i, attempt) in attempts.iter().enumerate() {
                body = body.child(
                    row().child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(title(copy.registry_name(&attempt.registry), false))
                                    .child(tag(
                                        local(if i == 0 {
                                            "versionsPrimaryTag"
                                        } else {
                                            "versionsFallbackTag"
                                        }),
                                        cx,
                                    ))
                                    .when_some(attempt.problem, |d, problem| {
                                        d.child(tag(local(problem.key()), cx))
                                    }),
                            )
                            .when_some(attempt.reason.clone(), |d, reason| {
                                d.child(
                                    div()
                                        .text_size(px(11.))
                                        .line_height(px(16.))
                                        .font_family("monospace")
                                        .text_color(p.alias_label_tertiary)
                                        .child(reason),
                                )
                            }),
                    ),
                );
            }
        }
        Check::Listed { list, local_time } => {
            for version in list
                .versions
                .iter()
                .filter(|v| disclosure.prereleases || !v.prerelease)
            {
                let usable = version.installable();
                let warning = version.deprecated.is_some();
                let note = if let Some(reason) = &version.incompatible {
                    Some(copy.text("versionsNeedsDsh", &[("peers", &reason.peers())]))
                } else if !version.bundle {
                    Some(local("versionsNotBundle"))
                } else {
                    version.deprecated.clone()
                };
                let main = div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(6.))
                            .child(title(version.version.clone(), !usable))
                            .children(version.tags.iter().map(|name| tag(name.clone(), cx)))
                            .when(version.prerelease, |d| {
                                d.child(tag(local("versionsPrereleaseTag"), cx))
                            })
                            .when(warning, |d| {
                                d.child(tag(local("versionsDeprecatedTag"), cx))
                            }),
                    )
                    .when_some(note, |d, note| {
                        d.child(
                            div()
                                .text_size(px(12.))
                                .line_height(px(18.))
                                .text_color(if warning && usable {
                                    p.alias_state_warn_primary
                                } else {
                                    p.alias_label_secondary
                                })
                                .child(note),
                        )
                    });
                body = body.child(
                    row()
                        .child(main)
                        .when_some(version.published_day.clone(), |d, date| {
                            d.child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(p.alias_label_tertiary)
                                    .child(date),
                            )
                        })
                        .when(usable && version.version != list.installed, |d| {
                            d.child(button(
                                dsh_ui_prelude::gpui::SharedString::from(format!(
                                    "versions-update:{}",
                                    version.version
                                )),
                                local("update"),
                                if warning || version.prerelease {
                                    ButtonStyle::Ghost
                                } else {
                                    ButtonStyle::Outline
                                },
                                busy,
                                Action::Update(version.version.clone()),
                                dispatch,
                                cx,
                            ))
                        }),
                );
            }
            body = body
                .child(
                    row()
                        .child(title(list.installed.clone(), false))
                        .child(tag(local("versionsInstalledTag"), cx)),
                )
                .when(list.omitted > 0, |d| {
                    d.child(div().text_size(px(12.)).child(
                        copy.text("versionsOmitted", &[("count", &list.omitted.to_string())]),
                    ))
                })
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(12.))
                        .py(px(12.))
                        .child(fact(
                            local("versionsRegistry"),
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .child(copy.registry_name(&list.registry))
                                .when(list.attempts.len() > 1, |d| {
                                    let hint = copy.text(
                                        "versionsFallbackHint",
                                        &[(
                                            "registry",
                                            &copy.registry_name(&list.attempts[0].registry),
                                        )],
                                    );
                                    d.child(
                                        tag(local("versionsFallbackTag"), cx)
                                            .id("versions-fallback")
                                            .focusable()
                                            .tab_index(0)
                                            .focus_ring(cx)
                                            .tooltip(move |_, cx| {
                                                cx.new(|_| FallbackTooltip(hint.clone())).into()
                                            }),
                                    )
                                }),
                            cx,
                        ))
                        .child(fact(
                            local("versionsCheckedAtLabel"),
                            local_time.clone(),
                            cx,
                        ))
                        .when(list.versions.iter().any(|v| v.prerelease), |d| {
                            d.child(interactive(
                                "versions-prereleases",
                                div()
                                    .ml_auto()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .text_size(px(12.))
                                    .child(
                                        div()
                                            .size(px(14.))
                                            .rounded(px(4.))
                                            .border_1()
                                            .border_color(p.alias_border_l2)
                                            .when(disclosure.prereleases, |d| {
                                                d.child(icon("check-outline").size(12.))
                                            }),
                                    )
                                    .child(local("versionsShowPrerelease")),
                                Action::TogglePrereleases,
                                dispatch,
                                cx,
                            ))
                        }),
                );
        }
    }
    body
}

pub enum Source {
    Registry(Registry),
    Git(String),
}

impl Source {
    fn name(&self, copy: &impl CopyContext) -> String {
        match self {
            Self::Registry(registry) => copy.registry_name(registry),
            Self::Git(spec) => {
                let spec = if spec
                    .get(..4)
                    .is_some_and(|p| p.eq_ignore_ascii_case("git+"))
                {
                    &spec[4..]
                } else {
                    spec
                };
                let spec = spec.split('#').next().unwrap_or_default();
                let spec = match spec.split_once("://") {
                    Some((scheme, rest))
                        if !scheme.is_empty()
                            && scheme.bytes().all(|c| c.is_ascii_alphabetic()) =>
                    {
                        rest
                    }
                    _ => spec,
                };
                spec.get(spec.len().saturating_sub(4)..)
                    .filter(|s| s.eq_ignore_ascii_case(".git"))
                    .map_or(spec, |_| &spec[..spec.len() - 4])
                    .to_owned()
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Checking,
    Removing,
    Installing,
    Restoring,
}

const ORDER: [Step; 4] = [
    Step::Checking,
    Step::Removing,
    Step::Installing,
    Step::Restoring,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Application {
    Applied,
    RestartRequired,
    Overridden,
    Failed,
    Cancelled,
}

impl Application {
    fn failed(self) -> bool {
        matches!(self, Self::Failed | Self::Cancelled)
    }
}

/// The original management error code and interpolation fields.
pub struct ManagementError {
    pub code: String,
    pub fields: Vec<(String, String)>,
}

pub struct Change {
    pub application: Application,
    pub error: Option<ManagementError>,
    pub output: Option<String>,
    pub restart_reason: Option<String>,
}

pub enum ResultStep {
    Check,
    Remove,
    Install,
}

pub struct UpdateResult {
    pub step: ResultStep,
    pub result: Change,
    pub restore: Option<Change>,
}

pub enum Phase {
    Confirm,
    Running,
    Done(Result<UpdateResult, String>),
}

pub struct Update {
    pub from: String,
    pub to: String,
    pub source: Source,
    pub phase: Phase,
    pub announced: Vec<Step>,
    pub output_open: bool,
}

/// Settlement adds steps implied by the Host reply without losing announced steps.
pub fn settled_steps(announced: &[Step], result: &UpdateResult) -> Vec<Step> {
    ORDER
        .into_iter()
        .filter(|step| {
            announced.contains(step)
                || match step {
                    Step::Checking => true,
                    Step::Removing => matches!(result.step, ResultStep::Remove),
                    Step::Installing => matches!(result.step, ResultStep::Install),
                    Step::Restoring => result.restore.is_some(),
                }
        })
        .collect()
}

#[derive(Clone, Copy)]
enum StepState {
    Running,
    Done,
    Failed,
    Unknown,
}

fn step_state(step: Step, phase: &Phase, last: bool) -> StepState {
    let failed = match phase {
        Phase::Confirm => false,
        Phase::Running => {
            return if last {
                StepState::Running
            } else {
                StepState::Done
            };
        }
        Phase::Done(Err(_)) => {
            return if last {
                StepState::Unknown
            } else {
                StepState::Done
            };
        }
        Phase::Done(Ok(answer)) => match step {
            Step::Checking => matches!(answer.step, ResultStep::Check),
            Step::Removing => matches!(answer.step, ResultStep::Remove),
            Step::Installing => answer.result.application.failed(),
            Step::Restoring => answer
                .restore
                .as_ref()
                .is_some_and(|r| r.application.failed()),
        },
    };
    if failed {
        StepState::Failed
    } else {
        StepState::Done
    }
}

fn step_label(step: Step, update: &Update, copy: &impl CopyContext) -> String {
    match step {
        Step::Checking => copy.text("updateStepChecking", &[("version", &update.to)]),
        Step::Removing => copy.text("updateStepRemoving", &[("version", &update.from)]),
        Step::Installing => copy.text(
            "updateStepInstalling",
            &[
                ("version", &update.to),
                ("source", &update.source.name(copy)),
            ],
        ),
        Step::Restoring => copy.text("updateStepRestoring", &[("version", &update.from)]),
    }
}

fn outcome(
    update: &Update,
    answer: &Result<UpdateResult, String>,
    title: &str,
    copy: &impl CopyContext,
) -> (Tone, String, String) {
    let from = update.from.as_str();
    let to = update.to.as_str();
    let t = |key, args: &[(&str, &str)]| copy.text(key, args);
    let answer = match answer {
        Ok(answer) => answer,
        Err(reason) => {
            return (
                Tone::Error,
                t("updateLost", &[]),
                t("updateLostDetail", &[("reason", reason)]),
            );
        }
    };
    let reason = || copy.management_error(answer.result.error.as_ref());
    match answer.step {
        ResultStep::Check => {
            return (
                Tone::Error,
                t("updateRefused", &[("version", to)]),
                reason(),
            );
        }
        ResultStep::Remove => {
            return (
                Tone::Error,
                t("updateRemoveFailed", &[("version", from)]),
                reason(),
            );
        }
        ResultStep::Install => {}
    }
    if !answer.result.application.failed() {
        return if answer.result.application == Application::RestartRequired {
            (
                Tone::Warn,
                t("updateRestart", &[("version", to)]),
                copy.restart_notice(answer.result.restart_reason.as_deref()),
            )
        } else {
            (
                Tone::Success,
                t("updateDone", &[("version", to)]),
                t("updateDoneDetail", &[]),
            )
        };
    }
    match &answer.restore {
        None => (
            Tone::Error,
            t("updateKept", &[("version", to)]),
            t("updateKeptDetail", &[("from", from), ("reason", &reason())]),
        ),
        Some(restore) if restore.application.failed() => (
            Tone::Error,
            t("updateBroken", &[]),
            t(
                "updateBrokenDetail",
                &[("from", from), ("to", to), ("name", title)],
            ),
        ),
        Some(_) => {
            let mut detail = t("updateRestoredDetail", &[("from", from), ("to", to)]);
            if answer
                .result
                .error
                .as_ref()
                .is_some_and(|error| error.code != "operation-error")
            {
                detail.push_str(&t("sentenceSeparator", &[]));
                detail.push_str(&reason());
            }
            (
                Tone::Error,
                t("updateRestored", &[("version", from)]),
                detail,
            )
        }
    }
}

impl Update {
    /// The modal owner must use this for Escape, outside click and close chrome.
    pub fn dismissible(&self) -> bool {
        !matches!(self.phase, Phase::Running)
    }

    fn output(&self) -> Option<&str> {
        let Phase::Done(Ok(answer)) = &self.phase else {
            return None;
        };
        std::iter::once(&answer.result)
            .chain(answer.restore.iter())
            .filter(|change| change.application.failed())
            .filter_map(|change| change.output.as_deref())
            .find(|output| !output.is_empty())
    }
}

/// The page's modal adapter owns focus containment, backdrop, Escape and restoration.
pub struct Dialog {
    pub title: String,
    pub close_label: String,
    pub dismissible: bool,
    pub max_width: f32,
    pub body: Div,
    pub footer: Div,
}

pub fn render_dialog(
    update: &Update,
    title: &str,
    copy: &impl CopyContext,
    dispatch: &Dispatch,
    cx: &App,
) -> Dialog {
    let p = cx.theme().palette;
    let local = |key| copy.text(key, &[]);
    let mut body = div().flex().flex_col().min_w_0().gap(px(16.));
    let mut footer = div().flex().items_center().justify_end().gap(px(8.));
    if matches!(update.phase, Phase::Confirm) {
        body = body
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(16.))
                    .rounded(px(12.))
                    .py(px(20.))
                    .px(px(16.))
                    .bg(p.alias_bg_module_platform)
                    .text_color(p.alias_label_tertiary)
                    .text_size(px(16.))
                    .line_height(px(24.))
                    .child(div().font_family("monospace").child(update.from.clone()))
                    .child(icon("chevron-right-outline").size(14.))
                    .child(
                        div()
                            .font_family("monospace")
                            .text_color(p.alias_label_primary)
                            .child(update.to.clone()),
                    ),
            )
            .child(fact(local("updateSource"), update.source.name(copy), cx))
            .child(
                div()
                    .text_size(px(13.))
                    .line_height(px(20.))
                    .text_color(p.alias_label_secondary)
                    .child(copy.text(
                        "updateDescription",
                        &[("from", &update.from), ("to", &update.to)],
                    )),
            );
        footer = footer
            .child(button(
                "update-cancel",
                local("cancel"),
                ButtonStyle::Outline,
                false,
                Action::Close,
                dispatch,
                cx,
            ))
            .child(button(
                "update-confirm",
                local("update"),
                ButtonStyle::Primary,
                false,
                Action::Run,
                dispatch,
                cx,
            ));
    } else {
        if let Phase::Done(answer) = &update.phase {
            let (tone, title, detail) = outcome(update, answer, title, copy);
            body = body.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(glyph(tone, cx))
                    .child(summary_text(title, Some(detail), cx)),
            );
        }
        if let Some(output) = update.output() {
            body = body
                .child(interactive(
                    "update-output-toggle",
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .text_size(px(12.))
                        .child(local("updateOutput"))
                        .child(
                            icon(if update.output_open {
                                "chevron-up-outline"
                            } else {
                                "chevron-down-outline"
                            })
                            .size(14.),
                        ),
                    Action::ToggleOutput,
                    dispatch,
                    cx,
                ))
                .when(update.output_open, |body| {
                    body.child(
                        div()
                            .id("update-output")
                            .overflow_y_scroll()
                            .max_h(px(200.))
                            .py(px(10.))
                            .px(px(12.))
                            .rounded(px(12.))
                            .bg(p.alias_bg_module_platform)
                            .font_family("monospace")
                            .text_size(px(11.))
                            .line_height(px(16.))
                            .text_color(p.alias_label_secondary)
                            .child(output.to_owned()),
                    )
                });
        }
        let steps = match &update.phase {
            Phase::Done(Ok(result)) => settled_steps(&update.announced, result),
            _ => update.announced.clone(),
        };
        body = body.child(
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .rounded(px(12.))
                .bg(p.alias_bg_module_platform)
                .py(px(12.))
                .px(px(16.))
                .children(steps.iter().enumerate().map(|(i, &step)| {
                    let state = step_state(step, &update.phase, i + 1 == steps.len());
                    let (glyph, color) = match state {
                        StepState::Running => (None, p.alias_state_business_primary),
                        StepState::Done => (Some("check-outline"), p.alias_state_success_primary),
                        StepState::Failed => (Some("close-outline"), p.alias_state_error_primary),
                        StepState::Unknown => (None, p.alias_label_tertiary),
                    };
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .text_size(px(13.))
                        .line_height(px(20.))
                        .child(
                            div()
                                .size(px(20.))
                                .rounded_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_color(color)
                                .when_some(glyph, |d, glyph| d.child(icon(glyph).size(12.)))
                                .when(matches!(state, StepState::Running), |d| {
                                    d.child(spinner("update-step-running", 12., cx))
                                }),
                        )
                        .child(step_label(step, update, copy))
                })),
        );
        footer = footer.child(if update.dismissible() {
            button(
                "update-finish",
                local("updateFinish"),
                ButtonStyle::Primary,
                false,
                Action::Close,
                dispatch,
                cx,
            )
        } else {
            button(
                "update-running",
                local("updateRunning"),
                ButtonStyle::Outline,
                true,
                Action::Close,
                dispatch,
                cx,
            )
        });
    }
    Dialog {
        title: copy.text("updateTitle", &[("name", title)]),
        close_label: local("close"),
        dismissible: update.dismissible(),
        max_width: 460.,
        body,
        footer,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn final_response_fills_missing_steps_without_reordering() {
        let failed = || Change {
            application: Application::Failed,
            error: None,
            output: None,
            restart_reason: None,
        };
        let answer = UpdateResult {
            step: ResultStep::Install,
            result: failed(),
            restore: Some(failed()),
        };
        assert_eq!(
            settled_steps(&[Step::Removing, Step::Restoring], &answer),
            ORDER
        );
    }
}
