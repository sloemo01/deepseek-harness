//! Manual creation and inline-edit draft logic from `TaskEditorFields.tsx`.
//!
//! The state machine is platform-neutral and exact: validation order, trimming,
//! change detection, conflict reapplication, and target preservation all match
//! the TypeScript oracle. GPUI rendering adapters are at the bottom of the
//! module; integration owns focus, popover placement, and text-input entities.

use std::rc::Rc;

use dsh_ui_prelude::{
    ActiveTheme, FocusRing,
    gpui::{App, ClickEvent, Div, ElementId, Stateful, Window, prelude::*},
    icon,
    metrics::radius,
    px,
};

use crate::units::u148a::cron::{Cron, CronRejection};
use crate::units::u148a::editor_timing::{
    FrequencyPreset, TimingDraft, default_timing, rrule_from_draft, timing_from_draft,
    timing_from_record,
};
use crate::units::u148a::model::{
    ScheduleCatalogEntry, ScheduleRecord, ScheduleSessionCreateSpec, ScheduleTarget, ScheduleTiming,
};
use crate::units::u148a::rrule::{RRule, RRuleRejection};
use crate::units::u148a::text::Translate;

use super::wire::{SchedulePatch, ScheduleTargetRequest};

/// Leaf directory name of the automatic first-use Workspace.
pub const DEFAULT_WORKSPACE_DIRECTORY: &str = "default-workspace";

/// `workspaceDisplayTitle`: the automatic title reads as the localized default;
/// every other title is verbatim in every language.
pub fn workspace_display_title(title: &str, localized_default: &str) -> String {
    if title == DEFAULT_WORKSPACE_DIRECTORY {
        localized_default.to_owned()
    } else {
        title.to_owned()
    }
}

/// Workspace rows consumed by the project selector (`WorkspaceSnapshot['items']`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkspaceChoiceInput {
    pub title: String,
    pub path: String,
}

/// Registered Workspaces offered as the directory of a created Session.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProjectChoices {
    pub items: Vec<ProjectChoice>,
    /// Directory a new destination starts with: the default Workspace, else the
    /// first listed one, else empty.
    pub default_cwd: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectChoice {
    pub value: String,
    pub label: String,
}

/// Label Workspaces as the Workspace list does and select the directory a new
/// destination starts with.
pub fn project_choices(workspaces: &[WorkspaceChoiceInput], default_name: &str) -> ProjectChoices {
    ProjectChoices {
        items: workspaces
            .iter()
            .map(|workspace| ProjectChoice {
                value: workspace.path.clone(),
                label: workspace_display_title(&workspace.title, default_name),
            })
            .collect(),
        default_cwd: workspaces
            .iter()
            .find(|workspace| workspace.title == DEFAULT_WORKSPACE_DIRECTORY)
            .or_else(|| workspaces.first())
            .map(|workspace| workspace.path.clone())
            .unwrap_or_default(),
    }
}

/// Editor destination discriminants (`'session' | 'new_once' | 'new'`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DraftTargetKind {
    Session,
    NewOnce,
    New,
}

impl DraftTargetKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Session => "session",
            Self::NewOnce => "new_once",
            Self::New => "new",
        }
    }
}

/// Local form values; only Save writes a task.
#[derive(Clone, Debug, PartialEq)]
pub struct TaskEditorDraft {
    pub timing: TimingDraft,
    pub title: String,
    pub prompt: String,
    pub target: DraftTargetKind,
    pub session_id: String,
    pub cwd: String,
}

impl TaskEditorDraft {
    /// Patch one field group, the platform-neutral form of React's
    /// `change({ ...draft, ...patch })` helper.
    pub fn with_title(&self, title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            ..self.clone()
        }
    }
}

impl AsRef<TimingDraft> for TaskEditorDraft {
    fn as_ref(&self) -> &TimingDraft {
        &self.timing
    }
}

fn record_prompt(record: &ScheduleRecord) -> &str {
    match record {
        ScheduleRecord::After(record) => &record.prompt,
        ScheduleRecord::At(record) => &record.prompt,
        ScheduleRecord::Every(record) => &record.prompt,
        ScheduleRecord::Daily(record) => &record.prompt,
        ScheduleRecord::Weekly(record) => &record.prompt,
        ScheduleRecord::Cron(record) => &record.prompt,
        ScheduleRecord::RRule(record) => &record.prompt,
    }
}

/// Initialize a new task without creating or activating a Session.
pub fn new_task_draft() -> TaskEditorDraft {
    TaskEditorDraft {
        timing: default_timing(),
        title: String::new(),
        prompt: String::new(),
        target: DraftTargetKind::NewOnce,
        session_id: String::new(),
        cwd: String::new(),
    }
}

