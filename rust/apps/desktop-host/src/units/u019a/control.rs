//! Desktop Host task admission, quit inspection, operation delivery, CLI path,
//! platform-session publication, file-drag verification, and IPC validation.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use dsh_prelude::serde_json::Value;

/// Agent facts needed by Desktop task inspection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentTaskFacts {
    pub id: String,
    pub status: String,
    pub next_turn_len: usize,
    pub next_step_len: usize,
}

/// Job facts needed by Desktop task inspection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JobTaskFacts {
    pub agent_id: Option<String>,
    pub status: String,
}

/// Whether stopping now interrupts running agents, queued messages, or jobs.
pub fn has_desktop_active_tasks(agents: &[AgentTaskFacts], jobs: &[JobTaskFacts]) -> bool {
    agents.iter().any(|agent| {
        agent.status == "running" || agent.next_turn_len > 0 || agent.next_step_len > 0
    }) || jobs
        .iter()
        .any(|job| matches!(job.status.as_str(), "running" | "stopping"))
}

/// Update-admission action accepted over the private control channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdateTaskAction {
    Inspect,
    Lock,
    Unlock,
}

impl UpdateTaskAction {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "inspect" => Some(Self::Inspect),
            "lock" => Some(Self::Lock),
            "unlock" => Some(Self::Unlock),
            _ => None,
        }
    }
}

/// State machine for update admission. Request draining is represented as a
/// count because individual async request ownership stays in the connection layer.
#[derive(Clone, Debug, Default)]
pub struct DesktopUpdateTaskControl {
    locked: bool,
    lock_generation: u64,
    stopped: bool,
    pending_requests: usize,
}

impl DesktopUpdateTaskControl {
    pub fn stop(&mut self) {
        self.stopped = true;
    }

    /// Admit one request or reject it with HTTP 503 while locked.
    pub fn admit_request(&mut self) -> Result<(), u16> {
        if self.locked {
            Err(503)
        } else {
            self.pending_requests += 1;
            Ok(())
        }
    }

    pub fn finish_request(&mut self) {
        self.pending_requests = self.pending_requests.saturating_sub(1);
    }

    /// Apply inspect/lock/unlock. `active` is evaluated by the caller after any
    /// required drain so read requests do not count as work.
    pub fn apply(
        &mut self,
        action: UpdateTaskAction,
        active_once_drained: impl FnOnce() -> bool,
    ) -> Result<bool, String> {
        if self.stopped {
            return Err("desktop update: Host is stopping".into());
        }
        match action {
            UpdateTaskAction::Unlock => {
                self.locked = false;
                self.lock_generation += 1;
            }
            UpdateTaskAction::Lock => {
                self.locked = true;
                self.lock_generation += 1;
                // Native async integration awaits the actual request set before
                // calling this commit point. A nonzero count means the caller
                // violated that contract.
                if self.pending_requests != 0 {
                    return Err("desktop update: admitted requests are still draining".into());
                }
            }
            UpdateTaskAction::Inspect => {}
        }
        Ok(active_once_drained())
    }
}

/// What quitting the Host now would affect.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DesktopQuitInspection {
    pub active_tasks: bool,
    pub scheduled_tasks: bool,
}

/// Conservative error response used when the inspector is unavailable: the
/// shell treats unknown state as interruptible work and asks before quitting.
pub fn unavailable_quit_inspection(error: &str) -> (DesktopQuitInspection, String) {
    (
        DesktopQuitInspection {
            active_tasks: true,
            scheduled_tasks: false,
        },
        error.to_owned(),
    )
}

/// Fold workspace/session-activity kinds for loaded sessions.
pub fn has_scheduled_tasks(activity_kinds: impl IntoIterator<Item = String>) -> bool {
    activity_kinds.into_iter().any(|kind| kind == "schedule")
}

/// Bounded delivery of plugin-manager operations to the shell.
#[derive(Clone, Debug)]
pub struct OperationDiagnosticBudget {
    max_pending: usize,
    pending: usize,
    dropped: u64,
    closed: bool,
}

