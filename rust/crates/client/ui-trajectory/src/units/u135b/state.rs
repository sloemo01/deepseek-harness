//! Platform-neutral selection, folding, tab-history and scroll-intent state for
//! the trajectory ledger. GPUI rendering is isolated in `view.rs`.

use std::collections::{HashMap, HashSet};

use crate::units::u132a::locales::Translator;
use crate::units::u132a::model::TrajectoryTurnModel;
use crate::units::u132a::types::{TrajectoryCellKind, TrajectoryCellProps, trajectory_record_id};
use crate::units::u132a::virtual_rows::{
    TrajectoryVirtualRow, VirtualizableTrajectoryRecord, group_trajectory_virtual_rows,
};

use super::model::{
    BOTTOM_FOLLOW_THRESHOLD_PX, CallCollapseKind, DetailTab, RecordState, SelectedRequest,
    TableRecord, TrajectoryRequestNumber, TrajectoryUsage, VIRTUALIZATION_THRESHOLD,
    collapse_call_records, collapse_turn_records, detail_tabs, filter_records, flatten_records,
    index_request_boundaries, index_request_boundary_runs, index_request_numbers, request_identity,
    request_key, state_of, usage_from_assistant,
};

/// A durable record-selection request from outside the table. Object identity in
/// React becomes a monotonic generation in Rust.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct RecordSelectionRequest {
    pub index: u32,
    pub generation: u64,
}

/// Reader-position compensation needed when an older page is prepended.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct OlderLoadAnchor {
    pub history_start_seq: Option<u64>,
    pub scroll_height: f32,
    pub scroll_top: f32,
}

/// Bottom-follow and older-history scroll state independent of any toolkit.
#[derive(Clone, PartialEq, Debug)]
pub struct TrajectoryScrollState {
    pub follows_table_tail: bool,
    pub initialized: bool,
    pub ready: bool,
    pub pending_scroll_record_id: Option<String>,
    pub loading_older: bool,
    pub older_loading: bool,
    pub older_load_anchor: Option<OlderLoadAnchor>,
}

impl Default for TrajectoryScrollState {
    fn default() -> Self {
        Self {
            follows_table_tail: false,
            initialized: false,
            ready: false,
            pending_scroll_record_id: None,
            loading_older: false,
            older_loading: false,
            older_load_anchor: None,
        }
    }
}

/// Complete presentation-independent table state. External host state (the
/// collapsed sets and older paging callbacks) remains data in this snapshot, as
/// in the React props contract.
#[derive(Clone)]
pub struct TrajectoryTableState {
    pub t: Translator,
    pub request_numbers: Vec<TrajectoryRequestNumber>,
    pub turns: Vec<TrajectoryTurnModel>,
    pub streaming_cells: Vec<TrajectoryCellProps>,
    pub timeline_focus_indexes: Option<HashSet<u32>>,
    pub search_match_indexes: Option<HashSet<u32>>,
    pub history_loading: bool,
    pub older_history_loading: bool,
    pub history_start_seq: Option<u64>,
    pub has_older_records: bool,
    pub collapsed_turns: HashSet<u32>,
    pub collapsed_assistants: HashSet<String>,
    pub collapsed_tools: HashSet<String>,
    pub selected_record_id: Option<String>,
    pub selected_request: Option<SelectedRequest>,
    pub active_tab: DetailTab,
    pub code_wrapping_on_open: bool,
    pub thinking_disclosure: Option<(String, bool)>,
    pub details_width: Option<f32>,
    pub tool_request_offset: Option<f32>,
    pub tab_history: Vec<DetailTab>,
    pub applied_record_selection_generation: Option<u64>,
    pub applied_record_focus_generation: Option<u64>,
    pub scroll: TrajectoryScrollState,
}

impl TrajectoryTableState {
    pub fn new(t: Translator, turns: Vec<TrajectoryTurnModel>) -> Self {
        Self {
            t,
            request_numbers: Vec::new(),
            turns,
            streaming_cells: Vec::new(),
            timeline_focus_indexes: None,
            search_match_indexes: None,
            history_loading: false,
            older_history_loading: false,
            history_start_seq: None,
            has_older_records: false,
            collapsed_turns: HashSet::new(),
            collapsed_assistants: HashSet::new(),
            collapsed_tools: HashSet::new(),
            selected_record_id: None,
            selected_request: None,
            active_tab: DetailTab::Overview,
            code_wrapping_on_open: false,
            thinking_disclosure: None,
            details_width: None,
            tool_request_offset: None,
            tab_history: vec![DetailTab::Overview],
            applied_record_selection_generation: None,
            applied_record_focus_generation: None,
            scroll: TrajectoryScrollState::default(),
        }
    }

