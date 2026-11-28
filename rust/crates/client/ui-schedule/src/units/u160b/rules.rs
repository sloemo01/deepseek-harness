//! Shared rule-menu rows, time-zone choice grouping, and Host admission-limit state.

use std::collections::BTreeMap;

use dsh_prelude::async_trait;
use dsh_util_text_search::units::u078a::{SearchKeys, TextSearchIndex};
use std::rc::Rc;

use dsh_ui_prelude::gpui::prelude::*;
use dsh_ui_prelude::gpui::{AnyElement, App, Window, div, px};
use dsh_ui_prelude::metrics::radius;
use dsh_ui_prelude::{ActiveTheme, icon};

use crate::units::u148a::schedule_format::{zone_choices, zone_name};
use crate::units::u148a::text::Translate;
use crate::units::u160b::views::new_session_interval_label;

/// One menu entry in the generic task menu shape.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskMenuEntry {
    pub id: String,
    pub label: String,
    pub disabled: bool,
    pub separator: bool,
}

impl TaskMenuEntry {
    pub fn item(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            disabled: false,
            separator: false,
        }
    }

    pub fn separator(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            label: String::new(),
            disabled: true,
            separator: true,
        }
    }

    pub fn disabled(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            disabled: true,
            separator: false,
        }
    }
}

/// Render one labelled select trigger. The composition root owns the open menu;
/// this row supplies its exact button face and invokes `on_toggle`.
#[allow(clippy::too_many_arguments)]
pub fn render_rule_select_row(
    id: &'static str,
    label: String,
    current: String,
    disabled: bool,
    open: bool,
    on_toggle: Rc<dyn Fn(&mut Window, &mut App)>,
    cx: &mut App,
) -> AnyElement {
    let p = cx.theme().palette;
    let mut button = div()
        .id(id)
        .w_full()
        .min_h(px(48.0))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .border_b(px(0.5))
        .border_color(p.alias_border_l3)
        .text_size(px(14.0))
        .line_height(px(22.0))
        .text_color(if disabled {
            p.alias_label_tertiary
        } else {
            p.alias_label_primary
        });
    if !disabled {
        button = button.cursor_pointer().on_click(move |_, window, cx| {
            on_toggle(window, cx);
        });
    }
    button
        .child(div().flex_none().child(label))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(4.0))
                .min_h(px(32.0))
                .px(px(8.0))
                .rounded(px(radius::MD))
                .bg(if open {
                    p.alias_button_ghost_active_fill
                } else {
                    p.alias_interactive_bg_hover
                })
                .text_color(p.alias_label_secondary)
                .child(div().overflow_hidden().whitespace_nowrap().child(current))
                .child(icon("chevron-down-outline").size(12.0)),
        )
        .into_any_element()
}

/// Zones sharing one displayed label are one menu row; all candidate ids stay
/// attached so search picks the zone the query actually names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZoneMenuRow {
    pub id: String,
    pub label: String,
    pub zones: Vec<String>,
}

/// Build the deduplicated zone catalog in the oracle's menu order.
pub fn zone_menu_catalog(
    value: &str,
    system_zone: &str,
    inventory: Option<&[String]>,
    at: i64,
    t: &dyn Translate,
) -> Vec<ZoneMenuRow> {
    let mut rows: Vec<ZoneMenuRow> = Vec::new();
    let mut index_by_label: BTreeMap<String, usize> = BTreeMap::new();
    for zone in zone_choices(value, system_zone, at, inventory) {
        let label = zone_name(&zone, system_zone, t, at);
        if let Some(index) = index_by_label.get(&label).copied() {
            rows[index].zones.push(zone.clone());
            if zone == value {
                rows[index].id = zone;
            }
        } else {
            index_by_label.insert(label.clone(), rows.len());
            rows.push(ZoneMenuRow {
                id: zone.clone(),
                label,
                zones: vec![zone],
            });
        }
    }
    rows
}

