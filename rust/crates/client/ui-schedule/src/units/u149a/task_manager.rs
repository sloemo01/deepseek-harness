//! Task-manager catalog filtering, empty-state selection, clear-ended state,
//! and the native list-pane render adapter.

use std::rc::Rc;

use dsh_ui_prelude::{
    ActiveTheme, FocusRing,
    gpui::{App, ClickEvent, Div, ElementId, Window, prelude::*},
    icon,
    metrics::radius,
    px,
};

use dsh_util_text_search::units::u078a::{SearchKeys, TextSearchIndex};

use crate::units::u148a::model::{CatalogStatus, ScheduleCatalogEntry, ScheduleId};
use crate::units::u148a::schedule_format::{
    FrequencyZone, format_schedule_frequency, next_run_parts,
};
use crate::units::u148a::task_record::{TaskView, task_session_id};
use crate::units::u148a::text::Translate;

/// One status tab; the oracle's first tab is the untranslated discriminant
/// `active`, so serialization uses the wire spelling.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum StatusFilter {
    Active,
    Paused,
    Ended,
    #[default]
    All,
}

impl StatusFilter {
    pub const ALL: [Self; 4] = [Self::Active, Self::Paused, Self::Ended, Self::All];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Paused => "paused",
            Self::Ended => "ended",
            Self::All => "all",
        }
    }

    pub fn matches(self, status: CatalogStatus) -> bool {
        self == Self::All
            || matches!(
                (self, status),
                (Self::Active, CatalogStatus::Active)
                    | (Self::Paused, CatalogStatus::Paused)
                    | (Self::Ended, CatalogStatus::Ended)
            )
    }
}

/// Displayed search fields: fuzzy task name, substring reusable target id and
/// prompt. Preparation, Unicode folding, term conjunction, tiering, and stable
/// ordering are delegated to the migrated `util/text-search` implementation.
pub struct TaskSearchIndex {
    inner: TextSearchIndex<ScheduleCatalogEntry>,
}

impl TaskSearchIndex {
    /// Build in display order: selected status, ascending parsed next target.
    /// Keys exactly mirror the oracle: fuzzy task name; substring target
    /// Session id and prompt.
    pub fn build(records: &[ScheduleCatalogEntry], status_filter: StatusFilter) -> Self {
        let mut filtered: Vec<ScheduleCatalogEntry> = records
            .iter()
            .filter(|record| status_filter.matches(record.status))
            .cloned()
            .collect();
        filtered.sort_by(|left, right| {
            crate::units::u148a::cron::parse_instant_ms_lenient(
                &TaskView { entry: left }.next_run_at(),
            )
            .cmp(&crate::units::u148a::cron::parse_instant_ms_lenient(
                &TaskView { entry: right }.next_run_at(),
            ))
        });
        Self {
            inner: TextSearchIndex::new(filtered, |entry| SearchKeys {
                fuzzy: vec![Some(task_name(entry))],
                substring: vec![
                    task_session_id(&entry.target, entry.last_delivery.as_ref()).map(str::to_owned),
                    Some(record_prompt(entry)),
                ],
            }),
        }
    }

    /// Search the prepared rows. An empty query returns the full display order;
    /// ranking and normalization are the shared `util/text-search` migration.
    pub fn search(&self, query: &str) -> Vec<ScheduleCatalogEntry> {
        self.inner.search(query).into_iter().cloned().collect()
    }
}

/// Title fallback used across rows and confirmations.
pub fn task_name(entry: &ScheduleCatalogEntry) -> String {
    let title = entry.title().trim();
    if title.is_empty() {
        entry.id().to_owned()
    } else {
        entry.title().to_owned()
    }
}

fn record_prompt(entry: &ScheduleCatalogEntry) -> String {
    match &entry.record {
        crate::units::u148a::model::ScheduleRecord::After(record) => record.prompt.clone(),
        crate::units::u148a::model::ScheduleRecord::At(record) => record.prompt.clone(),
        crate::units::u148a::model::ScheduleRecord::Every(record) => record.prompt.clone(),
        crate::units::u148a::model::ScheduleRecord::Daily(record) => record.prompt.clone(),
        crate::units::u148a::model::ScheduleRecord::Weekly(record) => record.prompt.clone(),
        crate::units::u148a::model::ScheduleRecord::Cron(record) => record.prompt.clone(),
        crate::units::u148a::model::ScheduleRecord::RRule(record) => record.prompt.clone(),
    }
}

