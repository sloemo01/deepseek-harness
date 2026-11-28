//! Platform-neutral panel state derivation.
//!
//! GPUI rendering consumes these projections, while the lifecycle ordering and
//! fallback rules remain independent of the UI toolkit.

use std::collections::HashMap;

use super::events::{
    CordisDynamicPackageId, CordisDynamicPluginId, CordisRunActivity, CordisRunStatus,
    DynamicCordisInventoryRow, DynamicCordisLivePackage, SessionId,
};
use super::status::{CordisVisibleStatus, cordis_visible_status};

/// Product-visible panel status, including approval and failure overlays.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PanelStatus {
    Idle,
    AwaitingApproval,
    ClientPending,
    Running,
    Failed,
}

impl PanelStatus {
    pub fn as_wire_str(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::AwaitingApproval => "awaiting-approval",
            Self::ClientPending => "client-pending",
            Self::Running => "running",
            Self::Failed => "failed",
        }
    }

    pub fn label_key(self) -> &'static str {
        match self {
            Self::Idle => "status.idle",
            Self::AwaitingApproval => "status.awaitingApproval",
            Self::ClientPending => "status.clientPending",
            Self::Running => "status.running",
            Self::Failed => "status.failed",
        }
    }
}

/// One inventory row plus the activity that may exist before inventory catches up.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowView {
    pub plugin_id: CordisDynamicPluginId,
    pub agent_id: SessionId,
    pub listed: Option<DynamicCordisInventoryRow>,
    pub activity: Option<CordisRunActivity>,
}

/// Package selected by the user when still present, otherwise the transition
/// target, current package, newest immutable version, or in-flight activity.
pub fn selected_package_id_of(
    view: &RowView,
    selected: &HashMap<CordisDynamicPluginId, CordisDynamicPackageId>,
) -> Option<CordisDynamicPackageId> {
    if let Some(selected_package_id) = selected.get(&view.plugin_id) {
        if view.listed.as_ref().is_some_and(|listed| {
            listed
                .packages
                .iter()
                .any(|package| &package.package_id == selected_package_id)
        }) {
            return Some(selected_package_id.clone());
        }
    }
    view.listed
        .as_ref()
        .and_then(|listed| {
            listed
                .next_package_id
                .clone()
                .or_else(|| listed.current_package_id.clone())
                .or_else(|| {
                    listed
                        .packages
                        .last()
                        .map(|package| package.package_id.clone())
                })
        })
        .or_else(|| {
            view.activity.as_ref().and_then(|activity| match activity {
                CordisRunActivity::AwaitingApproval { package_id, .. }
                | CordisRunActivity::Orchestrating { package_id, .. } => Some(package_id.clone()),
            })
        })
}

/// Derive the visible state of a panel row.
pub fn visible_panel_status(
    view: &RowView,
    selected_package_id: Option<&CordisDynamicPackageId>,
    loaded: &[DynamicCordisLivePackage],
) -> PanelStatus {
    let latest = view
        .listed
        .as_ref()
        .and_then(|listed| listed.latest_run.as_ref());
    if view
        .activity
        .as_ref()
        .is_some_and(CordisRunActivity::is_awaiting_approval)
        || latest.is_some_and(|latest| latest.status == CordisRunStatus::AwaitingApproval)
    {
        return PanelStatus::AwaitingApproval;
    }
    if latest.is_some_and(|latest| {
        latest.status == CordisRunStatus::Failed
            && selected_package_id.is_some_and(|selected| *selected == latest.package_id)
    }) {
        return PanelStatus::Failed;
    }
    let Some(listed) = &view.listed else {
        return PanelStatus::Idle;
    };
    let Some(active_run) = &listed.active_run else {
        return PanelStatus::Idle;
    };
    match cordis_visible_status(listed, &active_run.package_id, loaded) {
        CordisVisibleStatus::Idle => PanelStatus::Idle,
        CordisVisibleStatus::ClientPending => PanelStatus::ClientPending,
        CordisVisibleStatus::Running => PanelStatus::Running,
    }
}

/// State-dot visual semantics shared with the design system.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StateDotState {
    Idle,
    Ongoing,
    Done,
    Warning,
    Error,
}