/// Seed an edit without normalizing unsupported stored rules.
pub fn task_draft(task: &ScheduleCatalogEntry) -> TaskEditorDraft {
    let (target, session_id, cwd) = match &task.target {
        ScheduleTarget::Session { session_id } => {
            (DraftTargetKind::Session, session_id.clone(), String::new())
        }
        ScheduleTarget::NewOnce { create, .. } => (
            DraftTargetKind::NewOnce,
            String::new(),
            create.cwd.clone().unwrap_or_default(),
        ),
        ScheduleTarget::New { create } => (
            DraftTargetKind::New,
            String::new(),
            create.cwd.clone().unwrap_or_default(),
        ),
    };
    TaskEditorDraft {
        timing: timing_from_record(task),
        title: task.title().to_owned(),
        prompt: record_prompt(&task.record).to_owned(),
        target,
        session_id,
        cwd,
    }
}

/// Validation failures in the oracle's exact first-error order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskDraftIssue {
    Incomplete,
    InvalidTitle,
    InvalidInterval,
    RequiredWeekday,
    InvalidMonthDay,
    InvalidTime,
    InvalidZone,
    TooComplex,
    InvalidRule,
}

impl TaskDraftIssue {
    /// Dictionary key; `Incomplete` has no message because missing required
    /// values only disable Save in the oracle.
    pub fn key(self) -> Option<&'static str> {
        match self {
            Self::Incomplete => None,
            Self::InvalidTitle => Some("rule.invalidTitle"),
            Self::InvalidInterval => Some("rule.invalidInterval"),
            Self::RequiredWeekday => Some("rule.requiredWeekday"),
            Self::InvalidMonthDay => Some("rule.invalidMonthDay"),
            Self::InvalidTime => Some("rule.invalidTime"),
            Self::InvalidZone => Some("rule.invalidZone"),
            Self::TooComplex => Some("rule.tooComplex"),
            Self::InvalidRule => Some("rule.invalid"),
        }
    }
}

fn positive_safe_integer(text: &str) -> bool {
    !text.is_empty()
        && text.bytes().all(|byte| byte.is_ascii_digit())
        && !text.starts_with('0')
        && text
            .parse::<u64>()
            .is_ok_and(|value| value <= 9_007_199_254_740_991)
}

fn valid_daily_time(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() == 5
        && bytes[2] == b':'
        && bytes
            .iter()
            .enumerate()
            .all(|(index, byte)| index == 2 || byte.is_ascii_digit())
        && text[..2].parse::<u32>().is_ok_and(|hour| hour <= 23)
        && text[3..5].parse::<u32>().is_ok_and(|minute| minute <= 59)
}

/// Validate the form while retaining untouched stored timing. Error ordering is
/// exactly the oracle's early-return chain.
pub fn task_draft_issue(
    draft: &TaskEditorDraft,
    changes: Option<&SchedulePatch>,
) -> Option<TaskDraftIssue> {
    if draft.title.trim().is_empty()
        || draft.prompt.trim().is_empty()
        || draft.target == DraftTargetKind::Session && draft.session_id.is_empty()
    {
        return Some(TaskDraftIssue::Incomplete);
    }
    if draft.title.trim().encode_utf16().count() > 120 {
        return Some(TaskDraftIssue::InvalidTitle);
    }
    if !matches!(
        draft.timing.frequency,
        FrequencyPreset::Once | FrequencyPreset::Advanced
    ) && !positive_safe_integer(&draft.timing.interval)
    {
        return Some(TaskDraftIssue::InvalidInterval);
    }
    if draft.timing.frequency == FrequencyPreset::Weekly && draft.timing.weekdays.is_empty() {
        return Some(TaskDraftIssue::RequiredWeekday);
    }
    if draft.timing.frequency == FrequencyPreset::Monthly
        && !(1..=31).contains(&draft.timing.month_day)
    {
        return Some(TaskDraftIssue::InvalidMonthDay);
    }
    if draft.timing.frequency == FrequencyPreset::Daily
        && !valid_daily_time(&draft.timing.daily_time)
    {
        return Some(TaskDraftIssue::InvalidTime);
    }
    // An untouched stored rule remains authoritative for a content-only edit.
    if changes.is_some_and(|changes| changes.timing.is_none()) {
        return None;
    }
    let timing = timing_from_draft(&draft.timing, true);
    enum Rejection {
        TimeZone,
        Density,
        Other,
    }
    let rejection =
        match &timing {
            ScheduleTiming::Cron { cron } => Cron::parse(&cron.expression, &cron.time_zone)
                .err()
                .map(|error| match error {
                    CronRejection::TimeZone => Rejection::TimeZone,
                    CronRejection::Syntax(_) => Rejection::Other,
                }),
            ScheduleTiming::RRule { rrule } => {
                RRule::parse_with(rrule, true)
                    .err()
                    .map(|error| match error {
                        RRuleRejection::TimeZone(_) => Rejection::TimeZone,
                        RRuleRejection::Density(_) => Rejection::Density,
                        RRuleRejection::Syntax(_) => Rejection::Other,
                    })
            }
            _ => None,
        };
    match rejection {
        None => None,
        Some(Rejection::TimeZone) => Some(TaskDraftIssue::InvalidZone),
        Some(Rejection::Density) => Some(TaskDraftIssue::TooComplex),
        Some(Rejection::Other) => Some(if draft.timing.frequency == FrequencyPreset::Advanced {
            TaskDraftIssue::InvalidRule
        } else {
            TaskDraftIssue::InvalidTime
        }),
    }
}