    pub fn all_records(&self) -> Vec<TableRecord> {
        flatten_records(&self.turns)
    }

    pub fn streaming_cells_by_index(&self) -> HashMap<u32, TrajectoryCellProps> {
        self.streaming_cells
            .iter()
            .cloned()
            .map(|cell| (cell.index, cell))
            .collect()
    }

    /// In-flight replacement by structural record index.
    pub fn current_record(&self, record: &TableRecord) -> TableRecord {
        let mut current = record.clone();
        if let Some(cell) = self
            .streaming_cells
            .iter()
            .find(|cell| cell.index == record.cell.index)
        {
            current.cell = cell.clone();
        }
        current
    }

    pub fn selected_template(&self) -> Option<TableRecord> {
        let selected_id = self.selected_record_id.as_ref()?;
        self.all_records()
            .into_iter()
            .find(|record| trajectory_record_id(&record.cell) == *selected_id)
    }

    pub fn selected(&self) -> Option<TableRecord> {
        self.selected_template()
            .map(|record| self.current_record(&record))
    }

    pub fn selected_index(&self) -> Option<u32> {
        self.selected().map(|record| record.cell.index)
    }

    pub fn request_groups(&self) -> HashSet<String> {
        self.request_numbers
            .iter()
            .map(|request| request_key(request.turn, &request.group))
            .collect()
    }

    pub fn request_boundaries(&self) -> HashMap<String, u32> {
        index_request_boundaries(&self.all_records(), &self.request_groups())
    }

    pub fn request_number_map(&self) -> HashMap<String, u32> {
        index_request_numbers(Some(&self.request_numbers))
    }

    /// Full fold/filter pipeline in exact source order: search bypasses folds;
    /// otherwise turns, assistant calls, then nested tool calls collapse.
    pub fn records(&self) -> Vec<TableRecord> {
        let all = self.all_records();
        if let Some(matches) = &self.search_match_indexes {
            return filter_records(&all, matches);
        }
        let groups = self.request_groups();
        let turn_records = if self.collapsed_turns.is_empty() {
            all
        } else {
            collapse_turn_records(&all, &self.collapsed_turns, &groups, &self.t)
        };
        let assistant_records = if self.collapsed_assistants.is_empty() {
            turn_records
        } else {
            collapse_call_records(
                &turn_records,
                &self.collapsed_assistants,
                CallCollapseKind::Assistant,
                &self.t,
            )
        };
        if self.collapsed_tools.is_empty() {
            assistant_records
        } else {
            collapse_call_records(
                &assistant_records,
                &self.collapsed_tools,
                CallCollapseKind::Tool,
                &self.t,
            )
        }
    }

    pub fn projected_virtual_rows(&self) -> Vec<TrajectoryVirtualRow> {
        group_trajectory_virtual_rows(
            self.records()
                .into_iter()
                .map(|record| VirtualizableTrajectoryRecord {
                    cell: record.cell.clone(),
                    collapsed_summary_kind: record.collapsed_summary_kind,
                })
                .collect(),
        )
    }

    pub fn virtualization_enabled(&self) -> bool {
        self.has_older_records || self.records().len() > VIRTUALIZATION_THRESHOLD
    }

    pub fn request_boundary_runs(&self) -> HashMap<u32, usize> {
        index_request_boundary_runs(&self.records(), &self.request_groups())
    }

    pub fn virtual_index_by_record_id(&self) -> HashMap<String, usize> {
        let rows = self.projected_virtual_rows();
        let records = self.records();
        let mut indexes = HashMap::new();
        for (virtual_index, row) in rows.iter().enumerate() {
            for entry in &row.entries {
                let Some(record) = records.get(entry.logical_index) else {
                    continue;
                };
                if record.collapsed_summary.is_none() {
                    indexes.insert(trajectory_record_id(&record.cell), virtual_index);
                }
            }
        }
        indexes
    }

    pub fn activate_tab(&mut self, tab: DetailTab) {
        self.tab_history.retain(|candidate| *candidate != tab);
        self.tab_history.push(tab);
        self.active_tab = tab;
    }

    pub fn clear_inspector_selection(&mut self) {
        self.selected_record_id = None;
        self.selected_request = None;
    }

