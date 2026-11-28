//! Composition contract of the client entry (`index.ts`).
//!
//! The oracle's `apply` is a cordis composition root: it registers the two
//! locale namespaces, the right-Sidebar task tab type, the Turn projection,
//! and — gated on `schedule/catalog` access — one shared Host catalog source
//! feeding the manager page, the Session-header catalog action, the ambient
//! row mark and hover, the task tab, and the created-task transcript card.
//!
//! The native rewrite has no cordis slot runtime in this crate; the
//! integration layer performs the registrations. This module ports everything
//! platform-neutral the entry owns: the exact injection list, slot names,
//! contribution ids and orders as constants, the [`input_correction`] failure
//! mapping, and the [`ScheduleRemote`] facade the catalog wiring is written
//! against. The catalog source, editor timing, and locale tables themselves
//! live in `crate::units::u148a` (one crate, one implementation per oracle
//! file) and are re-exported through this unit.

use crate::units::u148a::model::{ScheduleDeliveryHistoryPage, ScheduleId, ScheduleRecord};

use super::copy::{NS_CATALOG, NS_MANAGER};

/// Services the oracle's `inject` declaration requires, verbatim and in
/// declaration order.
pub const INJECT: [&str; 12] = [
    "slots",
    "locale",
    "remote",
    "remote.schedule",
    "conversation",
    "uiConversation",
    "uiWorkspace",
    "sessions",
    "workspaces",
    "sidebarRightTabs",
    "sidebarRight",
    "remoteAccess",
];

/// The main-panel page identity (`'schedules' as MainPanelId`).
pub const PANEL_ID: &str = "schedules";

/// The task tab type's registry identity.
///
/// Cross-lane: `definition.ts` (unit u160b) owns these constants in the
/// oracle; they are stable wire identities duplicated here so the composition
/// contract is complete in one place.
pub const SCHEDULE_TASK_ID: &str = "@deepseek-ai/dsh-client-ui-schedule/task";
/// The tab kind this package owns.
pub const SCHEDULE_TASK_KIND: &str = "scheduleTask";

/// Access capability gating every catalog contribution.
pub const SCHEDULE_CATALOG_ACCESS: &str = "schedule/catalog";

/// One slot contribution of the oracle entry, in registration order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SlotContribution {
    /// The slot (seat) name.
    pub slot: &'static str,
    /// The contribution's `id` or `key` within the slot.
    pub id: &'static str,
    /// Ordering inside the slot, where the oracle declares one.
    pub order: Option<i32>,
    /// Locale namespace the registration binds.
    pub locale: &'static str,
    /// What the contribution renders.
    pub surface: &'static str,
}

/// Every slot registration of the oracle `apply`, verbatim.
///
/// The delete toast (`shell.overlay` / `schedule.delete-toast`) and every
/// contribution below share the one Host catalog source; N visible rows issue
/// one query rather than one per row.
pub const SLOT_CONTRIBUTIONS: [SlotContribution; 9] = [
    SlotContribution {
        slot: "shell.overlay",
        id: "schedule.delete-toast",
        order: None,
        locale: NS_MANAGER,
        surface: "ScheduleDeleteToast",
    },
    SlotContribution {
        slot: "sidebar.right.pane.tab",
        id: SCHEDULE_TASK_ID,
        order: None,
        locale: NS_MANAGER,
        surface: "ScheduleTaskTab",
    },
    SlotContribution {
        slot: "sidebar.right.pane.tab.title",
        id: SCHEDULE_TASK_ID,
        order: None,
        locale: NS_MANAGER,
        surface: "ScheduleTaskTabTitle",
    },
    SlotContribution {
        slot: "main",
        id: PANEL_ID,
        order: None,
        locale: NS_MANAGER,
        surface: "TaskManagerPage",
    },
    SlotContribution {
        slot: "sidebar.panellist",
        id: PANEL_ID,
        order: Some(10),
        locale: NS_MANAGER,
        surface: "TaskManagerIcon",
    },
    SlotContribution {
        slot: "conversation.chat.turnTail",
        id: "schedule-created",
        order: Some(20),
        locale: NS_MANAGER,
        surface: "ScheduleTurnCard",
    },
    SlotContribution {
        slot: "conversation.session.header.utilities",
        id: "schedule-catalog",
        // Left of the overflow menu (order 0) and right of the header's
        // leading utilities (order -10), matching the shipped mock.
        order: Some(-5),
        locale: NS_CATALOG,
        surface: "ScheduleCatalogAction",
    },
    SlotContribution {
        slot: "sidebar.session.row.leading",
        id: "schedule-mark",
        order: Some(10),
        locale: NS_CATALOG,
        surface: "SessionScheduleMark",
    },
    SlotContribution {
        slot: "sidebar.session.row.hover",
        id: "schedule-tasks",
        order: Some(10),
        locale: NS_CATALOG,
        surface: "SessionScheduleHover",
    },
];