/// Only meaningful field changes enter the CAS edit; untouched timing is never
/// rewritten.
pub fn task_draft_patch(
    draft: &TaskEditorDraft,
    original: &ScheduleCatalogEntry,
    interval_from_now: bool,
) -> SchedulePatch {
    let seeded = task_draft(original);
    // The oracle compares the default `timingFromDraft(draft)` projection for
    // change detection and only passes `intervalFromNow` when constructing the
    // written timing. This keeps content-only edits on legacy timing stable.
    let timing_changed =
        timing_from_draft(&draft.timing, false) != timing_from_draft(&seeded.timing, false);
    let target_changed = draft.target != seeded.target
        || draft.session_id != seeded.session_id
        || draft.cwd != seeded.cwd;
    SchedulePatch {
        title: (draft.title.trim() != seeded.title.trim()).then(|| draft.title.trim().to_owned()),
        prompt: (draft.prompt.trim() != seeded.prompt.trim())
            .then(|| draft.prompt.trim().to_owned()),
        timing: timing_changed.then(|| timing_from_draft(&draft.timing, interval_from_now)),
        target: target_changed.then(|| draft_target(draft, Some(original))),
        active: None,
    }
}

/// Reapply changed field groups only after the user chooses to review a newer
/// revision. Groups are all-or-nothing: timing fields together, title alone,
/// prompt alone, and target/session/cwd together.
pub fn reapply_task_draft(
    draft: &TaskEditorDraft,
    latest: &ScheduleCatalogEntry,
    changes: &SchedulePatch,
) -> TaskEditorDraft {
    let latest_draft = task_draft(latest);
    TaskEditorDraft {
        timing: if changes.timing.is_none() {
            latest_draft.timing
        } else {
            draft.timing.clone()
        },
        title: if changes.title.is_none() {
            latest_draft.title
        } else {
            draft.title.clone()
        },
        prompt: if changes.prompt.is_none() {
            latest_draft.prompt
        } else {
            draft.prompt.clone()
        },
        target: if changes.target.is_none() {
            latest_draft.target
        } else {
            draft.target
        },
        session_id: if changes.target.is_none() {
            latest_draft.session_id
        } else {
            draft.session_id.clone()
        },
        cwd: if changes.target.is_none() {
            latest_draft.cwd
        } else {
            draft.cwd.clone()
        },
    }
}

/// Resolve the explicit destination, preserving an existing preset when the
/// project is unchanged.
pub fn draft_target(
    draft: &TaskEditorDraft,
    original: Option<&ScheduleCatalogEntry>,
) -> ScheduleTargetRequest {
    if draft.target == DraftTargetKind::Session {
        return ScheduleTargetRequest::Session {
            session_id: draft.session_id.clone(),
        };
    }
    let previous = original.and_then(|entry| match &entry.target {
        ScheduleTarget::Session { .. } => None,
        ScheduleTarget::NewOnce { create, .. } | ScheduleTarget::New { create } => Some(create),
    });
    let create = ScheduleSessionCreateSpec {
        cwd: (!draft.cwd.is_empty()).then(|| draft.cwd.clone()),
        agent_preset: if previous
            .and_then(|create| create.cwd.as_deref())
            .unwrap_or("")
            == draft.cwd
        {
            previous.and_then(|create| create.agent_preset.clone())
        } else {
            None
        },
    };
    match draft.target {
        DraftTargetKind::NewOnce => ScheduleTargetRequest::NewOnce {
            create: Some(create),
        },
        DraftTargetKind::New => ScheduleTargetRequest::New {
            create: Some(create),
        },
        DraftTargetKind::Session => unreachable!("session returned above"),
    }
}

/// Form-level gestures owned by integration. They are deliberately granular —
/// one gesture per oracle control — so native focus and popover behavior can
/// reproduce the React event ordering without knowing application services.
#[derive(Clone, Debug, PartialEq)]
pub enum TaskEditorGesture {
    Title(String),
    Prompt(String),
    Target(DraftTargetKind),
    Project(String),
    Frequency(String),
    Interval(u32),
    ToggleWeekday(u32),
    MonthDay(u32),
    OpenDate,
    OpenClock,
    PickDate(String),
    PickClock(String),
    Zone(String),
    CustomRule(String),
    ClosePickers,
}

pub type TaskEditorDispatch = Rc<dyn Fn(TaskEditorGesture, &mut Window, &mut App)>;

fn editor_row_label(text: String, cx: &App) -> Div {
    dsh_ui_prelude::div()
        .flex_none()
        .w(px(120.))
        .py(px(7.))
        .text_size(px(14.))
        .line_height(px(22.4))
        .text_color(cx.theme().palette.alias_label_primary)
        .child(text)
}