impl OperationDiagnosticBudget {
    pub fn new(max_pending: usize) -> Result<Self, String> {
        if max_pending == 0 {
            return Err("Invalid diagnostic delivery budget".into());
        }
        Ok(Self {
            max_pending,
            pending: 0,
            dropped: 0,
            closed: false,
        })
    }

    /// Decide whether one parsed operation can enter transport. Returns the
    /// cumulative transportDropped count that must be embedded in the record.
    pub fn admit(&mut self, parse_succeeded: bool) -> Option<u64> {
        if self.closed || self.pending >= self.max_pending || !parse_succeeded {
            self.dropped += 1;
            return None;
        }
        self.pending += 1;
        Some(self.dropped)
    }

    pub fn complete(&mut self, send_succeeded: bool) {
        self.pending = self.pending.saturating_sub(1);
        if !send_succeeded {
            self.dropped += 1;
        }
    }

    pub fn close(&mut self) {
        self.closed = true;
    }

    pub fn dropped(&self) -> u64 {
        self.dropped
    }
}

/// Locate the archive containing a packaged runtime.
pub fn runtime_archive_path(runtime_dir: &Path) -> Option<PathBuf> {
    let parent = runtime_dir.parent()?;
    (parent.file_name().is_some_and(|name| name == "app.asar")).then(|| parent.to_path_buf())
}

/// Environment/PATH pair used for Desktop's bundled pnpm launcher.
pub fn desktop_package_manager_path(support_dir: &Path, parent_path: &str) -> String {
    format!(
        "{}{}{}",
        support_dir.join("bin").display(),
        std::path::MAIN_SEPARATOR,
        parent_path
    )
}

/// Platform-session publication state: every provider removal/stream terminal
/// publishes null, and disposal always publishes null exactly once more.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PlatformSessionPublisher<T> {
    pub current: Option<T>,
    pub cleared: bool,
}

impl<T> PlatformSessionPublisher<T> {
    pub fn publish_session(&mut self, session: T) {
        self.current = Some(session);
        self.cleared = false;
    }

    pub fn clear(&mut self) {
        self.current = None;
        self.cleared = true;
    }
}

/// SHA-256 implementation used to verify drag resources without trusting a
/// renderer-supplied hash. This is a compact exact implementation of FIPS 180-4.
pub fn sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h = [
        0x6a09e667u32,
        0xbb67ae85,
        0x3c6ef372,
        0xa54ff53a,
        0x510e527f,
        0x9b05688c,
        0x1f83d9ab,
        0x5be0cd19,
    ];
    let bit_len = (data.len() as u64) * 8;
    let mut padded = data.to_vec();
    padded.push(0x80);
    while padded.len() % 64 != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());
    for block in padded.chunks_exact(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                block[i * 4],
                block[i * 4 + 1],
                block[i * 4 + 2],
                block[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }
    h.iter().map(|word| format!("{word:08x}")).collect()
}

/// Verified Host-local drag resource.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalDragResource {
    pub path: PathBuf,
    pub sha256: String,
    pub size: u64,
}

/// Verify bytes and metadata captured across the complete read. The composed
/// filesystem performs path authorization; this final pure check reproduces
/// the unmodified-file fence.
pub fn verified_drag_resource(
    path: PathBuf,
    before_size: u64,
    before_version: &str,
    after_size: u64,
    after_version: &str,
    bytes: &[u8],
) -> Option<LocalDragResource> {
    if before_size != after_size
        || before_version != after_version
        || bytes.len() as u64 != before_size
    {
        return None;
    }
    Some(LocalDragResource {
        path,
        sha256: sha256_hex(bytes),
        size: before_size,
    })
}

/// Private control message after structural validation.
#[derive(Clone, Debug, PartialEq)]
pub enum DesktopHostControlMessage {
    Shutdown,
    FileDragCancel {
        request_id: u64,
    },
    FileDragResource {
        request_id: u64,
        address: String,
    },
    QuitInspection {
        request_id: u64,
    },
    UpdateTasks {
        request_id: u64,
        action: UpdateTaskAction,
    },
    Ignored,
}

