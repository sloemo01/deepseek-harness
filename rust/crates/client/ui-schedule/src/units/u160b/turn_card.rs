//! Turn-tail list presentation of tasks created by `schedule_create`.

use std::rc::Rc;

use dsh_client_ui_tool::units::u127a::ToolResultNode;
use dsh_ui_prelude::gpui::prelude::*;
use dsh_ui_prelude::gpui::{AnyElement, App, div, px};

use crate::units::u148a::catalog_source::CatalogSnapshot;
use crate::units::u148a::model::ScheduleCatalogEntry;
use crate::units::u148a::text::Translate;

use super::create_card_model::schedule_create_card_model;
use super::schedule_turn::{ScheduleTurnData, select_schedule_tasks};
use super::views::{
    IdCallback, ScheduleCreateCardInput, render_schedule_create_card, turn_records_after_baseline,
};

/// Cards for one closing Turn after reconciliation against the authoritative
/// catalog. `baseline_request` is the catalog request ordinal captured when the
/// tail mounted; the composition root issues its refresh against that ordinal.
#[allow(clippy::too_many_arguments)]
pub fn render_schedule_turn_cards(
    turn_data: Option<&ScheduleTurnData>,
    turn_end_seq: Option<u64>,
    owner_seq: u64,
    catalog: &CatalogSnapshot<ScheduleCatalogEntry>,
    baseline_request: u64,
    open_task_detail: IdCallback,
    t: &dyn Translate,
    cx: &mut App,
) -> Option<AnyElement> {
    let matched = select_schedule_tasks(turn_data, turn_end_seq, owner_seq)?;
    let records = turn_records_after_baseline(catalog, baseline_request);
    let mut list = div().flex().flex_col().gap(px(10.0)).my(px(4.0));
    for block in matched.created {
        let task = schedule_create_card_model(
            &dsh_client_ui_tool::units::u127a::ToolCallBlock::Result(block.clone()),
            super::create_card_model::SCHEDULE_CREATE_TOOL,
        )
        .task;
        let current_task = match (&task, records) {
            (Some(task), Some(records)) => Some(
                records
                    .iter()
                    .find(|record| record.id() == task.id())
                    .map(|record| record.record.clone()),
            ),
            _ => None,
        };
        list = list.child(render_schedule_create_card(
            ScheduleCreateCardInput {
                model: schedule_create_card_model(
                    &dsh_client_ui_tool::units::u127a::ToolCallBlock::Result(block),
                    super::create_card_model::SCHEDULE_CREATE_TOOL,
                ),
                current_task,
                open_task_detail: open_task_detail.clone(),
            },
            t,
            cx,
        ));
    }
    Some(list.into_any_element())
}

/// A convenience adapter for consumers that already narrowed settled result nodes.
pub fn render_created_task_nodes(
    created: Vec<ToolResultNode>,
    catalog: &CatalogSnapshot<ScheduleCatalogEntry>,
    baseline_request: u64,
    open_task_detail: Rc<dyn Fn(String, &mut dsh_ui_prelude::gpui::Window, &mut App)>,
    t: &dyn Translate,
    cx: &mut App,
) -> Option<AnyElement> {
    if created.is_empty() {
        return None;
    }
    let data = ScheduleTurnData { created };
    render_schedule_turn_cards(
        Some(&data),
        None,
        u64::MAX,
        catalog,
        baseline_request,
        open_task_detail,
        t,
        cx,
    )
}