fn editor_row(
    id: impl Into<ElementId>,
    label: String,
    control: impl IntoElement,
    last: bool,
    cx: &App,
) -> Stateful<Div> {
    let p = cx.theme().palette;
    let mut row = dsh_ui_prelude::div()
        .id(id)
        .flex()
        .w_full()
        .items_center()
        .justify_between()
        .gap(px(12.));
    if !last {
        row = row.border_b(px(0.5)).border_color(p.alias_border_l3);
    }
    row.child(editor_row_label(label, cx)).child(control)
}

fn picker_trigger(
    id: impl Into<ElementId>,
    value: String,
    glyph: &'static str,
    gesture: TaskEditorGesture,
    disabled: bool,
    dispatch: &TaskEditorDispatch,
    cx: &App,
) -> impl IntoElement {
    let p = cx.theme().palette;
    let click = dispatch.clone();
    let mut control = dsh_ui_prelude::div()
        .id(id)
        .flex()
        .items_center()
        .justify_end()
        .gap(px(6.))
        .px(px(8.))
        .py(px(5.))
        .rounded(px(radius::MD))
        .text_size(px(14.))
        .line_height(px(22.4))
        .text_color(p.alias_label_primary)
        .child(value)
        .child(icon(glyph).size(16.).color(p.alias_label_tertiary));
    if disabled {
        control = control.opacity(0.45);
    } else {
        control = control
            .cursor_pointer()
            .tab_index(0)
            .focus_ring(cx)
            .hover(move |style| style.bg(p.alias_interactive_bg_hover))
            .on_click(move |_: &ClickEvent, window, cx| click(gesture.clone(), window, cx));
    }
    control
}

