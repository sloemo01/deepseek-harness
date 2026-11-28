//! Desktop Host child protocol, validation, control correlation, and shutdown policy.
//!
//! Electron Node-mode process spawning is replaced by a narrow child-channel seam. Message
//! admission, credential ownership rules, response correlation, deadlines, failure publication,
//! and graceful-shutdown decisions are implemented here without trusting renderer input.

use std::{collections::HashMap, time::Duration};

use dsh_prelude::{serde_json::Value, tokio, uuid::Uuid};
use url::Url;

use crate::units::u015c::operation_record::{PluginOperationRecord, parse_plugin_operation_record};

pub const QUIT_INSPECTION_DEADLINE_MS: u64 = 2_000;
pub const UPDATE_TASKS_DEADLINE_MS: u64 = 10_000;
pub const FILE_DRAG_DEADLINE_MS: u64 = 12_000;
pub const HOST_SHUTDOWN_GRACE_MS: u64 = 10_000;
pub const HOST_SIGTERM_GRACE_MS: u64 = 5_000;
pub const HOST_SIGKILL_GRACE_MS: u64 = 5_000;
pub const MAX_HOST_DIAGNOSTIC_CHARS: usize = 64 * 1024;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PlatformSession {
    pub origin: String,
    pub token: String,
    pub user_id: Option<String>,
    pub embedded_page_dist: Option<String>,
    pub request_headers: Option<HashMap<String, String>>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum DesktopHostEvent {
    Ready {
        url: String,
        injections: Option<Vec<Value>>,
    },
    Fatal {
        message: String,
        diagnostic: Option<String>,
    },
    PlatformSession {
        session: Option<PlatformSession>,
    },
    Starting {
        run_id: Uuid,
    },
    ShutdownComplete,
    FileDragResource {
        request_id: u64,
        resource: Option<HostFileDragResource>,
        error: Option<String>,
    },
    UpdateTasks {
        request_id: u64,
        active: bool,
        error: Option<String>,
    },
    QuitInspection {
        request_id: u64,
        active_tasks: bool,
        scheduled_tasks: bool,
        error: Option<String>,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HostFileDragResource {
    pub path: String,
    pub sha256: String,
    pub size: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DesktopQuitInspection {
    pub active_tasks: bool,
    pub scheduled_tasks: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DesktopHostReady {
    pub url: String,
    pub injections: Option<Vec<Value>>,
    pub authentication_cookie: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DesktopHostFatalError {
    pub message: String,
    pub diagnostic: Option<String>,
}

impl std::fmt::Display for DesktopHostFatalError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for DesktopHostFatalError {}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DesktopHostUncleanExitError(pub String);

impl std::fmt::Display for DesktopHostUncleanExitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for DesktopHostUncleanExitError {}

pub fn is_owned_host_url(value: &str) -> bool {
    let Ok(url) = Url::parse(value) else {
        return false;
    };
    matches!(url.scheme(), "http" | "https")
        && url.host_str() == Some("127.0.0.1")
        && url.username().is_empty()
        && url.password().is_none()
        && url.path() == "/"
        && url.query().is_none()
        && url.fragment().is_none()
}

fn lower_sha256(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
}

fn forbidden_header(name: &str) -> bool {
    matches!(
        name,
        "authorization"
            | "x-dsh-auth-token"
            | "host"
            | "content-length"
            | "transfer-encoding"
            | "connection"
            | "content-type"
    )
}

fn valid_platform_session(value: &Value) -> bool {
    if value.is_null() {
        return true;
    }
    let Some(object) = value.as_object() else {
        return false;
    };
    let (Some(origin), Some(token)) = (
        object.get("origin").and_then(Value::as_str),
        object.get("token").and_then(Value::as_str),
    ) else {
        return false;
    };
    if token.is_empty() {
        return false;
    }
    if !object.contains_key("userId") {
        return false;
    }
    match object.get("userId") {
        Some(Value::Null) => {}
        Some(Value::String(user)) if !user.is_empty() => {}
        _ => return false,
    }
    if object.contains_key("embeddedPageDist") && !object["embeddedPageDist"].is_string() {
        return false;
    }
    if let Some(headers) = object.get("requestHeaders") {
        let Some(headers) = headers.as_object() else {
            return false;
        };
        for (name, value) in headers {
            if !value.is_string()
                || name != &name.to_lowercase()
                || value
                    .as_str()
                    .is_some_and(|value| value.contains(['\r', '\n']))
                || forbidden_header(name)
            {
                return false;
            }
        }
    }
    let Ok(url) = Url::parse(origin) else {
        return false;
    };
    if url.origin().ascii_serialization() != origin
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return false;
    }
    url.scheme() == "https"
        || (url.scheme() == "http"
            && matches!(
                url.host_str(),
                Some("localhost" | "127.0.0.1" | "::1" | "[::1]")
            ))
}

fn safe_integer(value: &Value) -> Option<u64> {
    value.as_u64().filter(|value| *value <= (1u64 << 53) - 1)
}

fn parse_platform_session(value: &Value) -> Option<PlatformSession> {
    if value.is_null() {
        return None;
    }
    let object = value.as_object()?;
    Some(PlatformSession {
        origin: object.get("origin")?.as_str()?.to_string(),
        token: object.get("token")?.as_str()?.to_string(),
        user_id: object
            .get("userId")
            .and_then(|value| value.as_str())
            .map(str::to_string),
        embedded_page_dist: object
            .get("embeddedPageDist")
            .and_then(Value::as_str)
            .map(str::to_string),
        request_headers: object
            .get("requestHeaders")
            .and_then(Value::as_object)
            .map(|headers| {
                headers
                    .iter()
                    .filter_map(|(name, value)| {
                        value
                            .as_str()
                            .map(|value| (name.clone(), value.to_string()))
                    })
                    .collect()
            }),
    })
}

/// Validate one untrusted child IPC message. Malformed input is never coerced.
pub fn parse_desktop_host_event(message: &Value) -> Option<DesktopHostEvent> {
    let object = message.as_object()?;
    match object.get("type")?.as_str()? {
        "starting" => {
            let run_id = Uuid::parse_str(object.get("runId")?.as_str()?).ok()?;
            Some(DesktopHostEvent::Starting { run_id })
        }
        "shutdown-complete" => Some(DesktopHostEvent::ShutdownComplete),
        "ready" => {
            let url = object.get("url")?.as_str()?;
            if !is_owned_host_url(url) {
                return None;
            }
            Some(DesktopHostEvent::Ready {
                url: url.to_string(),
                injections: object.get("injections").and_then(Value::as_array).cloned(),
            })
        }
        "platform-session" => {
            let session_value = object.get("session")?;
            if !valid_platform_session(session_value) {
                return None;
            }
            Some(DesktopHostEvent::PlatformSession {
                session: parse_platform_session(session_value),
            })
        }
        "fatal" => {
            let message = object.get("message")?.as_str()?;
            let diagnostic = object
                .get("diagnostic")
                .and_then(Value::as_str)
                .map(str::to_string);
            if object.contains_key("diagnostic") && !object["diagnostic"].is_string() {
                return None;
            }
            Some(DesktopHostEvent::Fatal {
                message: message.to_string(),
                diagnostic,
            })
        }
        "update-tasks" => {
            let request_id = safe_integer(object.get("requestId")?)?;
            let active = object.get("active")?.as_bool()?;
            let error = object
                .get("error")
                .and_then(Value::as_str)
                .map(str::to_string);
            if object.contains_key("error") && !object["error"].is_string() {
                return None;
            }
            Some(DesktopHostEvent::UpdateTasks {
                request_id,
                active,
                error,
            })
        }
        "file-drag-resource" => {
            let request_id = safe_integer(object.get("requestId")?)?;
            let error = object
                .get("error")
                .and_then(Value::as_str)
                .map(str::to_string);
            if object.contains_key("error") && !object["error"].is_string() {
                return None;
            }
            let resource_value = object.get("resource")?;
            let resource = if resource_value.is_null() {
                None
            } else {
                let resource = resource_value.as_object()?;
                let path = resource.get("path")?.as_str()?.to_string();
                let sha256 = resource.get("sha256")?.as_str()?;
                if !lower_sha256(sha256) {
                    return None;
                }
                let size = safe_integer(resource.get("size")?)?;
                Some(HostFileDragResource {
                    path,
                    sha256: sha256.to_string(),
                    size,
                })
            };
            Some(DesktopHostEvent::FileDragResource {
                request_id,
                resource,
                error,
            })
        }
        "quit-inspection" => {
            let request_id = safe_integer(object.get("requestId")?)?;
            let active_tasks = object.get("activeTasks")?.as_bool()?;
            let scheduled_tasks = object.get("scheduledTasks")?.as_bool()?;
            let error = object
                .get("error")
                .and_then(Value::as_str)
                .map(str::to_string);
            if object.contains_key("error") && !object["error"].is_string() {
                return None;
            }
            Some(DesktopHostEvent::QuitInspection {
                request_id,
                active_tasks,
                scheduled_tasks,
                error,
            })
        }
        _ => None,
    }
}

pub fn parse_host_plugin_operation(
    message: &Value,
    current_run_id: Option<Uuid>,
) -> Option<PluginOperationRecord> {
    if message.get("type")?.as_str()? != "plugin-operation" {
        return None;
    }
    let record = parse_plugin_operation_record(message.get("record")?)?;
    (Some(&record.run_id) == current_run_id.as_ref()).then_some(record)
}

/// Correlates shell control requests and validates that replies answer the operation requested.
#[derive(Debug, Default)]
pub struct DesktopHostControlCorrelator {
    next_control_id: u64,
    pending: HashMap<u64, &'static str>,
}

impl DesktopHostControlCorrelator {
    pub fn begin(&mut self, kind: &'static str) -> u64 {
        self.next_control_id = self.next_control_id.max(1);
        let id = self.next_control_id;
        self.next_control_id += 1;
        self.pending.insert(id, kind);
        id
    }

    pub fn complete(
        &mut self,
        event: &DesktopHostEvent,
    ) -> Result<Option<DesktopHostEvent>, String> {
        let (id, kind, error) = match event {
            DesktopHostEvent::UpdateTasks {
                request_id, error, ..
            } => (*request_id, "update-tasks", error.clone()),
            DesktopHostEvent::FileDragResource {
                request_id, error, ..
            } => (*request_id, "file-drag-resource", error.clone()),
            DesktopHostEvent::QuitInspection {
                request_id, error, ..
            } => (*request_id, "quit-inspection", error.clone()),
            _ => return Ok(None),
        };
        let Some(expected) = self.pending.remove(&id) else {
            return Ok(None);
        };
        if let Some(error) = error {
            return Err(error);
        }
        if expected != kind {
            return Err(match expected {
                "update-tasks" => {
                    "desktop update: Host answered with a different control response".to_string()
                }
                "quit-inspection" => {
                    "desktop quit: Host answered with a different control response".to_string()
                }
                _ => "Host returned a different control response".to_string(),
            });
        }
        Ok(Some(event.clone()))
    }

    pub fn fail_all(&mut self) -> Vec<u64> {
        self.pending.drain().map(|(id, _)| id).collect()
    }
}

/// Append bounded child stderr exactly as the process supervisor does.
pub fn append_bounded_stderr(current: &mut String, chunk: &str) {
    current.push_str(chunk);
    let excess = current
        .chars()
        .count()
        .saturating_sub(MAX_HOST_DIAGNOSTIC_CHARS);
    if excess > 0 {
        *current = current.chars().skip(excess).collect();
    }
}

pub fn host_exit_message(code: Option<i32>, stderr: &str) -> String {
    let suffix = if stderr.trim().is_empty() {
        String::new()
    } else {
        format!(": {}", stderr.trim())
    };
    match code {
        Some(0) | None => format!("dsh desktop host stopped{suffix}"),
        Some(code) => format!("dsh desktop host exited with {code}{suffix}"),
    }
}

pub async fn exits_within(exit: impl std::future::Future<Output = ()>, milliseconds: u64) -> bool {
    tokio::time::timeout(Duration::from_millis(milliseconds), exit)
        .await
        .is_ok()
}

pub fn unclean_exit_diagnostic(
    exit_code: Option<i32>,
    signal: Option<&str>,
    shutdown_acknowledged: bool,
    graceful_deadline_exceeded: bool,
) -> DesktopHostUncleanExitError {
    DesktopHostUncleanExitError(format!(
        "desktop update: Host did not complete graceful task teardown (exit {}, signal {}, shutdown acknowledged {}, graceful deadline exceeded {})",
        exit_code.map_or_else(|| "null".to_string(), |code| code.to_string()),
        signal.unwrap_or("null"),
        shutdown_acknowledged,
        graceful_deadline_exceeded,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn owned_host_url_is_loopback_root_only() {
        assert!(is_owned_host_url("http://127.0.0.1:3080/"));
        assert!(!is_owned_host_url("http://localhost:3080/"));
        assert!(!is_owned_host_url("http://127.0.0.1:3080/api"));
        assert!(!is_owned_host_url("http://user@127.0.0.1:3080/"));
    }

    #[test]
    fn validates_host_events_and_control_replies() {
        let ready =
            parse_desktop_host_event(&json!({"type":"ready","url":"http://127.0.0.1:3080/"}))
                .unwrap();
        assert!(matches!(ready, DesktopHostEvent::Ready { .. }));
        assert!(
            parse_desktop_host_event(&json!({"type":"ready","url":"http://localhost:3080/"}))
                .is_none()
        );
        let mut correlator = DesktopHostControlCorrelator::default();
        let id = correlator.begin("update-tasks");
        let event =
            parse_desktop_host_event(&json!({"type":"update-tasks","requestId":id,"active":true}))
                .unwrap();
        assert_eq!(correlator.complete(&event).unwrap(), Some(event));
    }

    #[test]
    fn platform_session_rejects_privileged_headers_and_bad_origins() {
        assert!(parse_desktop_host_event(&json!({"type":"platform-session","session":{"origin":"https://platform.example.com","token":"x","userId":null,"requestHeaders":{"x-test":"ok"}}})).is_some());
        assert!(parse_desktop_host_event(&json!({"type":"platform-session","session":{"origin":"https://platform.example.com","token":"x","userId":null,"requestHeaders":{"authorization":"bad"}}})).is_none());
        assert!(parse_desktop_host_event(&json!({"type":"platform-session","session":{"origin":"http://example.com","token":"x","userId":null}})).is_none());
    }
}
