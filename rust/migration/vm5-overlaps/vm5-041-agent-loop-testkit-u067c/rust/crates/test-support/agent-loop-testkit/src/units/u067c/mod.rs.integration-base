//! Shared service mounting vocabulary, Inbox stubs, and working-directory fixtures
//! for agent-loop tests.

use std::collections::{HashMap, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};

/// Boundary whose pending input an agent turn admits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum InboxTarget {
    NextStep,
    NextTurn,
}

/// Minimal user-message shape used by structural loop tests.
#[derive(Debug, Clone, PartialEq)]
pub struct TestUserMessage {
    pub text: String,
    pub turn: u32,
}

/// Scripted Inbox double: tests push input at boundaries and the production-shaped
/// claim operation drains next-step input followed by one next-turn input.
#[derive(Debug, Default)]
pub struct InboxStub {
    pending: HashMap<InboxTarget, VecDeque<TestUserMessage>>,
    pub claimed: Vec<(InboxTarget, u32, Vec<TestUserMessage>)>,
}

impl InboxStub {
    pub fn push(&mut self, target: InboxTarget, message: TestUserMessage) {
        self.pending.entry(target).or_default().push_back(message);
    }

    pub fn claim(&mut self, target: InboxTarget, turn: u32) -> Vec<TestUserMessage> {
        let messages: Vec<_> = self.pending.entry(target).or_default().drain(..).collect();
        self.claimed.push((target, turn, messages.clone()));
        messages
    }

    pub fn pending_len(&self, target: InboxTarget) -> usize {
        self.pending.get(&target).map_or(0, VecDeque::len)
    }
}

pub fn create_inbox_stub() -> InboxStub {
    InboxStub::default()
}

/// Error for unsupported capability probes that a structural test intentionally omits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnsupportedCapability(pub &'static str);

impl std::fmt::Display for UnsupportedCapability {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "test double does not implement {}", self.0)
    }
}
impl std::error::Error for UnsupportedCapability {}

pub fn unsupported_inbox(operation: &'static str) -> UnsupportedCapability {
    UnsupportedCapability(operation)
}

pub fn unsupported_model(operation: &'static str) -> UnsupportedCapability {
    UnsupportedCapability(operation)
}

/// Owned temporary working-directory fixture. Removal is explicit at drop so
/// tests cannot leak process-owned directories even after failures.
pub struct WorkingDirectoryFixture {
    root: PathBuf,
}

impl WorkingDirectoryFixture {
    pub fn create(prefix: &str) -> std::io::Result<Self> {
        let root = std::env::temp_dir().join(format!(
            "dsh-test-{prefix}-{}-{}",
            std::process::id(),
            unique_counter()
        ));
        fs::create_dir_all(&root)?;
        Ok(Self { root })
    }

    pub fn path(&self) -> &Path {
        &self.root
    }

    pub fn write(&self, relative: &str, content: &str) -> std::io::Result<PathBuf> {
        if Path::new(relative).is_absolute() || relative.split('/').any(|part| part == "..") {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "fixture path must stay inside the temporary root",
            ));
        }
        let path = self.root.join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&path, content)?;
        Ok(path)
    }
}

impl Drop for WorkingDirectoryFixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn unique_counter() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

pub fn provide_working_directory_fixture(prefix: &str) -> std::io::Result<WorkingDirectoryFixture> {
    WorkingDirectoryFixture::create(prefix)
}

/// Configuration forwarded to prerequisite service plugins in full-loop tests.
/// Native Rust integration consumers own actual plugin mounting; this value keeps
/// ordering and options explicit at the cross-crate facade.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AgentLoopTestDependenciesOptions {
    pub working_directory: bool,
    pub system_prompt: Option<String>,
    pub tools_native: bool,
    pub max_parallel_sub_calls: Option<usize>,
}

/// Narrow driver facts exposed by a mounted production-loop harness.
pub struct AgentLoopTestHarness {
    pub created_sessions: Vec<String>,
}

impl AgentLoopTestHarness {
    pub fn new() -> Self {
        Self {
            created_sessions: Vec::new(),
        }
    }

    pub fn create(&mut self, id: impl Into<String>) -> String {
        let id = id.into();
        self.created_sessions.push(id.clone());
        id
    }
}

impl Default for AgentLoopTestHarness {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inbox_claim_drains_and_records_boundary() {
        let mut inbox = create_inbox_stub();
        inbox.push(
            InboxTarget::NextTurn,
            TestUserMessage {
                text: "hi".into(),
                turn: 1,
            },
        );
        assert_eq!(inbox.claim(InboxTarget::NextTurn, 1).len(), 1);
        assert_eq!(inbox.pending_len(InboxTarget::NextTurn), 0);
    }

    #[test]
    fn working_directory_is_scoped_and_removed() {
        let fixture = provide_working_directory_fixture("unit").unwrap();
        let root = fixture.path().to_path_buf();
        fixture.write("a/b.txt", "x").unwrap();
        assert!(root.join("a/b.txt").exists());
        drop(fixture);
        assert!(!root.exists());
    }
}