/// Render the timing section shared by creation and editing. Text fields,
/// select menus, the zone selector and the picker overlays are integration
/// entities; this adapter preserves the oracle's row order, visibility rules,
/// dimensions and control states and emits their exact semantic gestures.
pub fn render_task_editor_fields(
    id_prefix: &str,
    draft: &TaskEditorDraft,
    projects: &ProjectChoices,
    disabled: bool,
    held: bool,
    original: Option<&ScheduleCatalogEntry>,
    dispatch: &TaskEditorDispatch,
    t: &dyn Translate,
    cx: &App,
) -> Div {
    let p = cx.theme().palette;
    let clock = if draft.timing.frequency == FrequencyPreset::Daily {
        format!("{}:00", draft.timing.daily_time)
    } else {
        draft
            .timing
            .start
            .get(11..)
            .unwrap_or("00:00:00")
            .to_owned()
    };
    let weekdays_preset = draft.timing.frequency == FrequencyPreset::Weekly
        && draft.timing.weekdays.len() == 5
        && [1, 2, 3, 4, 5]
            .iter()
            .all(|day| draft.timing.weekdays.contains(day));
    let frequency_value = if weekdays_preset {
        "weekdays"
    } else {
        draft.timing.frequency.as_str()
    };
    let current_session_id = match original.map(|entry| &entry.target) {
        Some(ScheduleTarget::Session { session_id }) => session_id.as_str(),
        _ => "",
    };

    let mut root = dsh_ui_prelude::div()
        .flex()
        .flex_col()
        .gap(px(20.))
        .min_w_0()
        .text_size(px(14.))
        .line_height(px(22.4))
        .text_color(p.alias_label_primary);
    if held {
        root = root.opacity(0.72);
    }

    // Name and instruction are rendered as native input shells here; integration
    // replaces their static text children with ComposerInput entities while
    // retaining the same labels, placeholders, max length and change gestures.
    for (name, label, value, placeholder, multiline) in [
        (
            "title",
            t.t0("detail.name"),
            draft.title.clone(),
            t.t0("detail.namePlaceholder"),
            false,
        ),
        (
            "prompt",
            t.t0("detail.instruction"),
            draft.prompt.clone(),
            t.t0("detail.instructionPlaceholder"),
            true,
        ),
    ] {
        let shown = if value.is_empty() {
            placeholder
        } else {
            value.clone()
        };
        let mut input = dsh_ui_prelude::div()
            .min_h(px(if multiline { 66. } else { 36. }))
            .px(px(10.))
            .py(px(if multiline { 8. } else { 7. }))
            .rounded(px(radius::MD))
            .border(px(0.5))
            .border_color(p.alias_border_l3)
            .text_color(if value.is_empty() {
                p.alias_label_secondary
            } else {
                p.alias_label_primary
            })
            .child(shown);
        if disabled {
            input = input.opacity(0.45);
        }
        root = root.child(
            dsh_ui_prelude::div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(label)
                .child(input),
        );
        let _id = format!("{id_prefix}-{name}");
    }

    let mut destination_rows = dsh_ui_prelude::div()
        .flex()
        .flex_col()
        .min_w_0()
        .px(px(12.))
        .rounded(px(radius::LG))
        .border(px(0.5))
        .border_color(p.alias_border_l3);
    let target_label = match draft.target {
        DraftTargetKind::Session => t.t0("host.currentConversation"),
        DraftTargetKind::NewOnce => t.t0("host.targetNewOnce"),
        DraftTargetKind::New => t.t0("host.targetNew"),
    };
    destination_rows = destination_rows.child(editor_row(
        ElementId::Name(format!("{id_prefix}-target").into()),
        t.t0("host.target"),
        picker_trigger(
            ElementId::Name(format!("{id_prefix}-target-trigger").into()),
            target_label,
            "chevron-down-outline",
            TaskEditorGesture::Target(draft.target),
            disabled,
            dispatch,
            cx,
        ),
        draft.target == DraftTargetKind::Session,
        cx,
    ));
    if draft.target != DraftTargetKind::Session {
        let current = projects
            .items
            .iter()
            .find(|choice| choice.value == draft.cwd)
            .map(|choice| choice.label.clone())
            .unwrap_or_else(|| {
                if draft.cwd.is_empty() {
                    t.t0("host.ungrouped")
                } else {
                    draft.cwd.clone()
                }
            });
        destination_rows = destination_rows.child(editor_row(
            ElementId::Name(format!("{id_prefix}-project").into()),
            t.t0("host.project"),
            picker_trigger(
                ElementId::Name(format!("{id_prefix}-project-trigger").into()),
                current,
                "chevron-down-outline",
                TaskEditorGesture::Project(draft.cwd.clone()),
                disabled,
                dispatch,
                cx,
            ),
            true,
            cx,
        ));
    }
    root = root.child(destination_rows);

    let mut rule_rows = dsh_ui_prelude::div()
        .flex()
        .flex_col()
        .min_w_0()
        .px(px(12.))
        .rounded(px(radius::LG))
        .border(px(0.5))
        .border_color(p.alias_border_l3);
    let frequency_label_key = match frequency_value {
        "weekdays" => "rule.weekdays",
        "daily" => "rule.daily",
        "hourly" => "rule.everyHours",
        "minutely" => "rule.everyMinutes",
        "monthly" => "host.frequency.monthly",
        "once" => "rule.once",
        "advanced" => "host.frequency.advanced",
        _ => "rule.weekly",
    };
    let mut row_index = 0;
    let row_count =
        1 + usize::from(!matches!(
            draft.timing.frequency,
            FrequencyPreset::Once | FrequencyPreset::Advanced
        )) + usize::from(draft.timing.frequency == FrequencyPreset::Weekly)
            + usize::from(draft.timing.frequency == FrequencyPreset::Monthly)
            + usize::from(draft.timing.frequency == FrequencyPreset::Once)
            + usize::from(!matches!(
                draft.timing.frequency,
                FrequencyPreset::Advanced | FrequencyPreset::Minutely | FrequencyPreset::Hourly
            ))
            + usize::from(
                draft.timing.frequency != FrequencyPreset::Advanced
                    || !draft.timing.rrule.trim().is_empty()
                        && !draft.timing.rrule.trim_start().starts_with("DTSTART"),
            );
    macro_rules! add_rule_row {
        ($row:expr) => {{
            row_index += 1;
            rule_rows = rule_rows.child($row);
        }};
    }
    add_rule_row!(editor_row(
        ElementId::Name(format!("{id_prefix}-frequency").into()),
        t.t0("rule.repeat"),
        picker_trigger(
            ElementId::Name(format!("{id_prefix}-frequency-trigger").into()),
            t.t0(frequency_label_key),
            "chevron-down-outline",
            TaskEditorGesture::Frequency(frequency_value.to_owned()),
            disabled,
            dispatch,
            cx,
        ),
        row_index == row_count,
        cx,
    ));
    if !matches!(
        draft.timing.frequency,
        FrequencyPreset::Once | FrequencyPreset::Advanced
    ) {
        let value = draft.timing.interval.clone();
        add_rule_row!(editor_row(
            ElementId::Name(format!("{id_prefix}-interval").into()),
            t.t0("host.interval"),
            picker_trigger(
                ElementId::Name(format!("{id_prefix}-interval-trigger").into()),
                value,
                "chevron-down-outline",
                TaskEditorGesture::Interval(draft.timing.interval.parse().unwrap_or(1)),
                disabled,
                dispatch,
                cx,
            ),
            row_index == row_count,
            cx,
        ));
    }
    if draft.timing.frequency == FrequencyPreset::Weekly {
        let mut days = dsh_ui_prelude::div().flex().items_center().gap(px(2.));
        for day in 1..=7u32 {
            let selected = draft.timing.weekdays.contains(&day);
            let click = dispatch.clone();
            let label = t.t(
                "rule.weekdayOption",
                &[(
                    "weekday",
                    t.t0(match day {
                        1 => "frequency.weekday.1",
                        2 => "frequency.weekday.2",
                        3 => "frequency.weekday.3",
                        4 => "frequency.weekday.4",
                        5 => "frequency.weekday.5",
                        6 => "frequency.weekday.6",
                        _ => "frequency.weekday.7",
                    }),
                )],
            );
            let mut chip = dsh_ui_prelude::div()
                .id(ElementId::Name(format!("{id_prefix}-weekday-{day}").into()))
                .flex()
                .items_center()
                .justify_center()
                .size(px(28.))
                .rounded(px(radius::SM))
                .text_size(px(12.))
                .cursor_pointer()
                .child(label)
                .on_click(move |_: &ClickEvent, window, cx| {
                    click(TaskEditorGesture::ToggleWeekday(day), window, cx)
                });
            chip = if selected {
                chip.bg(p.alias_button_ghost_active_fill)
                    .border(px(1.))
                    .border_color(p.alias_button_ghost_active_border)
            } else {
                chip.text_color(p.alias_label_secondary)
            };
            days = days.child(chip);
        }
        add_rule_row!(editor_row(
            ElementId::Name(format!("{id_prefix}-weekdays").into()),
            t.t0("rule.weekday"),
            days,
            row_index == row_count,
            cx,
        ));
    }
    if draft.timing.frequency == FrequencyPreset::Monthly {
        add_rule_row!(editor_row(
            ElementId::Name(format!("{id_prefix}-monthday").into()),
            t.t0("host.monthDay"),
            picker_trigger(
                ElementId::Name(format!("{id_prefix}-monthday-trigger").into()),
                draft.timing.month_day.to_string(),
                "chevron-down-outline",
                TaskEditorGesture::MonthDay(draft.timing.month_day),
                disabled,
                dispatch,
                cx,
            ),
            row_index == row_count,
            cx,
        ));
    }
    if draft.timing.frequency == FrequencyPreset::Once {
        add_rule_row!(editor_row(
            ElementId::Name(format!("{id_prefix}-date").into()),
            t.t0("timing.date"),
            picker_trigger(
                ElementId::Name(format!("{id_prefix}-date-trigger").into()),
                draft.timing.start.get(..10).unwrap_or("").replace('-', "/"),
                "calendar-outline",
                TaskEditorGesture::OpenDate,
                disabled,
                dispatch,
                cx,
            ),
            row_index == row_count,
            cx,
        ));
    }
    if !matches!(
        draft.timing.frequency,
        FrequencyPreset::Advanced | FrequencyPreset::Minutely | FrequencyPreset::Hourly
    ) {
        add_rule_row!(editor_row(
            ElementId::Name(format!("{id_prefix}-time").into()),
            t.t0("timing.time"),
            picker_trigger(
                ElementId::Name(format!("{id_prefix}-time-trigger").into()),
                clock.clone(),
                "clock-outline",
                TaskEditorGesture::OpenClock,
                disabled,
                dispatch,
                cx,
            ),
            row_index == row_count,
            cx,
        ));
    }
    let show_zone = draft.timing.frequency != FrequencyPreset::Advanced
        || !draft.timing.rrule.trim().is_empty()
            && !draft.timing.rrule.trim_start().starts_with("DTSTART");
    if show_zone {
        add_rule_row!(editor_row(
            ElementId::Name(format!("{id_prefix}-zone").into()),
            t.t0("timing.zone"),
            picker_trigger(
                ElementId::Name(format!("{id_prefix}-zone-trigger").into()),
                draft.timing.time_zone.clone(),
                "chevron-down-outline",
                TaskEditorGesture::Zone(draft.timing.time_zone.clone()),
                disabled,
                dispatch,
                cx,
            ),
            row_index == row_count,
            cx,
        ));
    }

    root = root.child(
        dsh_ui_prelude::div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(t.t0("rule.title"))
            .child(rule_rows),
    );

    if draft.timing.frequency == FrequencyPreset::Advanced {
        let mut advanced = dsh_ui_prelude::div().flex().flex_col().gap(px(8.));
        if let Some(original) = original {
            if !matches!(
                original.record,
                ScheduleRecord::RRule(_) | ScheduleRecord::Cron(_)
            ) && draft.timing.rrule.is_empty()
            {
                advanced = advanced.child(
                    crate::units::u148a::schedule_format::format_schedule_frequency(
                        &original.record,
                        t,
                        None,
                    ),
                );
            }
        }
        advanced = advanced.child(t.t0("host.customRule")).child(
            dsh_ui_prelude::div()
                .min_h(px(88.))
                .px(px(10.))
                .py(px(8.))
                .rounded(px(radius::MD))
                .border(px(0.5))
                .border_color(p.alias_border_l3)
                .text_color(if draft.timing.rrule.is_empty() {
                    p.alias_label_secondary
                } else {
                    p.alias_label_primary
                })
                .child(if draft.timing.rrule.is_empty() {
                    String::new()
                } else {
                    draft.timing.rrule.clone()
                }),
        );
        root = root.child(advanced);
    }

    // Keep these oracle-derived values visibly consumed by the adapter: they are
    // inputs to the destination menu integration and must not drift out of the
    // render contract merely because the overlay is owned one layer up.
    let _destination_session = current_session_id;
    let _frequency_items = [
        ("weekly", t.t0("rule.weekly")),
        ("weekdays", t.t0("rule.weekdays")),
        ("daily", t.t0("rule.daily")),
        ("hourly", t.t0("rule.everyHours")),
        ("minutely", t.t0("rule.everyMinutes")),
        ("monthly", t.t0("host.frequency.monthly")),
        ("once", t.t0("rule.once")),
        ("advanced", t.t0("host.frequency.advanced")),
    ];
    root
}

