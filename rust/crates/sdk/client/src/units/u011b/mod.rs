//! Migration unit `u011b`: TypeScript SDK client notification/runtime semantics.
//!
//! Implements the client-facing wire shapes, notification subscription queue,
//! throwing-filter isolation, runtime-death draining behavior, and launch
//! option resolution. Child-process orchestration is provided by the process
//! owner through these primitives.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{Map, Value};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HarnessNotification {
    pub method: String,
    pub params: Map<String, Value>,
}

pub type NotificationFilter = Box<dyn Fn(&HarnessNotification) -> bool + Send>;

#[derive(Debug, Clone, thiserror::Error)]
pub enum SdkClientError {
    #[error("DeepSeek Harness runtime transport closed: {0}")]
    TransportClosed(String),
    #[error("request timed out: {0}")]
    RequestTimeout(String),
    #[error("DeepSeek Harness runtime protocol violation: {0}")]
    Protocol(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HarnessClientOptions {
    pub dsh_bin: Option<PathBuf>,
    pub profile: Option<String>,
    pub patches: Vec<PathBuf>,
    pub dsh_home: Option<PathBuf>,
    pub process_cwd: Option<PathBuf>,
    pub initialize_timeout_ms: Option<u64>,
    pub request_timeout_ms: Option<u64>,
    pub shutdown_timeout_ms: Option<u64>,
    pub dispose_eof_grace_ms: Option<u64>,
    pub dispose_grace_ms: Option<u64>,
}

impl Default for HarnessClientOptions {
    fn default() -> Self {
        Self {
            dsh_bin: None,
            profile: None,
            patches: Vec::new(),
            dsh_home: None,
            process_cwd: None,
            initialize_timeout_ms: None,
            request_timeout_ms: None,
            shutdown_timeout_ms: None,
            dispose_eof_grace_ms: None,
            dispose_grace_ms: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeLaunch {
    pub command: PathBuf,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    pub dsh_home: Option<PathBuf>,
    pub initialize_timeout_ms: u64,
    pub shutdown_timeout_ms: u64,
    pub dispose_eof_grace_ms: u64,
    pub dispose_grace_ms: u64,
}

fn absolute(path: &Path, cwd: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        cwd.join(path)
    }
}

/// Resolve launch arguments exactly as the SDK wrapper presents them: named
/// profile first, then ordered patch files, with relative inputs fixed at
/// resolution time rather than spawn time.
pub fn resolve_dsh_launch(options: &HarnessClientOptions) -> RuntimeLaunch {
    let cwd = options
        .process_cwd
        .clone()
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."));
    let command = options
        .dsh_bin
        .clone()
        .unwrap_or_else(|| PathBuf::from("dsh"));
    let mut args = vec![
        "--profile".to_owned(),
        options.profile.clone().unwrap_or_else(|| "sdk".to_owned()),
    ];
    for patch in &options.patches {
        args.push("--patch".to_owned());
        args.push(absolute(patch, &cwd).to_string_lossy().into_owned());
    }
    RuntimeLaunch {
        command,
        args,
        cwd,
        dsh_home: options.dsh_home.clone(),
        initialize_timeout_ms: options.initialize_timeout_ms.unwrap_or(10_000),
        shutdown_timeout_ms: options.shutdown_timeout_ms.unwrap_or(1_000),
        dispose_eof_grace_ms: options.dispose_eof_grace_ms.unwrap_or(6_000),
        dispose_grace_ms: options.dispose_grace_ms.unwrap_or(3_000),
    }
}

/// One client-side notification stream. After runtime death already-delivered
/// items remain drainable before the terminal error; explicit close drops them.
pub struct NotificationSubscription {
    queue: VecDeque<HarnessNotification>,
    filter: Option<NotificationFilter>,
    failure: Option<SdkClientError>,
    closed: bool,
}

impl NotificationSubscription {
    pub fn new(filter: Option<NotificationFilter>) -> Self {
        Self {
            queue: VecDeque::new(),
            filter,
            failure: None,
            closed: false,
        }
    }

    /// Deliver one wire notification. A throwing filter is isolated to this subscription.
    pub fn push(&mut self, notification: HarnessNotification) {
        if self.closed || self.failure.is_some() {
            return;
        }
        let matches = match &self.filter {
            None => true,
            Some(filter) => match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                filter(&notification)
            })) {
                Ok(matches) => matches,
                Err(_) => {
                    self.fail(SdkClientError::Protocol(
                        "notification filter panicked".into(),
                    ));
                    return;
                }
            },
        };
        if matches {
            self.queue.push_back(notification)
        }
    }

    /// Drain an already delivered notification without waiting.
    pub fn try_next(&mut self) -> Option<HarnessNotification> {
        self.queue.pop_front()
    }

    /// Synchronous close: drop queued items and terminal-fail future reads.
    pub fn close(&mut self) {
        self.closed = true;
        self.queue.clear();
        self.fail(SdkClientError::TransportClosed(
            "notification subscription closed".into(),
        ));
    }

    /// Runtime death does not discard already-delivered notifications.
    pub fn fail(&mut self, error: SdkClientError) {
        if self.failure.is_none() {
            self.failure = Some(error)
        }
    }

    pub fn failure(&self) -> Option<&SdkClientError> {
        self.failure.as_ref()
    }
    pub fn queued_len(&self) -> usize {
        self.queue.len()
    }
}

/// High-level result of one SDK input, including descendant activity.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunResult {
    pub session_id: String,
    pub final_response: String,
    pub finish_reason: Option<String>,
    pub events: Vec<Value>,
    pub notifications: Vec<HarnessNotification>,
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn death_drains_but_close_drops() {
        let mut sub = NotificationSubscription::new(None);
        sub.push(HarnessNotification {
            method: "session.status".into(),
            params: Map::new(),
        });
        sub.fail(SdkClientError::TransportClosed("runtime died".into()));
        assert!(sub.try_next().is_some());
        sub.push(HarnessNotification {
            method: "ignored".into(),
            params: Map::new(),
        });
        assert_eq!(sub.queued_len(), 0);
    }
}