/// Convert status and local pending action state into the dot state.
pub fn panel_dot_state(status: PanelStatus, busy: bool) -> StateDotState {
    if busy {
        return StateDotState::Ongoing;
    }
    match status {
        PanelStatus::Idle => StateDotState::Idle,
        PanelStatus::ClientPending => StateDotState::Ongoing,
        PanelStatus::Running => StateDotState::Done,
        PanelStatus::AwaitingApproval => StateDotState::Warning,
        PanelStatus::Failed => StateDotState::Error,
    }
}

/// Stable ordering with approval-blocking rows first.
pub fn blocking_first(rows: &[RowView]) -> Vec<RowView> {
    rows.iter()
        .filter(|row| {
            row.activity
                .as_ref()
                .is_some_and(CordisRunActivity::is_awaiting_approval)
        })
        .cloned()
        .chain(
            rows.iter()
                .filter(|row| {
                    !row.activity
                        .as_ref()
                        .is_some_and(CordisRunActivity::is_awaiting_approval)
                })
                .cloned(),
        )
        .collect()
}

/// Merge inventory rows and activity-only rows exactly as the frame-wide panel
/// does: inventory identity wins, while unlisted approval/orchestration remains visible.
pub fn row_views(
    inventory_rows: &[DynamicCordisInventoryRow],
    active_runs: &[(CordisDynamicPluginId, CordisRunActivity)],
) -> Vec<RowView> {
    let mut by_plugin = HashMap::new();
    let mut order = Vec::new();
    for listed in inventory_rows {
        let activity = active_runs
            .iter()
            .find(|(plugin_id, _)| plugin_id == &listed.plugin_id)
            .map(|(_, activity)| activity.clone());
        order.push(listed.plugin_id.clone());
        by_plugin.insert(
            listed.plugin_id.clone(),
            RowView {
                plugin_id: listed.plugin_id.clone(),
                agent_id: activity
                    .as_ref()
                    .map(|activity| activity.agent_id().clone())
                    .unwrap_or_else(|| listed.agent_id.clone()),
                listed: Some(listed.clone()),
                activity,
            },
        );
    }
    for (plugin_id, activity) in active_runs {
        if by_plugin.contains_key(plugin_id) {
            continue;
        }
        order.push(plugin_id.clone());
        by_plugin.insert(
            plugin_id.clone(),
            RowView {
                plugin_id: plugin_id.clone(),
                agent_id: activity.agent_id().clone(),
                listed: None,
                activity: Some(activity.clone()),
            },
        );
    }
    order
        .into_iter()
        .filter_map(|plugin_id| by_plugin.get(&plugin_id).cloned())
        .collect()
}

use super::events::{
    ApprovalRequestId, CordisDynamicRunMode, CordisRunFailure, CordisUserRunRequest,
    DynamicCordisInventoryPackage, DynamicCordisRenderFailure,
};
use super::locales::{CordisLanguage, interpolate, translate};
use super::status::package_of;

/// One lifecycle control visible on a panel row.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PanelActionKind {
    ApproveOnce,
    ApprovePlugin,
    Decline,
    RunSelected,
    RunActiveClient,
    Stop,
    Remove,
}

impl PanelActionKind {
    pub fn label_key(self) -> &'static str {
        match self {
            Self::ApproveOnce => "action.approveOnce",
            Self::ApprovePlugin => "action.approvePlugin",
            Self::Decline => "action.decline",
            Self::RunSelected | Self::RunActiveClient => "action.run",
            Self::Stop => "action.stop",
            Self::Remove => "action.remove",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Self::ApproveOnce => "check-outline",
            Self::ApprovePlugin => "check-outline",
            Self::Decline => "close-outline",
            Self::RunSelected | Self::RunActiveClient => "play-outline",
            Self::Stop => "stop-fill",
            Self::Remove => "trash-outline",
        }
    }
}