/// Pure frequency-change transition from the Repeat menu.
pub fn change_frequency(
    draft: &TaskEditorDraft,
    value: &str,
    original_is_new: bool,
) -> TaskEditorDraft {
    let frequency = match value {
        "weekdays" => FrequencyPreset::Weekly,
        "minutely" => FrequencyPreset::Minutely,
        "hourly" => FrequencyPreset::Hourly,
        "daily" => FrequencyPreset::Daily,
        "weekly" => FrequencyPreset::Weekly,
        "monthly" => FrequencyPreset::Monthly,
        "advanced" => FrequencyPreset::Advanced,
        _ => FrequencyPreset::Once,
    };
    let mut next = draft.clone();
    next.timing.frequency = frequency;
    if value == "weekdays" {
        next.timing.weekdays = vec![1, 2, 3, 4, 5];
    }
    if frequency == FrequencyPreset::Advanced {
        next.timing.rrule = rrule_from_draft(&draft.timing, original_is_new);
    }
    next
}

/// Destination menu transition. Choosing the current linked session seeds its
/// id and clears the project; leaving a session seeds the default project.
pub fn change_target(
    draft: &TaskEditorDraft,
    target: DraftTargetKind,
    current_session_id: &str,
    default_cwd: &str,
) -> TaskEditorDraft {
    let mut next = draft.clone();
    next.target = target;
    next.session_id = if target == DraftTargetKind::Session {
        current_session_id.to_owned()
    } else {
        draft.session_id.clone()
    };
    next.cwd = if target == DraftTargetKind::Session {
        String::new()
    } else if draft.target == DraftTargetKind::Session {
        default_cwd.to_owned()
    } else {
        draft.cwd.clone()
    };
    next
}