/// Input-correction keys the host actions surface, the oracle's
/// `inputCorrection` mapping: only `schedule/input-invalid` failures carry a
/// corrective key, and only the detail codes a user can fix.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputCorrection {
    /// The rule's next occurrence is not in the future.
    NotFuture,
    /// The timing rule itself is invalid for the Host.
    InvalidRule,
}

impl InputCorrection {
    /// The oracle's translation key.
    pub fn key(self) -> &'static str {
        match self {
            Self::NotFuture => "host.notFuture",
            Self::InvalidRule => "host.invalidRule",
        }
    }
}

/// Map one Remote failure to its input-correction key, the oracle's
/// `inputCorrection` verbatim: `not_future` corrects the date, and
/// `invalid_rule`, `frequency_too_high`, `invalid_time_zone`, and
/// `time_out_of_range` correct the rule; every other failure is a plain save
/// error.
pub fn input_correction(error_code: &str, detail_code: Option<&str>) -> Option<InputCorrection> {
    if error_code != "schedule/input-invalid" {
        return None;
    }
    match detail_code {
        Some("not_future") => Some(InputCorrection::NotFuture),
        Some("invalid_rule" | "frequency_too_high" | "invalid_time_zone" | "time_out_of_range") => {
            Some(InputCorrection::InvalidRule)
        }
        _ => None,
    }
}

/// Outcome of one acknowledged timing edit, the oracle's edit-result mapping.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditOutcome {
    /// The edit persisted.
    Saved,
    /// The edit failed with a user-correctable input problem or a plain error key.
    Failed(&'static str),
}

/// Interpret one edit acknowledgement exactly like the oracle's
/// `hostActions.edit`: a missing `code` means the edit persisted,
/// `schedule_conflict` reports the conflict key, and any other code means the
/// task is gone.
pub fn edit_outcome(result_code: Option<&str>) -> EditOutcome {
    match result_code {
        None => EditOutcome::Saved,
        Some("schedule_conflict") => EditOutcome::Failed("host.conflict"),
        Some(_) => EditOutcome::Failed("detail.missing"),
    }
}

/// Outcome of one manual run request, the oracle's `hostActions.run` mapping.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunOutcome {
    /// The run is queued.
    Queued,
    /// The run failed with its reporting key.
    Failed(&'static str),
}

/// Interpret one run acknowledgement: a missing `code` queues,
/// `schedule_execution_pending` reports the pending execution, and any other
/// code means the task is gone.
pub fn run_outcome(result_code: Option<&str>) -> RunOutcome {
    match result_code {
        None => RunOutcome::Queued,
        Some("schedule_execution_pending") => RunOutcome::Failed("host.executionPending"),
        Some(_) => RunOutcome::Failed("detail.missing"),
    }
}

/// The Remote schedule operations the catalog wiring consumes
/// (`ctx.remote.schedule` in the oracle). The API lane owns the transport;
/// this is the narrow cross-lane face the composition is written against.
///
/// Results use the oracle's `RemoteResult` shape: transport rejection and
/// Remote failure both surface as `Err`, because the entry's `settle` helper
/// shows the same localized retry for both.
pub trait ScheduleRemote {
    /// Error type carrying the Remote failure code and detail code.
    type Error: RemoteFailure;

    /// List the Host catalog.
    fn catalog(
        &self,
    ) -> impl Future<Output = Result<Vec<crate::units::u148a::model::ScheduleCatalogEntry>, Self::Error>>;

    /// Edit one task (`action: 'delete'` for removal, timing edits otherwise).
    fn edit(&self, request: &EditRequest) -> impl Future<Output = Result<EditAck, Self::Error>>;

    /// Create one task; the acknowledged record is retained until the next
    /// successful catalog read.
    fn create(
        &self,
        request: &CreateRequest,
    ) -> impl Future<Output = Result<ScheduleRecord, Self::Error>>;

    /// Queue one task's immediate execution.
    fn run(&self, id: &ScheduleId) -> impl Future<Output = Result<RunAck, Self::Error>>;

