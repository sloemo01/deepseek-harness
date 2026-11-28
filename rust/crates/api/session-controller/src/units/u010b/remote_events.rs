//! Session Controller events available to a Remote Event assembly.

/// Host-wide Session activity timestamp/activity-kind update.
pub const API_SESSION_ACTIVITY: &str = "api-session/activity";
/// Host catalog addition.
pub const API_SESSION_ADDED: &str = "api-session/added";
/// Background Session activation/control failure.
pub const API_SESSION_ERROR: &str = "api-session/error";
/// Host catalog removal.
pub const API_SESSION_REMOVED: &str = "api-session/removed";
/// Running/agent-availability state update.
pub const API_SESSION_STATUS: &str = "api-session/status";

/// Exact selectable Remote-event names in declaration order.
pub const SESSION_CONTROLLER_REMOTE_EVENTS: [&str; 5] = [
    API_SESSION_ACTIVITY,
    API_SESSION_ADDED,
    API_SESSION_ERROR,
    API_SESSION_REMOVED,
    API_SESSION_STATUS,
];