/// Which empty heading is displayed.
pub fn empty_title(search: &str, filter: StatusFilter) -> &'static str {
    if !search.trim().is_empty() {
        "list.noMatches"
    } else {
        match filter {
            StatusFilter::Paused => "list.emptyPaused",
            StatusFilter::Ended => "list.emptyInactive",
            StatusFilter::Active => "list.emptyActive",
            StatusFilter::All => "list.empty",
        }
    }
}

/// Whether recommendation cards spread below an empty list.
pub fn show_recommendations(
    status_ready: bool,
    row_count: usize,
    search: &str,
    filter: StatusFilter,
) -> bool {
    status_ready
        && row_count == 0
        && search.trim().is_empty()
        && matches!(filter, StatusFilter::Active | StatusFilter::All)
}

pub fn ended_count(records: &[ScheduleCatalogEntry]) -> usize {
    records
        .iter()
        .filter(|record| record.status == CatalogStatus::Ended)
        .count()
}

/// Clear-ended confirmation lifecycle, including the ignored second press.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ClearEndedState {
    pub open: bool,
    pub clearing: bool,
    pub settled: bool,
    pub focus_pending: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClearEndedEvent {
    Open,
    Cancel,
    Confirm,
    Finished,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClearEndedEffect {
    Run,
}

impl ClearEndedState {
    pub fn reduce(&mut self, event: ClearEndedEvent) -> Vec<ClearEndedEffect> {
        match event {
            ClearEndedEvent::Open => {
                self.open = true;
                self.focus_pending = true;
                Vec::new()
            }
            ClearEndedEvent::Cancel => {
                self.open = false;
                Vec::new()
            }
            ClearEndedEvent::Confirm => {
                if self.clearing {
                    return Vec::new();
                }
                self.clearing = true;
                vec![ClearEndedEffect::Run]
            }
            ClearEndedEvent::Finished => {
                self.settled = true;
                self.clearing = false;
                self.open = false;
                Vec::new()
            }
        }
    }

    /// The confirmation button stays focusable while removal runs; this
    /// predicate mirrors the oracle's `disabled` on the menu item only.
    pub fn menu_disabled(&self, catalog_ready: bool) -> bool {
        self.clearing || !catalog_ready
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum TaskManagerGesture {
    CreateMenu,
    ChatCreate,
    ManualCreate,
    Status(StatusFilter),
    Search(String),
    ClearSearch,
    ClearMenu,
    ConfirmClear,
    RetryCatalog,
    OpenTask(ScheduleId),
    CloseDetails,
    UseRecommendation(&'static str),
}

pub type TaskManagerDispatch = Rc<dyn Fn(TaskManagerGesture, &mut Window, &mut App)>;

fn filter_tab(
    filter: StatusFilter,
    active: bool,
    label: String,
    dispatch: &TaskManagerDispatch,
    cx: &App,
) -> impl IntoElement {
    let p = cx.theme().palette;
    let click = dispatch.clone();
    let mut tab = dsh_ui_prelude::div()
        .id(ElementId::Name(
            format!("filter-{}", filter.as_str()).into(),
        ))
        .flex()
        .items_center()
        .justify_center()
        .h(px(28.))
        .px(px(10.))
        .rounded(px(radius::SM))
        .cursor_pointer()
        .tab_index(0)
        .focus_ring(cx)
        .text_size(px(14.))
        .line_height(px(22.))
        .text_color(if active {
            p.alias_label_primary
        } else {
            p.alias_label_tertiary
        })
        .child(label)
        .on_click(move |_: &ClickEvent, window, cx| {
            click(TaskManagerGesture::Status(filter), window, cx)
        });
    if active {
        tab = tab.bg(p.alias_interactive_bg_hover);
    } else {
        tab = tab.hover(move |style| style.bg(p.alias_interactive_bg_hover));
    }
    tab
}

/// Render the list pane's exact toolbar/filter/row hierarchy. Detail panels,
/// menus and modals are separate integration layers; row gestures and copy are
/// the complete contract they consume.
pub fn render_task_manager_list(
    records: &[ScheduleCatalogEntry],
    status_filter: StatusFilter,
    search: &str,
    catalog_ready: bool,
    selected_id: Option<&str>,
    clearing: bool,
    now_ms: i64,
    locale: &str,
    system_zone: &str,
    dispatch: &TaskManagerDispatch,
    t: &dyn Translate,
    cx: &App,
) -> Div {
    let p = cx.theme().palette;
    let index = TaskSearchIndex::build(records, status_filter);
    let rows = index.search(search);
    let ended = ended_count(records);
    let show_recommendations =
        show_recommendations(catalog_ready, rows.len(), search, status_filter);

    let mut content = dsh_ui_prelude::div()
        .flex()
        .flex_col()
        .w_full()
        .max_w(px(1056.))
        .mx_auto()
        .px(px(24.))
        .pb(px(48.))
        .child(
            dsh_ui_prelude::div()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(16.))
                .pt(px(28.))
                .mb(px(24.))
                .child(
                    dsh_ui_prelude::div()
                        .text_size(px(20.))
                        .line_height(px(28.))
                        .font_weight(dsh_ui_prelude::gpui::FontWeight::MEDIUM)
                        .child(t.t0("title")),
                )
                .child(
                    dsh_ui_prelude::div()
                        .flex()
                        .child(
                            dsh_ui_prelude::div()
                                .id("task-create")
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .h(px(32.))
                                .px(px(12.))
                                .rounded_tl(px(radius::MD))
                                .rounded_bl(px(radius::MD))
                                .bg(p.alias_button_primary_fill)
                                .text_color(p.alias_label_on_color)
                                .text_size(px(13.))
                                .line_height(px(20.))
                                .cursor_pointer()
                                .child(icon("plus-outline").size(13.))
                                .child(t.t0("new.action"))
                                .on_click({
                                    let click = dispatch.clone();
                                    move |_: &ClickEvent, window, cx| {
                                        click(TaskManagerGesture::ChatCreate, window, cx)
                                    }
                                }),
                        )
                        .child(
                            dsh_ui_prelude::div()
                                .id("task-create-menu")
                                .flex()
                                .items_center()
                                .justify_center()
                                .size(px(32.))
                                .rounded_tr(px(radius::MD))
                                .rounded_br(px(radius::MD))
                                .bg(p.alias_button_primary_fill)
                                .text_color(p.alias_label_on_color)
                                .cursor_pointer()
                                .child(icon("chevron-down-outline").size(12.))
                                .on_click({
                                    let click = dispatch.clone();
                                    move |_: &ClickEvent, window, cx| {
                                        click(TaskManagerGesture::CreateMenu, window, cx)
                                    }
                                }),
                        ),
                ),
        );

    content = content.child(
        dsh_ui_prelude::div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(12.))
            .mb(px(14.))
            .children(StatusFilter::ALL.into_iter().map(|filter| {
                let key = if filter == StatusFilter::All {
                    "statusFilter.all".to_owned()
                } else {
                    format!("status.{}", filter.as_str())
                };
                filter_tab(filter, filter == status_filter, t.t0(&key), dispatch, cx)
                    .into_any_element()
            })),
    );

    let mut tools = dsh_ui_prelude::div()
        .flex()
        .items_center()
        .gap(px(8.))
        .mb(px(16.))
        .child(
            dsh_ui_prelude::div()
                .flex()
                .items_center()
                .flex_1()
                .h(px(36.))
                .px(px(10.))
                .gap(px(6.))
                .rounded(px(radius::MD))
                .border(px(0.5))
                .border_color(p.alias_border_l3)
                .child(
                    icon("search-outline")
                        .size(14.)
                        .color(p.alias_label_tertiary),
                )
                .child(
                    dsh_ui_prelude::div()
                        .flex_1()
                        .text_size(px(14.))
                        .line_height(px(22.))
                        .text_color(if search.is_empty() {
                            p.alias_label_secondary
                        } else {
                            p.alias_label_primary
                        })
                        .child(if search.is_empty() {
                            t.t0("search.placeholder")
                        } else {
                            search.to_owned()
                        }),
                )
                .when(!search.is_empty(), |field| {
                    let click = dispatch.clone();
                    field.child(
                        dsh_ui_prelude::div()
                            .id("task-search-clear")
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(28.))
                            .rounded(px(4.))
                            .mr(px(-6.))
                            .cursor_pointer()
                            .child(icon("close-outline").size(14.))
                            .on_click(move |_: &ClickEvent, window, cx| {
                                click(TaskManagerGesture::ClearSearch, window, cx)
                            }),
                    )
                }),
        );
    if status_filter != StatusFilter::Active && ended > 0 {
        let click = dispatch.clone();
        let mut more = dsh_ui_prelude::div()
            .id("task-clear-more")
            .flex()
            .items_center()
            .justify_center()
            .size(px(36.))
            .rounded(px(radius::MD))
            .border(px(0.5))
            .border_color(p.alias_border_l3)
            .child(icon("ellipsis-outline").size(16.));
        if clearing || !catalog_ready {
            more = more.opacity(0.4);
        } else {
            more = more
                .cursor_pointer()
                .on_click(move |_: &ClickEvent, window, cx| {
                    click(TaskManagerGesture::ClearMenu, window, cx)
                });
        }
        tools = tools.child(more);
    }
    content = content.child(tools);

    let mut list = dsh_ui_prelude::div().flex().flex_col().min_h(px(220.));
    if catalog_ready && rows.is_empty() {
        list = list.child(
            dsh_ui_prelude::div()
                .flex()
                .flex_col()
                .items_center()
                .px(px(24.))
                .py(px(42.))
                .text_center()
                .child(
                    dsh_ui_prelude::div()
                        .mb(px(14.))
                        .text_size(px(15.))
                        .child(t.t0(empty_title(search, status_filter))),
                )
                .child({
                    let click = dispatch.clone();
                    dsh_ui_prelude::div()
                        .id("task-empty-create")
                        .h(px(32.))
                        .px(px(12.))
                        .flex()
                        .items_center()
                        .rounded(px(radius::MD))
                        .border(px(0.5))
                        .border_color(p.alias_border_l3)
                        .cursor_pointer()
                        .child(t.t0("empty.action"))
                        .on_click(move |_: &ClickEvent, window, cx| {
                            click(TaskManagerGesture::ManualCreate, window, cx)
                        })
                }),
        );
    }
    if show_recommendations {
        list = list.child(
            dsh_ui_prelude::div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(t.t0("recommend.title")),
        );
    }
    let mut rows_el = dsh_ui_prelude::div().flex().flex_col().gap(px(2.));
    for record in rows {
        let next_run_at = TaskView { entry: &record }.next_run_at();
        let (absolute, relative) = next_run_parts(&next_run_at, locale, now_ms, t);
        let selected = selected_id == Some(record.id());
        let click = dispatch.clone();
        let id = record.id().to_owned();
        let mut row = dsh_ui_prelude::div()
            .id(ElementId::Name(format!("task-row-{id}").into()))
            .flex()
            .w_full()
            .items_start()
            .gap(px(12.))
            .p(px(8.))
            .rounded(px(radius::LG))
            .cursor_pointer()
            .hover(move |style| style.bg(p.alias_interactive_bg_hover))
            .on_click(move |_: &ClickEvent, window, cx| {
                click(TaskManagerGesture::OpenTask(id.clone()), window, cx)
            });
        if selected {
            row = row.bg(p.alias_interactive_bg_hover);
        }
        let mut summary = dsh_ui_prelude::div()
            .flex()
            .flex_wrap()
            .text_size(px(13.))
            .line_height(px(21.))
            .text_color(if record.status == CatalogStatus::Active {
                p.alias_label_tertiary
            } else {
                p.alias_label_caption
            });
        if record.status != CatalogStatus::Active {
            summary = summary.child(t.t0(match record.status {
                CatalogStatus::Active => "status.active",
                CatalogStatus::Paused => "status.paused",
                CatalogStatus::Ended => "status.ended",
            }));
        }
        let zone_label = |zone: &str| zone.to_owned();
        let frequency_zone = FrequencyZone {
            system: system_zone,
            label: &zone_label,
        };
        summary = summary.child(format_schedule_frequency(
            &record.record,
            t,
            Some(&frequency_zone),
        ));
        if record.status == CatalogStatus::Active {
            summary = summary.child(
                dsh_ui_prelude::div()
                    .flex()
                    .flex_wrap()
                    .gap(px(4.))
                    .child(t.t0("list.nextPrefix"))
                    .child(absolute)
                    .child(relative),
            );
        }
        row = row
            .child(
                dsh_ui_prelude::div()
                    .flex_none()
                    .w(px(16.))
                    .h(px(20.))
                    .mt(px(2.))
                    .text_color(p.alias_label_tertiary)
                    .child(icon("clock-outline").size(16.)),
            )
            .child(
                dsh_ui_prelude::div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(
                        dsh_ui_prelude::div()
                            .text_size(px(14.))
                            .line_height(px(23.))
                            .font_weight(dsh_ui_prelude::gpui::FontWeight::MEDIUM)
                            .text_color(if record.status == CatalogStatus::Active || selected {
                                p.alias_label_primary
                            } else {
                                p.alias_label_tertiary
                            })
                            .child(task_name(&record)),
                    )
                    .child(summary),
            );
        rows_el = rows_el.child(row);
    }
    list = list.child(rows_el);
    content.child(list)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u148a::model::{
        AtScheduleRecord, ScheduleRecord, ScheduleSessionCreateSpec, ScheduleTarget,
    };

    fn entry(
        id: &str,
        title: &str,
        prompt: &str,
        at: &str,
        status: CatalogStatus,
    ) -> ScheduleCatalogEntry {
        ScheduleCatalogEntry {
            record: ScheduleRecord::At(AtScheduleRecord {
                id: id.into(),
                title: title.into(),
                prompt: prompt.into(),
                scheduled_at: at.into(),
            }),
            target: ScheduleTarget::New {
                create: ScheduleSessionCreateSpec::default(),
            },
            involved_session_ids: vec![],
            status,
            created_at: None,
            updated_at: None,
            execution_active: None,
            delivery_floor_ends_at: None,
            last_delivery: None,
            ended_reason: None,
        }
    }

    #[test]
    fn rows_filter_status_then_sort_by_next_run() {
        let records = vec![
            entry(
                "late",
                "late",
                "",
                "2099-01-03T00:00:00.000Z",
                CatalogStatus::Active,
            ),
            entry(
                "paused",
                "paused",
                "",
                "2099-01-01T00:00:00.000Z",
                CatalogStatus::Paused,
            ),
            entry(
                "early",
                "early",
                "",
                "2099-01-02T00:00:00.000Z",
                CatalogStatus::Active,
            ),
        ];
        let rows = TaskSearchIndex::build(&records, StatusFilter::Active).search("");
        assert_eq!(
            rows.iter().map(|entry| entry.id()).collect::<Vec<_>>(),
            ["early", "late"]
        );
    }

    #[test]
    fn every_search_term_must_match_fuzzy_or_substring_keys() {
        let records = vec![
            entry(
                "a",
                "Compact report",
                "monthly revenue",
                "2099-01-02T00:00:00.000Z",
                CatalogStatus::Active,
            ),
            entry(
                "b",
                "Refactor build",
                "monthly revenue",
                "2099-01-02T00:00:00.000Z",
                CatalogStatus::Active,
            ),
        ];
        let index = TaskSearchIndex::build(&records, StatusFilter::All);
        assert_eq!(index.search("cpt").len(), 1);
        assert!(index.search("fab").is_empty());
        assert_eq!(index.search("compact revenue").len(), 1);
    }

    #[test]
    fn empty_copy_and_recommendations_match_filter_matrix() {
        assert_eq!(empty_title("abc", StatusFilter::All), "list.noMatches");
        assert_eq!(empty_title(" ", StatusFilter::Paused), "list.emptyPaused");
        assert_eq!(empty_title("", StatusFilter::Ended), "list.emptyInactive");
        assert!(show_recommendations(true, 0, " ", StatusFilter::Active));
        assert!(!show_recommendations(true, 0, "", StatusFilter::Ended));
    }

    #[test]
    fn clear_confirm_ignores_second_press_and_finishes_closed() {
        let mut state = ClearEndedState::default();
        state.reduce(ClearEndedEvent::Open);
        assert_eq!(
            state.reduce(ClearEndedEvent::Confirm),
            vec![ClearEndedEffect::Run]
        );
        assert!(state.reduce(ClearEndedEvent::Confirm).is_empty());
        state.reduce(ClearEndedEvent::Finished);
        assert!(!state.open);
        assert!(!state.clearing);
        assert!(state.settled);
    }
}