/// Fully derived row presentation and action eligibility, matching `renderRow`
/// in the React oracle before any toolkit-specific event wiring.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PanelRowModel {
    pub plugin_id: CordisDynamicPluginId,
    pub agent_id: SessionId,
    pub selected_package_id: Option<CordisDynamicPackageId>,
    pub selected_package: Option<DynamicCordisInventoryPackage>,
    pub active_package: Option<DynamicCordisInventoryPackage>,
    pub name: String,
    pub purpose: String,
    pub awaiting: Option<ApprovalRequestId>,
    pub status: PanelStatus,
    pub busy: bool,
    pub actions: Vec<PanelActionKind>,
    pub run_mode: Option<CordisDynamicRunMode>,
    pub next_package_id: Option<CordisDynamicPackageId>,
    pub current_package_id: Option<CordisDynamicPackageId>,
    pub retry: Option<CordisUserRunRequest>,
    pub rollback: Option<CordisUserRunRequest>,
    pub failure_text: Option<String>,
    pub action_error: Option<String>,
    pub render_failure_text: Option<String>,
    pub render_failure_slot: Option<String>,
    pub render_failure_abdicated: bool,
    pub active_version_label: Option<String>,
}

impl PanelRowModel {
    /// Project inventory, page-local activation state, failures, and selection
    /// into the exact row facts the panel renders.
    pub fn project(
        view: &RowView,
        selected: &HashMap<CordisDynamicPluginId, CordisDynamicPackageId>,
        loaded: &[DynamicCordisLivePackage],
        pending: &std::collections::BTreeSet<CordisDynamicPluginId>,
        failure: Option<&CordisRunFailure>,
        render_failure: Option<&DynamicCordisRenderFailure>,
        action_error: Option<&str>,
        language: CordisLanguage,
    ) -> Self {
        let selected_package_id = selected_package_id_of(view, selected);
        let selected_package = view
            .listed
            .as_ref()
            .zip(selected_package_id.as_ref())
            .and_then(|(listed, selected)| package_of(listed, selected).cloned());
        let active_package = view.listed.as_ref().and_then(|listed| {
            listed
                .active_run
                .as_ref()
                .and_then(|active| package_of(listed, &active.package_id).cloned())
        });
        let awaiting_approval = matches!(
            view.activity,
            Some(CordisRunActivity::AwaitingApproval { .. })
        );
        let name = selected_package
            .as_ref()
            .map(|package| package.name.clone())
            .or_else(|| match &view.activity {
                Some(CordisRunActivity::AwaitingApproval { name, .. }) if awaiting_approval => {
                    Some(name.clone())
                }
                _ => None,
            })
            .unwrap_or_else(|| view.plugin_id.to_string());
        let purpose = selected_package
            .as_ref()
            .map(|package| package.purpose.clone())
            .or_else(|| match &view.activity {
                Some(CordisRunActivity::AwaitingApproval { purpose, .. }) if awaiting_approval => {
                    Some(purpose.clone())
                }
                _ => None,
            })
            .unwrap_or_default();
        let latest = view
            .listed
            .as_ref()
            .and_then(|listed| listed.latest_run.as_ref());
        let awaiting = match &view.activity {
            Some(CordisRunActivity::AwaitingApproval { request_id, .. }) => {
                Some(request_id.clone())
            }
            _ if latest
                .is_some_and(|latest| latest.status == CordisRunStatus::AwaitingApproval) =>
            {
                latest.and_then(|latest| latest.approval_request_id.clone())
            }
            _ => None,
        };
        let status = visible_panel_status(view, selected_package_id.as_ref(), loaded);
        let busy = pending.contains(&view.plugin_id)
            || matches!(view.activity, Some(CordisRunActivity::Orchestrating { .. }));
        let current_package_id = view
            .listed
            .as_ref()
            .and_then(|listed| listed.current_package_id.clone());
        let run_mode = selected_package_id.as_ref().map(|selected| {
            if current_package_id.is_some() && Some(selected) != current_package_id.as_ref() {
                CordisDynamicRunMode::Update
            } else {
                CordisDynamicRunMode::Run
            }
        });
        let next_package_id = view.listed.as_ref().and_then(|listed| {
            listed.next_package_id.as_ref().and_then(|next| {
                (Some(next) != listed.current_package_id.as_ref()).then(|| next.clone())
            })
        });
        let mut actions = Vec::new();
        if awaiting.is_some() {
            actions.extend([
                PanelActionKind::ApproveOnce,
                PanelActionKind::ApprovePlugin,
                PanelActionKind::Decline,
            ]);
        } else if let Some(listed) = &view.listed {
            if listed.active_run.is_none() && selected_package_id.is_some() {
                actions.push(PanelActionKind::RunSelected);
            }
            if let Some(active_run) = &listed.active_run {
                if selected_package_id.as_ref().is_some_and(|selected| {
                    selected != &active_run.package_id && selected_package.is_some()
                }) {
                    actions.push(PanelActionKind::RunSelected);
                }
                if status == PanelStatus::ClientPending
                    && active_package.is_some()
                    && selected_package_id.as_ref() == Some(&active_run.package_id)
                {
                    actions.push(PanelActionKind::RunActiveClient);
                }
                actions.push(PanelActionKind::Stop);
            }
            actions.push(PanelActionKind::Remove);
        }
        let retry = view.listed.as_ref().and_then(|listed| {
            (awaiting.is_none() && next_package_id.is_some()).then(|| CordisUserRunRequest {
                agent_id: listed.agent_id.clone(),
                plugin_id: view.plugin_id.clone(),
                package_id: next_package_id.clone().expect("checked above"),
                mode: if current_package_id.is_some() {
                    CordisDynamicRunMode::Update
                } else {
                    CordisDynamicRunMode::Run
                },
                has_client_half: next_package_id.as_ref().is_some_and(|next| {
                    package_of(listed, next).is_some_and(|package| package.has_client_half)
                }),
            })
        });
        let rollback = view.listed.as_ref().and_then(|listed| {
            (awaiting.is_none() && next_package_id.is_some() && current_package_id.is_some()).then(
                || {
                    let package_id = current_package_id.clone().expect("checked above");
                    CordisUserRunRequest {
                        agent_id: listed.agent_id.clone(),
                        plugin_id: view.plugin_id.clone(),
                        has_client_half: package_of(listed, &package_id)
                            .is_some_and(|package| package.has_client_half),
                        package_id,
                        mode: CordisDynamicRunMode::Run,
                    }
                },
            )
        });
        let failure_text = failure
            .map(|failure| format!("{} ({})", failure.message, failure.reason.as_wire_str()))
            .or_else(|| {
                if failure.is_none() {
                    latest
                        .filter(|latest| latest.status == CordisRunStatus::Failed)
                        .and_then(|latest| latest.error.as_ref())
                        .map(|error| format!("{} ({})", error.message, error.phase.as_wire_str()))
                } else {
                    None
                }
            });
        let render_failure_text = render_failure.map(|failure| {
            let key = if failure.abdicated {
                "render.failedAbdicated"
            } else {
                "render.failedHeld"
            };
            format!(
                "{} {}",
                interpolate(translate(language, key), &[("slot", failure.slot.clone())]),
                failure.message
            )
        });
        let active_version_label = active_package.as_ref().and_then(|active| {
            (Some(&active.package_id) != selected_package_id.as_ref()).then(|| {
                format!(
                    "{}: {} · {}",
                    translate(language, "status.running"),
                    active.name,
                    active.package_id
                )
            })
        });
        Self {
            plugin_id: view.plugin_id.clone(),
            agent_id: view.agent_id.clone(),
            selected_package_id,
            selected_package,
            active_package,
            name,
            purpose,
            awaiting,
            status,
            busy,
            actions,
            run_mode,
            next_package_id,
            current_package_id,
            retry,
            rollback,
            failure_text,
            action_error: action_error.map(str::to_owned),
            render_failure_text,
            render_failure_slot: render_failure.map(|failure| failure.slot.clone()),
            render_failure_abdicated: render_failure.is_some_and(|failure| failure.abdicated),
            active_version_label,
        }
    }