    /// Select a row and restore the most recently used compatible tab.
    pub fn select_record(&mut self, index: u32) -> bool {
        self.code_wrapping_on_open = false;
        let record = self
            .all_records()
            .into_iter()
            .find(|candidate| candidate.cell.index == index);
        self.selected_request = None;
        let Some(record) = record else {
            self.selected_record_id = None;
            return false;
        };
        self.selected_record_id = Some(trajectory_record_id(&record.cell));
        let tabs = detail_tabs(&record);
        let recent = self
            .tab_history
            .iter()
            .rev()
            .copied()
            .find(|tab| tabs.iter().any(|candidate| candidate.id == *tab));
        self.active_tab = recent
            .or_else(|| tabs.first().map(|tab| tab.id))
            .unwrap_or(DetailTab::Overview);
        true
    }

    /// Apply a one-shot external selection request exactly once per generation.
    pub fn apply_record_selection(&mut self, request: RecordSelectionRequest) -> bool {
        if self.applied_record_selection_generation == Some(request.generation) {
            return false;
        }
        self.applied_record_selection_generation = Some(request.generation);
        let selected = self.select_record(request.index);
        self.scroll.pending_scroll_record_id = self
            .all_records()
            .into_iter()
            .find(|record| record.cell.index == request.index)
            .map(|record| trajectory_record_id(&record.cell));
        selected
    }

    /// Apply a focus-only request: scroll intent without changing selection.
    pub fn apply_record_focus(&mut self, request: RecordSelectionRequest) -> bool {
        if self.applied_record_focus_generation == Some(request.generation) {
            return false;
        }
        self.applied_record_focus_generation = Some(request.generation);
        self.scroll.pending_scroll_record_id = self
            .all_records()
            .into_iter()
            .find(|record| record.cell.index == request.index)
            .map(|record| trajectory_record_id(&record.cell));
        self.scroll.pending_scroll_record_id.is_some()
    }

    pub fn select_request(&mut self, request: SelectedRequest, tab: DetailTab) {
        self.selected_record_id = None;
        self.selected_request = Some(request);
        self.activate_tab(tab);
    }

    /// Toggles needed to expose a record hidden by turn/assistant/tool folds,
    /// in exactly the order the React implementation performs them.
    pub fn expansion_toggles_for(&self, target: &TableRecord) -> Vec<ExpansionToggle> {
        let mut toggles = Vec::new();
        let all = self.all_records();
        let Some(target_at) = all
            .iter()
            .position(|record| record.cell.index == target.cell.index)
        else {
            return toggles;
        };
        if let Some(turn) = target.turn {
            if self.collapsed_turns.contains(&turn) {
                toggles.push(ExpansionToggle::Turn(turn));
            }
        }
        if target.cell.kind == TrajectoryCellKind::Subtool {
            for candidate in all[..target_at].iter().rev() {
                if candidate.cell.kind == TrajectoryCellKind::Subtool {
                    continue;
                }
                if candidate.cell.kind == TrajectoryCellKind::Tool {
                    let tool_id = trajectory_record_id(&candidate.cell);
                    if self.collapsed_tools.contains(&tool_id) {
                        toggles.push(ExpansionToggle::Tool(tool_id));
                    }
                }
                break;
            }
        }
        if matches!(
            target.cell.kind,
            TrajectoryCellKind::Tool | TrajectoryCellKind::Subtool
        ) {
            for candidate in all[..target_at].iter().rev() {
                if candidate.turn != target.turn {
                    break;
                }
                if candidate.cell.kind != TrajectoryCellKind::Message {
                    continue;
                }
                let assistant_id = trajectory_record_id(&candidate.cell);
                if self.collapsed_assistants.contains(&assistant_id) {
                    toggles.push(ExpansionToggle::Assistant(assistant_id));
                }
                break;
            }
        }
        toggles
    }

    pub fn open_record_summary(&mut self, target: &TableRecord) -> Vec<ExpansionToggle> {
        let toggles = self.expansion_toggles_for(target);
        self.selected_request = None;
        self.selected_record_id = Some(trajectory_record_id(&target.cell));
        self.activate_tab(DetailTab::Overview);
        toggles
    }

    pub fn open_call_summary(&mut self, call_id: &str) -> bool {
        let Some(target) = self
            .all_records()
            .into_iter()
            .find(|record| record.cell.call_id.as_deref() == Some(call_id))
        else {
            return false;
        };
        self.open_record_summary(&target);
        true
    }

    /// Resolve a cross-view inspect target. Not found stays pending and is not
    /// acknowledged; a hit opens the record and records scroll intent.
    pub fn apply_inspect_call_id(&mut self, call_id: &str) -> bool {
        let Some(target) = flatten_records(&self.turns)
            .into_iter()
            .find(|record| record.cell.call_id.as_deref() == Some(call_id))
        else {
            return false;
        };
        self.open_record_summary(&target);
        self.scroll.pending_scroll_record_id = Some(trajectory_record_id(&target.cell));
        true
    }