/// Toggle one ISO weekday and keep the list sorted ascending.
pub fn toggle_weekday(draft: &TaskEditorDraft, day: u32) -> TaskEditorDraft {
    let mut next = draft.clone();
    if next.timing.weekdays.contains(&day) {
        next.timing.weekdays.retain(|value| *value != day);
    } else {
        next.timing.weekdays.push(day);
        next.timing.weekdays.sort_unstable();
    }
    next
}

/// Apply a date pick exactly as the row does: keep the currently staged clock.
pub fn apply_date_pick(draft: &TaskEditorDraft, date: &str) -> TaskEditorDraft {
    let clock = if draft.timing.frequency == FrequencyPreset::Daily {
        format!("{}:00", draft.timing.daily_time)
    } else {
        draft
            .timing
            .start
            .get(11..)
            .unwrap_or("00:00:00")
            .to_owned()
    };
    let mut next = draft.clone();
    next.timing.start = format!("{date}T{clock}");
    next
}

/// Apply a clock pick exactly as the row does.
pub fn apply_clock_pick(draft: &TaskEditorDraft, time: &str) -> TaskEditorDraft {
    let mut next = draft.clone();
    if draft.timing.frequency == FrequencyPreset::Daily {
        next.timing.daily_time = time.get(..5).unwrap_or(time).to_owned();
    } else {
        let date = next
            .timing
            .start
            .get(..10)
            .unwrap_or("0000-01-01")
            .to_owned();
        next.timing.start = format!("{date}T{time}");
    }
    next
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u148a::model::{
        AtScheduleRecord, CatalogStatus, RRuleScheduleRecord, ScheduleRecord,
    };

    fn entry() -> ScheduleCatalogEntry {
        ScheduleCatalogEntry {
            record: ScheduleRecord::RRule(RRuleScheduleRecord {
                id: "task-1".into(),
                title: "Digest".into(),
                prompt: "Summarize".into(),
                rrule: "DTSTART;TZID=UTC:20990105T090000\nRRULE:FREQ=WEEKLY;INTERVAL=1;BYDAY=MO"
                    .into(),
                scheduled_at: "2099-01-05T09:00:00.000Z".into(),
            }),
            target: ScheduleTarget::NewOnce {
                session_id: "reserved".into(),
                create: ScheduleSessionCreateSpec {
                    cwd: Some("/repo".into()),
                    agent_preset: Some("default".into()),
                },
            },
            involved_session_ids: vec![],
            status: CatalogStatus::Active,
            created_at: None,
            updated_at: Some("2098-01-01T00:00:00.000Z".into()),
            execution_active: None,
            delivery_floor_ends_at: None,
            last_delivery: None,
            ended_reason: None,
        }
    }

    #[test]
    fn project_choices_labels_default_and_prefers_it() {
        let choices = project_choices(
            &[
                WorkspaceChoiceInput {
                    title: "alpha".into(),
                    path: "/alpha".into(),
                },
                WorkspaceChoiceInput {
                    title: DEFAULT_WORKSPACE_DIRECTORY.into(),
                    path: "/default".into(),
                },
            ],
            "Default workspace",
        );
        assert_eq!(choices.default_cwd, "/default");
        assert_eq!(choices.items[1].label, "Default workspace");
        assert_eq!(choices.items[0].label, "alpha");
    }

    #[test]
    fn draft_target_preserves_preset_only_for_unchanged_project() {
        let original = entry();
        let draft = task_draft(&original);
        let target = draft_target(&draft, Some(&original));
        assert!(matches!(
            target,
            ScheduleTargetRequest::NewOnce {
                create: Some(ScheduleSessionCreateSpec {
                    cwd: Some(_),
                    agent_preset: Some(_)
                })
            }
        ));
        let moved = TaskEditorDraft {
            cwd: "/other".into(),
            ..draft
        };
        let target = draft_target(&moved, Some(&original));
        assert!(matches!(
            target,
            ScheduleTargetRequest::NewOnce {
                create: Some(ScheduleSessionCreateSpec {
                    agent_preset: None,
                    ..
                })
            }
        ));
    }

    #[test]
    fn validation_order_and_specific_failures_match() {
        let mut draft = task_draft(&entry());
        draft.timing.frequency = FrequencyPreset::Weekly;
        draft.timing.weekdays.clear();
        assert_eq!(
            task_draft_issue(&draft, None),
            Some(TaskDraftIssue::RequiredWeekday)
        );
        draft.timing.weekdays = vec![1];
        draft.timing.interval = "0".into();
        assert_eq!(
            task_draft_issue(&draft, None),
            Some(TaskDraftIssue::InvalidInterval)
        );
        draft.timing.interval = "9007199254740992".into();
        assert_eq!(
            task_draft_issue(&draft, None),
            Some(TaskDraftIssue::InvalidInterval)
        );
        draft.timing.interval = "1".into();
        draft.title = "x".repeat(121);
        assert_eq!(
            task_draft_issue(&draft, None),
            Some(TaskDraftIssue::InvalidTitle)
        );
    }

    #[test]
    fn content_only_edit_does_not_rewrite_timing() {
        let original = entry();
        let mut draft = task_draft(&original);
        draft.title = "Renamed".into();
        let patch = task_draft_patch(&draft, &original, true);
        assert_eq!(patch.title.as_deref(), Some("Renamed"));
        assert!(patch.timing.is_none());
        assert!(patch.target.is_none());
        assert_eq!(task_draft_issue(&draft, Some(&patch)), None);
    }

    #[test]
    fn reapply_keeps_changed_groups_and_adopts_untouched_remote_groups() {
        let original = entry();
        let mut latest = entry();
        latest.record = ScheduleRecord::At(AtScheduleRecord {
            id: "task-1".into(),
            title: "Remote title".into(),
            prompt: "Remote prompt".into(),
            scheduled_at: "2099-01-06T09:00:00.000Z".into(),
        });
        let mut draft = task_draft(&original);
        draft.title = "Local title".into();
        let patch = SchedulePatch {
            title: Some("Local title".into()),
            ..SchedulePatch::default()
        };
        let reapplied = reapply_task_draft(&draft, &latest, &patch);
        assert_eq!(reapplied.title, "Local title");
        assert_eq!(reapplied.prompt, "Remote prompt");
        assert!(matches!(reapplied.timing.frequency, FrequencyPreset::Once));
    }
    #[test]
    fn title_limit_counts_utf16_units_and_target_change_seeds_fields() {
        let mut draft = task_draft(&entry());
        draft.title = "a".repeat(119) + "😀";
        assert_eq!(
            task_draft_issue(&draft, None),
            Some(TaskDraftIssue::InvalidTitle)
        );
        draft.title = "a".repeat(120);
        assert_ne!(
            task_draft_issue(&draft, None),
            Some(TaskDraftIssue::InvalidTitle)
        );
        let session = change_target(&draft, DraftTargetKind::Session, "session-1", "/default");
        assert_eq!(session.session_id, "session-1");
        assert_eq!(session.cwd, "");
        let manual = change_target(&session, DraftTargetKind::NewOnce, "session-1", "/default");
        assert_eq!(manual.cwd, "/default");
    }

    #[test]
    fn weekday_toggle_sorts_and_removes() {
        let mut draft = task_draft(&entry());
        draft.timing.weekdays = vec![5, 1];
        assert_eq!(toggle_weekday(&draft, 3).timing.weekdays, [1, 3, 5]);
        assert_eq!(toggle_weekday(&draft, 5).timing.weekdays, [1]);
    }
}