    /// Direct activation request for the transition retry button.
    pub fn retry_request(&self) -> Option<CordisUserRunRequest> {
        self.retry.clone()
    }

    /// Direct activation request for rollback to the last fully successful version.
    pub fn rollback_request(&self) -> Option<CordisUserRunRequest> {
        self.rollback.clone()
    }

    /// Build the direct activation request represented by a Run control.
    pub fn run_request(&self, kind: PanelActionKind) -> Option<CordisUserRunRequest> {
        let mode = self.run_mode?;
        let (package_id, has_client_half) = match kind {
            PanelActionKind::RunSelected => (
                self.selected_package_id.clone()?,
                self.selected_package
                    .as_ref()
                    .is_some_and(|package| package.has_client_half),
            ),
            PanelActionKind::RunActiveClient => {
                let package = self.active_package.as_ref()?;
                (package.package_id.clone(), true)
            }
            _ => return None,
        };
        Some(CordisUserRunRequest {
            agent_id: self.agent_id.clone(),
            plugin_id: self.plugin_id.clone(),
            package_id,
            mode: if kind == PanelActionKind::RunActiveClient {
                CordisDynamicRunMode::Run
            } else {
                mode
            },
            has_client_half,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u098a::events::{
        CordisDynamicPluginRunId, DynamicCordisActiveRun, DynamicCordisInventoryPackage,
    };

    fn inventory_row() -> DynamicCordisInventoryRow {
        DynamicCordisInventoryRow {
            plugin_id: "plugin-1".into(),
            agent_id: SessionId::new("session-1"),
            packages: vec![
                DynamicCordisInventoryPackage {
                    package_id: "pkg-1".into(),
                    name: "One".to_owned(),
                    purpose: "first".to_owned(),
                    has_host_half: true,
                    has_client_half: false,
                },
                DynamicCordisInventoryPackage {
                    package_id: "pkg-2".into(),
                    name: "Two".to_owned(),
                    purpose: "second".to_owned(),
                    has_host_half: true,
                    has_client_half: true,
                },
            ],
            current_package_id: Some("pkg-1".into()),
            next_package_id: None,
            active_run: Some(DynamicCordisActiveRun {
                plugin_run_id: CordisDynamicPluginRunId::new("run-1"),
                package_id: "pkg-1".into(),
            }),
            latest_run: None,
        }
    }

    #[test]
    fn selected_package_prefers_valid_user_selection_then_transition_state() {
        let view = RowView {
            plugin_id: "plugin-1".into(),
            agent_id: SessionId::new("session-1"),
            listed: Some(inventory_row()),
            activity: None,
        };
        let mut selected = HashMap::new();
        selected.insert("plugin-1".into(), "pkg-2".into());
        assert_eq!(
            selected_package_id_of(&view, &selected),
            Some("pkg-2".into())
        );
        selected.insert("plugin-1".into(), "missing".into());
        assert_eq!(
            selected_package_id_of(&view, &selected),
            Some("pkg-1".into())
        );
    }

    #[test]
    fn approval_rows_sort_first_stably() {
        let activity = |plugin: &str, approval: bool| RowView {
            plugin_id: plugin.into(),
            agent_id: SessionId::new("session-1"),
            listed: None,
            activity: Some(if approval {
                CordisRunActivity::AwaitingApproval {
                    request_id: "request".into(),
                    agent_id: SessionId::new("session-1"),
                    package_id: "pkg".into(),
                    mode: CordisDynamicRunMode::Run,
                    name: plugin.to_owned(),
                    purpose: String::new(),
                }
            } else {
                CordisRunActivity::Orchestrating {
                    agent_id: SessionId::new("session-1"),
                    package_id: "pkg".into(),
                    mode: CordisDynamicRunMode::Run,
                }
            }),
        };
        let rows = blocking_first(&[
            activity("a", false),
            activity("b", true),
            activity("c", false),
        ]);
        assert_eq!(
            rows.iter()
                .map(|row| row.plugin_id.as_str())
                .collect::<Vec<_>>(),
            vec!["b", "a", "c"]
        );
    }
}

#[cfg(test)]
mod projection_tests {
    use std::collections::BTreeSet;

    use super::*;
    use crate::units::u098a::events::{
        CordisDynamicPluginRunId, DynamicCordisActiveRun, SessionId,
    };

    fn package(id: &str, client: bool) -> DynamicCordisInventoryPackage {
        DynamicCordisInventoryPackage {
            package_id: id.into(),
            name: format!("Name {id}"),
            purpose: format!("Purpose {id}"),
            has_host_half: true,
            has_client_half: client,
        }
    }

    fn listed() -> DynamicCordisInventoryRow {
        DynamicCordisInventoryRow {
            plugin_id: "plugin-1".into(),
            agent_id: SessionId::new("session-1"),
            packages: vec![package("pkg-1", false), package("pkg-2", true)],
            current_package_id: Some("pkg-1".into()),
            next_package_id: Some("pkg-2".into()),
            active_run: Some(DynamicCordisActiveRun {
                plugin_run_id: CordisDynamicPluginRunId::new("run-1"),
                package_id: "pkg-1".into(),
            }),
            latest_run: None,
        }
    }

    fn view(listed: DynamicCordisInventoryRow) -> RowView {
        RowView {
            plugin_id: listed.plugin_id.clone(),
            agent_id: listed.agent_id.clone(),
            listed: Some(listed),
            activity: None,
        }
    }

    #[test]
    fn transition_requests_carry_exact_versions_modes_and_client_flags() {
        let model = PanelRowModel::project(
            &view(listed()),
            &HashMap::new(),
            &[],
            &BTreeSet::new(),
            None,
            None,
            None,
            CordisLanguage::En,
        );
        let retry = model.retry_request().expect("retry");
        assert_eq!(retry.package_id.as_str(), "pkg-2");
        assert_eq!(retry.mode, CordisDynamicRunMode::Update);
        assert!(retry.has_client_half);
        let rollback = model.rollback_request().expect("rollback");
        assert_eq!(rollback.package_id.as_str(), "pkg-1");
        assert_eq!(rollback.mode, CordisDynamicRunMode::Run);
        assert!(!rollback.has_client_half);
    }

    #[test]
    fn active_client_pending_row_exposes_rerun_stop_and_remove() {
        let mut row = listed();
        row.next_package_id = None;
        row.packages[0].has_client_half = true;
        let model = PanelRowModel::project(
            &view(row),
            &HashMap::new(),
            &[],
            &BTreeSet::new(),
            None,
            None,
            None,
            CordisLanguage::En,
        );
        assert_eq!(model.status, PanelStatus::ClientPending);
        assert_eq!(
            model.actions,
            vec![
                PanelActionKind::RunActiveClient,
                PanelActionKind::Stop,
                PanelActionKind::Remove
            ]
        );
        let rerun = model
            .run_request(PanelActionKind::RunActiveClient)
            .expect("rerun");
        assert!(rerun.has_client_half);
        assert_eq!(rerun.mode, CordisDynamicRunMode::Run);
    }

    #[test]
    fn awaiting_approval_replaces_lifecycle_actions() {
        let mut row = view(listed());
        row.activity = Some(CordisRunActivity::AwaitingApproval {
            request_id: "approval-1".into(),
            agent_id: SessionId::new("session-1"),
            package_id: "pkg-2".into(),
            mode: CordisDynamicRunMode::Update,
            name: "Package".to_owned(),
            purpose: "Purpose".to_owned(),
        });
        let model = PanelRowModel::project(
            &row,
            &HashMap::new(),
            &[],
            &BTreeSet::new(),
            None,
            None,
            None,
            CordisLanguage::En,
        );
        assert_eq!(
            model.actions,
            vec![
                PanelActionKind::ApproveOnce,
                PanelActionKind::ApprovePlugin,
                PanelActionKind::Decline
            ]
        );
        assert!(model.retry_request().is_none());
    }
}

/// Project every merged row in one pass, mirroring the React component's
/// per-row derivation while keeping toolkit state outside the model.
pub fn project_panel_rows(
    rows: &[RowView],
    selected: &HashMap<CordisDynamicPluginId, CordisDynamicPackageId>,
    loaded: &[DynamicCordisLivePackage],
    pending: &std::collections::BTreeSet<CordisDynamicPluginId>,
    failures: &super::ordered_map::OrderedMap<CordisDynamicPluginId, CordisRunFailure>,
    render_failures: &super::ordered_map::OrderedMap<
        CordisDynamicPluginId,
        DynamicCordisRenderFailure,
    >,
    action_errors: &HashMap<CordisDynamicPluginId, String>,
    language: CordisLanguage,
) -> Vec<PanelRowModel> {
    rows.iter()
        .map(|row| {
            PanelRowModel::project(
                row,
                selected,
                loaded,
                pending,
                failures.get(&row.plugin_id),
                render_failures.get(&row.plugin_id),
                action_errors.get(&row.plugin_id).map(String::as_str),
                language,
            )
        })
        .collect()
}

/// Merge inventory and runner activity, then apply the panel's approval-first
/// ordering. This is the exact row pipeline before session grouping.
pub fn ordered_row_views(
    inventory_rows: &[DynamicCordisInventoryRow],
    active_runs: &super::ordered_map::OrderedMap<CordisDynamicPluginId, CordisRunActivity>,
) -> Vec<RowView> {
    blocking_first(&row_views(
        inventory_rows,
        &active_runs.iter().collect::<Vec<_>>(),
    ))
}