    /// Consume a pending scroll target when the unfolded visible rows contain it.
    pub fn consume_pending_scroll_position(&mut self) -> Option<usize> {
        let id = self.scroll.pending_scroll_record_id.clone()?;
        let position = self.records().iter().position(|record| {
            trajectory_record_id(&record.cell) == id && record.collapsed_summary.is_none()
        })?;
        self.scroll.pending_scroll_record_id = None;
        self.scroll.follows_table_tail = false;
        Some(position)
    }

    pub fn thinking_expanded(&self) -> bool {
        if let Some((record_id, expanded)) = &self.thinking_disclosure {
            if self.selected_record_id.as_ref() == Some(record_id) {
                return *expanded;
            }
        }
        self.selected().is_some_and(|selected| {
            selected.cell.kind == TrajectoryCellKind::Message
                && selected
                    .cell
                    .thinking_detail
                    .as_deref()
                    .is_some_and(|thinking| !thinking.trim().is_empty())
        })
    }

    pub fn set_thinking_expanded(&mut self, expanded: bool) {
        if let Some(record_id) = self.selected_record_id.clone() {
            self.thinking_disclosure = Some((record_id, expanded));
        }
    }

    pub fn selected_request_info(&self) -> Option<&TrajectoryRequestNumber> {
        let selected = self.selected_request.as_ref()?;
        self.request_numbers
            .iter()
            .find(|request| request_identity(request) == selected.identity)
    }

    pub fn selected_request_records(&self) -> Vec<TableRecord> {
        let Some(info) = self.selected_request_info() else {
            return Vec::new();
        };
        self.all_records()
            .into_iter()
            .filter(|record| record.turn == info.turn && record.group == info.group)
            .map(|record| self.current_record(&record))
            .collect()
    }

    pub fn selected_request_assistant(&self) -> Option<TableRecord> {
        self.selected_request_records().into_iter().find(|record| {
            record.cell.kind == TrajectoryCellKind::Message && !record.cell.request_only
        })
    }

    pub fn selected_request_state(&self) -> Option<RecordState> {
        let info = self.selected_request_info()?;
        if let Some(status) = info.status {
            return Some(status);
        }
        let records = self.selected_request_records();
        let assistant = records.iter().find(|record| {
            record.cell.kind == TrajectoryCellKind::Message && !record.cell.request_only
        });
        if assistant
            .and_then(|record| record.cell.assistant_metrics.as_ref())
            .is_some_and(|metrics| metrics.completed_time.is_none())
        {
            return Some(RecordState::Running);
        }
        if assistant.is_none()
            && records
                .iter()
                .any(|record| state_of(record) == RecordState::Running)
        {
            return Some(RecordState::Running);
        }
        Some(RecordState::Complete)
    }

    pub fn selected_request_usage(&self) -> Option<TrajectoryUsage> {
        let info = self.selected_request_info()?;
        info.usage.or_else(|| {
            self.selected_request_assistant()
                .map(|assistant| usage_from_assistant(&assistant.cell))
        })
    }

    pub fn selected_request_cumulative_usage(&self) -> Option<TrajectoryUsage> {
        self.selected_request_info()
            .and_then(|info| info.cumulative_usage)
            .or_else(|| self.selected_request_usage())
    }

    /// Reader scrolling only: measure distance to bottom against the same 2px
    /// threshold and rearm follow mode when close enough.
    pub fn reader_scrolled(&mut self, scroll_height: f32, client_height: f32, scroll_top: f32) {
        self.scroll.follows_table_tail =
            scroll_height - client_height - scroll_top <= BOTTOM_FOLLOW_THRESHOLD_PX;
    }

    /// Whether the persistent older-history control is busy.
    pub fn older_busy(&self) -> bool {
        self.older_history_loading || self.scroll.older_loading
    }

    pub fn show_initial_loading(&self) -> bool {
        self.history_loading || !self.scroll.ready
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum ExpansionToggle {
    Turn(u32),
    Assistant(String),
    Tool(String),
}

/// Which fold kind a synthetic summary expands.
pub fn expansion_toggle_for_summary(record: &TableRecord) -> Option<ExpansionToggle> {
    match record.collapsed_summary_kind? {
        crate::units::u132a::virtual_rows::CollapsedSummaryKind::Turn => {
            record.turn.map(ExpansionToggle::Turn)
        }
        crate::units::u132a::virtual_rows::CollapsedSummaryKind::Assistant => Some(
            ExpansionToggle::Assistant(trajectory_record_id(&record.cell)),
        ),
        crate::units::u132a::virtual_rows::CollapsedSummaryKind::Tool => {
            Some(ExpansionToggle::Tool(trajectory_record_id(&record.cell)))
        }
    }
}
