//! Waiting for one package run's process tree to disappear before touching the profile.

use std::sync::Arc;
use std::time::{Duration, Instant};

/// How long a terminated tree may take to disappear before the caller stops waiting.
pub const TREE_WAIT_MS: u64 = 5_000;
/// Poll cadence while waiting for a terminated tree to disappear.
pub const TREE_POLL_MS: u64 = 15;

/// The process (or process group) one run occupies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RunTree {
    pub pid: Option<i32>,
    pub grouped: bool,
}

/// Injectable process operations, so every platform's probing is testable on any host.
pub struct RunTreeInternals {
    pub platform: Option<&'static str>,
    pub alive: Option<Arc<dyn Fn(i32) -> bool + Send + Sync>>,
    pub wait_ms: Option<u64>,
}

impl Default for RunTreeInternals {
    fn default() -> Self {
        Self {
            platform: None,
            alive: None,
            wait_ms: None,
        }
    }
}

pub fn node_platform() -> &'static str {
    match std::env::consts::OS {
        "macos" => "darwin",
        "windows" => "win32",
        "solaris" | "illumos" => "sunos",
        other => other,
    }
}

/// Whether one run leads its own process group.
pub fn leads_own_group(execution: &str, platform: &str) -> bool {
    execution == "service" && platform != "win32"
}

fn target_of(pid: i32, grouped: bool, platform: &str) -> i32 {
    if platform != "win32" && grouped {
        -pid
    } else {
        pid
    }
}

fn host_alive(target: i32) -> bool {
    #[cfg(unix)]
    {
        unsafe { libc::kill(target, 0) == 0 }
    }
    #[cfg(not(unix))]
    {
        let _ = target;
        false
    }
}

/// Whether any member of a run's tree is still alive.
pub fn tree_alive(tree: RunTree, internals: &RunTreeInternals) -> bool {
    let Some(pid) = tree.pid else { return false };
    let platform = internals.platform.unwrap_or(node_platform());
    if let Some(alive) = &internals.alive {
        alive(target_of(pid, tree.grouped, platform))
    } else {
        host_alive(target_of(pid, tree.grouped, platform))
    }
}

/// Testable/liveness-injectable form used by process orchestration.
pub fn tree_alive_with(tree: RunTree, platform: &str, mut alive: impl FnMut(i32) -> bool) -> bool {
    let Some(pid) = tree.pid else { return false };
    alive(target_of(pid, tree.grouped, platform))
}

/// Wait until a terminated run's tree is gone, bounded by `TREE_WAIT_MS` unless injected.
pub async fn await_tree_gone(tree: RunTree, internals: &RunTreeInternals) {
    let deadline =
        Instant::now() + Duration::from_millis(internals.wait_ms.unwrap_or(TREE_WAIT_MS));
    while tree_alive(tree, internals) {
        if Instant::now() >= deadline {
            return;
        }
        dsh_prelude::tokio::time::sleep(Duration::from_millis(TREE_POLL_MS)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn posix_group_target_is_negative() {
        assert!(leads_own_group("service", "linux"));
        assert!(!leads_own_group("service", "win32"));
        assert!(!leads_own_group("cli", "linux"));
        let mut targets = Vec::new();
        assert!(tree_alive_with(
            RunTree {
                pid: Some(42),
                grouped: true
            },
            "linux",
            |target| {
                targets.push(target);
                true
            }
        ));
        assert_eq!(targets, [-42]);
        assert!(!tree_alive_with(
            RunTree {
                pid: None,
                grouped: true
            },
            "linux",
            |_| true
        ));
    }

    #[test]
    fn injected_liveness_is_used() {
        let probe = |target: i32| target == -7;
        let internals = RunTreeInternals {
            platform: Some("linux"),
            alive: Some(&probe),
            wait_ms: None,
        };
        assert!(tree_alive(
            RunTree {
                pid: Some(7),
                grouped: true
            },
            &internals
        ));
    }
}
