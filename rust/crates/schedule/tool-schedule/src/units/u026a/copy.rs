//! Model-visible copy of the Schedule tool plugin.
//!
//! These strings are part of the tool contract: prompts, schemas, and PTC SDK
//! text copy them verbatim. Keep punctuation and whitespace byte-for-byte in
//! sync with `packages/schedule/tool-schedule/src/index.ts`.

/// Plugin name registered with the Loader.
pub const NAME: &str = "tool-schedule";

/// Services the TypeScript plugin injects before it can mount.
pub const INJECT: [&str; 2] = ["tools", "systemPrompt"];

pub const SYSTEM_PROMPT_SECTION_NAME: &str = "tool:schedule";
pub const SYSTEM_PROMPT_ORDER_KEY: &str = "TOOL_SCHEDULE";

pub const MIN_EVERY_INTERVAL_SECONDS: u64 = 60;
pub const MAX_TITLE_LENGTH: usize = 120;
pub const DEFAULT_LIST_LIMIT: u64 = 100;
pub const MAX_LIST_LIMIT: u64 = 500;

pub const MANAGEMENT_AUTHORIZATION: &str = "Only create or modify scheduled tasks at the user's explicit request; prior explicit user authorization for the running scheduled task remains valid.";

pub const CREATE_DESCRIPTION: &str = "Create a scheduled task. At each occurrence of rrule, prompt is delivered to the target session as a scheduled message from the user. The result includes the task id and the next occurrence as scheduledAt in UTC and scheduledAtLocal in the zone of rrule. After downtime, only the latest missed occurrence is delivered. Delivery can repeat after a crash.";

pub const LIST_DESCRIPTION: &str = "List scheduled tasks, including tasks created from other sessions. Active tasks come first, ordered by scheduledAt.";

pub const VIEW_DESCRIPTION: &str = "View one scheduled task by id.";

pub const EDIT_DESCRIPTION: &str = "Update, pause, resume, or delete one scheduled task by id. Deleting does not retract queued messages.";

pub const REQUIRED_TITLE_MESSAGE: &str = "title is required and must be non-empty after trimming.";

pub fn title_help() -> String {
    format!(
        "Task name of at most {MAX_TITLE_LENGTH} characters in the user's language: action plus object. Omit timing, status, ids, and bracketed suffixes."
    )
}

pub const PROMPT_HELP: &str = "Instruction delivered at each occurrence.";

pub const RRULE_HELP: &str = concat!(
    "Supported RFC 5545 subset: one DTSTART line, a newline, and one RRULE line. ",
    "DTSTART ends in Z for UTC or carries TZID with an IANA time zone; ",
    "a fixed offset such as UTC+5 is Etc/GMT-5, with the sign reversed. ",
    "DTSTART must name an existing local time. A TZID rule keeps local clock time across daylight-saving changes; ",
    "generated nonexistent local times are skipped, and repeated ones occur once, at the earlier instant. ",
    "DTSTART may be in the past; delivery starts with the first occurrence after creation. ",
    "A one-time delivery is RRULE:FREQ=DAILY;COUNT=1. ",
    "No SECONDLY; BYSECOND takes one value. COUNT is at most 1000; use UNTIL for longer rules. ",
    "MINUTELY and HOURLY accept no BY parts, so select clock times with DAILY or WEEKLY plus BYHOUR and BYMINUTE. ",
    "BYMONTHDAY and ordinal BYDAY require MONTHLY or YEARLY; BYYEARDAY and BYWEEKNO require YEARLY. ",
    "Ordinal BYDAY cannot combine with BYWEEKNO. Each FREQ period allows at most 10080 candidates before BYSETPOS, ",
    "which accepts at most 31 values. ",
    "UNTIL is a UTC instant ending in Z. ",
    "Example: \"DTSTART;TZID=Asia/Singapore:20260901T080000\\nRRULE:FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1\""
);

pub const TARGET_CHOICES: [&str; 3] = ["this_session", "new_once", "new"];

/// Describe the target choices, naming the configured spacing of `new`
/// deliveries when it exceeds the one-minute spacing of every task.
pub fn target_help(new_session_interval_seconds: u64) -> String {
    let spacing = if new_session_interval_seconds <= MIN_EVERY_INTERVAL_SECONDS {
        String::new()
    } else if new_session_interval_seconds % 60 == 0 {
        format!(
            ", at most once every {} minutes",
            new_session_interval_seconds / 60
        )
    } else {
        format!(", at most once every {new_session_interval_seconds} seconds")
    };
    format!(
        "this_session delivers to this session; new_once delivers to the same new session every time, opened at the first delivery; new opens a different new session for every delivery{spacing}. New sessions use this session's working directory and preset. With this_session or new_once, a delivery waits until the previous one finishes, and only the latest occurrence that passed meanwhile is delivered. Use this_session for reminders and for follow-ups to this conversation; use new_once or new for independent work, such as a recurring report, and whenever the user asks for a new conversation."
    )
}

pub const LIST_ACTIVE_HELP: &str =
    "true for active tasks only; false for paused and ended tasks only; omitted for all tasks.";

pub fn list_limit_help() -> String {
    format!("Page size from 1 to {MAX_LIST_LIMIT}; defaults to {DEFAULT_LIST_LIMIT}.")
}

pub const LIST_OFFSET_HELP: &str = "Number of tasks to skip; defaults to 0.";
pub const TASK_ID_HELP: &str = "Task id.";
pub const EDIT_ACTION_HELP: &str =
    "update applies the provided fields, at least one; delete removes the task.";
pub const EDIT_PROMPT_HELP: &str = "New instruction delivered at each occurrence.";
pub const EDIT_RRULE_HELP: &str = "New recurrence in the schedule_create rrule format.";
pub const EDIT_TARGET_HELP: &str = "Omit to retain the destination and its creation settings. Providing target replaces them; new_once reserves a different Session. New targets capture this Session's working directory and preset. Choices are the same as schedule_create.";
pub const EDIT_ACTIVE_HELP: &str = "false pauses the task; true resumes only if its timing has a future occurrence. Otherwise provide a new rrule.";
pub const EXPECTED_UPDATED_AT_HELP: &str = "updatedAt from the latest result that returned this task; if the task changed after that result, the result is schedule_conflict and nothing changes.";

pub const SUBAGENT_SESSION_MESSAGE: &str = "A delegated subagent cannot use scheduled tasks.";
pub const INTERNAL_ERROR_MESSAGE: &str = "The schedule operation failed.";
pub const INVALID_DEPTH_MESSAGE: &str = "agent subagentDepth must be a non-negative safe integer";
pub const DELETE_ONLY_MESSAGE: &str = "delete accepts only id, action, and expectedUpdatedAt.";
pub const UPDATE_FIELD_MESSAGE: &str =
    "update requires at least one of title, prompt, rrule, target, or active.";

pub const CREATE_TITLE: &str = "Create scheduled task";
pub const LIST_TITLE: &str = "List scheduled tasks";
pub const VIEW_TITLE: &str = "View scheduled task";
pub const EDIT_TITLE: &str = "Edit scheduled task";
pub const DELETE_TITLE: &str = "Delete scheduled task";