fn zone_index(zones: &[String], label: &str) -> TextSearchIndex<String> {
    TextSearchIndex::new(zones.to_vec(), move |zone| SearchKeys {
        fuzzy: vec![Some(zone.clone()), Some(label.to_owned())],
        substring: Vec::new(),
    })
}

fn matching_zones(row: &ZoneMenuRow, query: &str) -> Vec<String> {
    zone_index(&row.zones, &row.label)
        .search(query)
        .into_iter()
        .cloned()
        .collect()
}

fn row_matches(row: &ZoneMenuRow, query: &str) -> bool {
    if query.trim().is_empty() {
        return true;
    }
    // Build the one-row form of the oracle's index so term ranking and folding
    // share the shared text-search implementation.
    let rows = vec![row.clone()];
    let index = TextSearchIndex::new(rows, |item| SearchKeys {
        fuzzy: item
            .zones
            .iter()
            .cloned()
            .chain(std::iter::once(item.label.clone()))
            .map(Some)
            .collect(),
        substring: Vec::new(),
    });
    !index.search(query).is_empty()
}

/// Project catalog/recent rows and the query into menu entries. A selected
/// zone wins within its row only when the query names no other zone in it.
pub fn zone_menu_entries(
    catalog: &[ZoneMenuRow],
    recent: &[String],
    query: &str,
    empty_id: &str,
    empty_label: &str,
    separator_id: &str,
) -> Vec<TaskMenuEntry> {
    let query = query.trim();
    let searching = !query.is_empty();
    let mut matches = Vec::new();
    for row in catalog {
        if searching && !row_matches(row, query) {
            continue;
        }
        let mut row = row.clone();
        if searching {
            let named = matching_zones(&row, query);
            if !named.is_empty() && !named.iter().any(|zone| zone == &row.id) {
                row.id = named[0].clone();
            }
        }
        matches.push(row);
    }
    let mut recent_rows: Vec<ZoneMenuRow> = Vec::new();
    if !searching {
        for zone in recent {
            if let Some(row) = catalog
                .iter()
                .find(|row| row.zones.iter().any(|z| z == zone))
            {
                if recent_rows.iter().any(|item| item.label == row.label) {
                    continue;
                }
                let mut row = row.clone();
                row.id = zone.clone();
                recent_rows.push(row);
            }
        }
    }
    let available: Vec<_> = matches
        .into_iter()
        .filter(|row| !recent_rows.iter().any(|recent| recent.label == row.label))
        .collect();
    let mut rows = if recent_rows.is_empty() {
        available
    } else if available.is_empty() {
        recent_rows
    } else {
        let mut all = recent_rows;
        all.push(ZoneMenuRow {
            id: separator_id.to_owned(),
            label: String::new(),
            zones: Vec::new(),
        });
        all.extend(available);
        all
    };
    if rows.is_empty() {
        return vec![TaskMenuEntry::disabled(empty_id, empty_label)];
    }
    rows.drain(..)
        .map(|row| {
            if row.zones.is_empty() && row.label.is_empty() {
                TaskMenuEntry::separator(row.id)
            } else {
                TaskMenuEntry::item(row.id, row.label)
            }
        })
        .collect()
}

/// Injected Host read of the effective new-Session admission interval.
#[async_trait(?Send)]
pub trait NewSessionLimitLoader {
    async fn load(&self) -> Result<Option<u64>, ()>;
}

/// Load one keyed attempt. Rejection and a missing configured value both show
/// the retryable failure state, exactly as the oracle maps them.
pub async fn load_new_session_limit(
    attempt: u64,
    loader: &dyn NewSessionLimitLoader,
) -> NewSessionLimitState {
    match loader.load().await {
        Ok(seconds) => NewSessionLimitState::settle(attempt, seconds),
        Err(()) => NewSessionLimitState::Error { attempt },
    }
}

/// State of the injected Host admission-limit read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NewSessionLimitState {
    Loading { attempt: u64 },
    Error { attempt: u64 },
    Ready { attempt: u64, seconds: u64 },
}