    /// Remove every ended Host task.
    fn delete_inactive(&self) -> impl Future<Output = Result<u64, Self::Error>>;

    /// One newest-first page of one task's delivery history.
    fn history(
        &self,
        id: &ScheduleId,
    ) -> impl Future<Output = Result<ScheduleDeliveryHistoryPage, Self::Error>>;

    /// Configured delivery limits (`newSessionIntervalSeconds`).
    fn delivery_limits(&self) -> impl Future<Output = Result<u64, Self::Error>>;
}

/// A Remote failure as the correction mapping reads it.
pub trait RemoteFailure {
    /// The failure's wire code.
    fn code(&self) -> &str;
    /// The detail `code` of `schedule/input-invalid` failures.
    fn detail_code(&self) -> Option<&str>;
}

/// Edit request payload shell; the management API lane owns the full shape.
#[derive(Debug, Clone, PartialEq)]
pub struct EditRequest {
    /// The task edited.
    pub id: ScheduleId,
    /// `delete` for removal; timing edits carry the new rule instead.
    pub action: String,
    /// Replacement timing payload for timing edits.
    pub timing: Option<crate::units::u148a::model::ScheduleTiming>,
}

/// Create request payload shell.
#[derive(Debug, Clone, PartialEq)]
pub struct CreateRequest {
    /// Task instruction.
    pub prompt: String,
    /// Optional stored title.
    pub title: Option<String>,
    /// Timing selector.
    pub timing: crate::units::u148a::model::ScheduleTiming,
}

/// Edit acknowledgement: `code` absent means persisted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditAck {
    /// Failure detail code, when the edit did not apply.
    pub code: Option<String>,
    /// Whether the deletion form confirmed the removal.
    pub deleted: bool,
}

/// Run acknowledgement: `code` absent means queued.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunAck {
    /// Failure detail code, when the run did not queue.
    pub code: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn input_correction_maps_only_correctable_failures() {
        assert_eq!(
            input_correction("schedule/input-invalid", Some("not_future")),
            Some(InputCorrection::NotFuture)
        );
        for code in [
            "invalid_rule",
            "frequency_too_high",
            "invalid_time_zone",
            "time_out_of_range",
        ] {
            assert_eq!(
                input_correction("schedule/input-invalid", Some(code)),
                Some(InputCorrection::InvalidRule),
                "{code}"
            );
        }
        assert_eq!(
            input_correction("schedule/input-invalid", Some("other")),
            None
        );
        assert_eq!(input_correction("schedule/input-invalid", None), None);
        assert_eq!(
            input_correction("schedule/conflict", Some("not_future")),
            None
        );
        assert_eq!(InputCorrection::NotFuture.key(), "host.notFuture");
        assert_eq!(InputCorrection::InvalidRule.key(), "host.invalidRule");
    }

    #[test]
    fn edit_outcome_matches_oracle_keys() {
        assert_eq!(edit_outcome(None), EditOutcome::Saved);
        assert_eq!(
            edit_outcome(Some("schedule_conflict")),
            EditOutcome::Failed("host.conflict")
        );
        assert_eq!(
            edit_outcome(Some("schedule_not_found")),
            EditOutcome::Failed("detail.missing")
        );
    }

    #[test]
    fn run_outcome_matches_oracle_keys() {
        assert_eq!(run_outcome(None), RunOutcome::Queued);
        assert_eq!(
            run_outcome(Some("schedule_execution_pending")),
            RunOutcome::Failed("host.executionPending")
        );
        assert_eq!(
            run_outcome(Some("schedule_not_found")),
            RunOutcome::Failed("detail.missing")
        );
    }

    #[test]
    fn contributions_match_oracle_wiring() {
        assert_eq!(SLOT_CONTRIBUTIONS.len(), 9);
        assert!(
            SLOT_CONTRIBUTIONS
                .iter()
                .any(|c| c.slot == "sidebar.session.row.hover")
        );
        let header = SLOT_CONTRIBUTIONS
            .iter()
            .find(|c| c.slot == "conversation.session.header.utilities")
            .unwrap();
        assert_eq!(header.order, Some(-5));
        let tail = SLOT_CONTRIBUTIONS
            .iter()
            .find(|c| c.slot == "conversation.chat.turnTail")
            .unwrap();
        assert_eq!(tail.order, Some(20));
        assert_eq!(tail.id, "schedule-created");
    }
}