fn safe_u64(value: &Value) -> Option<u64> {
    value.as_u64().filter(|value| *value <= (i64::MAX as u64))
}

/// Parse exactly the private message families the Host owns. Malformed shapes
/// are ignored rather than failing the control channel.
pub fn parse_control_message(message: &Value) -> DesktopHostControlMessage {
    let Some(kind) = message.get("type").and_then(Value::as_str) else {
        return DesktopHostControlMessage::Ignored;
    };
    match kind {
        "shutdown" => DesktopHostControlMessage::Shutdown,
        "file-drag-cancel" => message
            .get("requestId")
            .and_then(safe_u64)
            .map(|request_id| DesktopHostControlMessage::FileDragCancel { request_id })
            .unwrap_or(DesktopHostControlMessage::Ignored),
        "file-drag-resource" => {
            let Some(request_id) = message.get("requestId").and_then(safe_u64) else {
                return DesktopHostControlMessage::Ignored;
            };
            let Some(address) = message.get("address").and_then(Value::as_str) else {
                return DesktopHostControlMessage::Ignored;
            };
            DesktopHostControlMessage::FileDragResource {
                request_id,
                address: address.to_owned(),
            }
        }
        "quit-inspection" => message
            .get("requestId")
            .and_then(safe_u64)
            .map(|request_id| DesktopHostControlMessage::QuitInspection { request_id })
            .unwrap_or(DesktopHostControlMessage::Ignored),
        "update-tasks" => {
            let Some(request_id) = message.get("requestId").and_then(safe_u64) else {
                return DesktopHostControlMessage::Ignored;
            };
            let Some(action) = message
                .get("action")
                .and_then(Value::as_str)
                .and_then(UpdateTaskAction::parse)
            else {
                return DesktopHostControlMessage::Ignored;
            };
            DesktopHostControlMessage::UpdateTasks { request_id, action }
        }
        _ => DesktopHostControlMessage::Ignored,
    }
}

/// Track cancellation and task lifetimes for concurrent file-drag reads.
#[derive(Clone, Debug, Default)]
pub struct FileDragRequests {
    cancellations: HashMap<u64, bool>,
    running: HashSet<u64>,
}

impl FileDragRequests {
    pub fn start(&mut self, request_id: u64) {
        self.cancellations.insert(request_id, false);
        self.running.insert(request_id);
    }

    pub fn cancel(&mut self, request_id: u64) {
        if self.running.contains(&request_id) {
            self.cancellations.insert(request_id, true);
        }
    }

    pub fn finish(&mut self, request_id: u64) {
        self.running.remove(&request_id);
        self.cancellations.remove(&request_id);
    }

    pub fn cancel_all(&mut self) {
        for value in self.cancellations.values_mut() {
            *value = true;
        }
    }

    pub fn is_cancelled(&self, request_id: u64) -> bool {
        self.cancellations
            .get(&request_id)
            .copied()
            .unwrap_or(false)
    }

    pub fn all_settled(&self) -> bool {
        self.running.is_empty()
    }
}

/// Windows console event mapping. Unknown events retain native handling.
pub fn windows_console_event_result(event: u32, listeners_installed: bool) -> i32 {
    match event {
        0 | 1 if listeners_installed => 1,
        0 | 1 => 0,
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_matches_known_vector() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn active_task_rules_cover_agents_and_jobs() {
        assert!(has_desktop_active_tasks(
            &[AgentTaskFacts {
                id: "a".into(),
                status: "running".into(),
                next_turn_len: 0,
                next_step_len: 0
            }],
            &[]
        ));
        assert!(has_desktop_active_tasks(
            &[],
            &[JobTaskFacts {
                agent_id: None,
                status: "stopping".into()
            }]
        ));
        assert!(!has_desktop_active_tasks(
            &[],
            &[JobTaskFacts {
                agent_id: None,
                status: "completed".into()
            }]
        ));
    }

    #[test]
    fn malformed_control_messages_are_ignored() {
        assert_eq!(
            parse_control_message(&Value::Null),
            DesktopHostControlMessage::Ignored
        );
    }
}