impl NewSessionLimitState {
    pub const fn attempt(&self) -> u64 {
        match *self {
            Self::Loading { attempt } | Self::Error { attempt } | Self::Ready { attempt, .. } => {
                attempt
            }
        }
    }

    /// Retry increments the keyed attempt and returns to loading.
    pub fn retry(&self) -> Self {
        Self::Loading {
            attempt: self.attempt() + 1,
        }
    }

    /// A missing/failed interval is a retryable failure.
    pub fn settle(attempt: u64, seconds: Option<u64>) -> Self {
        match seconds {
            Some(seconds) => Self::Ready { attempt, seconds },
            None => Self::Error { attempt },
        }
    }
}

/// Fully formatted sentence for a ready admission interval.
pub fn new_session_limit_text(seconds: u64, t: &dyn Translate) -> String {
    t.t(
        "host.newSessionInterval",
        &[("interval", new_session_interval_label(seconds, t))],
    )
}

/// Render the compact loading/error/ready admission notice.
pub fn render_new_session_limit(
    state: &NewSessionLimitState,
    on_retry: Rc<dyn Fn(&mut Window, &mut App)>,
    t: &dyn Translate,
    cx: &mut App,
) -> AnyElement {
    let p = cx.theme().palette;
    match state {
        NewSessionLimitState::Loading { .. } => div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .text_size(px(12.0))
            .line_height(px(20.0))
            .text_color(p.alias_label_secondary)
            .child(icon("loading-outline").size(12.0))
            .child(t.t0("host.limitsLoading"))
            .into_any_element(),
        NewSessionLimitState::Error { .. } => div()
            .flex()
            .items_center()
            .gap(px(9.0))
            .px(px(14.0))
            .py(px(12.0))
            .rounded(px(radius::LG))
            .bg(p.alias_bg_layer_1)
            .text_size(px(12.0))
            .line_height(px(20.0))
            .text_color(p.alias_label_secondary)
            .child(div().flex_1().child(t.t0("host.limitsError")))
            .child(
                div()
                    .id("new-session-limit-retry")
                    .px(px(8.0))
                    .py(px(3.0))
                    .rounded(px(radius::SM))
                    .border(px(0.5))
                    .border_color(p.alias_border_l2)
                    .cursor_pointer()
                    .on_click(move |_, window, cx| on_retry(window, cx))
                    .child(t.t0("list.retry")),
            )
            .into_any_element(),
        NewSessionLimitState::Ready { seconds, .. } => div()
            .text_size(px(12.0))
            .line_height(px(20.0))
            .text_color(p.alias_label_secondary)
            .child(new_session_limit_text(*seconds, t))
            .into_any_element(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows() -> Vec<ZoneMenuRow> {
        vec![
            ZoneMenuRow {
                id: "UTC".into(),
                label: "UTC".into(),
                zones: vec!["UTC".into()],
            },
            ZoneMenuRow {
                id: "America/New_York".into(),
                label: "New York".into(),
                zones: vec!["America/New_York".into(), "US/Eastern".into()],
            },
        ]
    }

    #[test]
    fn recent_rows_precede_a_separator_and_available_rows() {
        let entries = zone_menu_entries(&rows(), &["UTC".into()], "", "empty", "No", "sep");
        assert_eq!(entries[0].id, "UTC");
        assert!(entries[1].separator);
        assert_eq!(entries[2].label, "New York");
    }

    #[test]
    fn search_can_choose_another_zone_in_the_same_label_row() {
        let entries = zone_menu_entries(&rows(), &[], "eastern", "empty", "No", "sep");
        assert_eq!(entries[0].id, "US/Eastern");
    }

    #[test]
    fn empty_search_results_are_one_disabled_entry() {
        let entries = zone_menu_entries(&rows(), &[], "zzzz", "empty", "No", "sep");
        assert_eq!(entries.len(), 1);
        assert!(entries[0].disabled);
    }

    #[test]
    fn retries_rekey_loading() {
        let error = NewSessionLimitState::settle(2, None);
        assert_eq!(error.retry(), NewSessionLimitState::Loading { attempt: 3 });
    }
}
