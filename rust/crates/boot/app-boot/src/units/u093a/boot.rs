//! Startup audit policy and fail-loud process behavior.
//!
//! The runtime-specific Loader adapter supplies [`InactiveEntry`] rows after the
//! tree settles; this module owns the externally visible startup policy and the
//! exact diagnostic shape. Optional failures warn and successful siblings keep
//! running. Bootstrap include failures and globally required entries reject boot
//! after disposal, as in the TypeScript host.

use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub const FAIL_LOUD_RELEASE_TIMEOUT_MS: u64 = 2_000;

/// Entry ids whose presence defines a usable DSH application.
pub fn required_startup_entry_ids() -> BTreeSet<&'static str> {
    [
        "agent-loop",
        "tool-executor-native",
        "tool-executor-ptc",
        "webserver",
        "web-runtime",
        "modules",
        "connection",
        "headless-runner",
        "acp",
        "sdk-jsonrpc-server",
    ]
    .into_iter()
    .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FiberState {
    Pending,
    Activating,
    Active,
    Failed,
    Disposed,
}

#[derive(Debug, Clone, PartialEq)]
pub enum EntryOutcome {
    Failed {
        error: String,
        phase: Option<String>,
    },
    Pending {
        missing: Vec<String>,
    },
}

impl EntryOutcome {
    pub fn failed(error: impl Into<String>) -> Self {
        Self::Failed {
            error: error.into(),
            phase: None,
        }
    }
}

/// Inactive plugin metadata without retaining its runtime context or fiber.
#[derive(Debug, Clone, PartialEq)]
pub struct InactiveEntry {
    pub bootstrap_include: bool,
    pub id: String,
    pub name: String,
    pub fiber_state: Option<FiberState>,
    pub outcome: EntryOutcome,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartupEntryDiagnostic {
    pub id: String,
    pub module: String,
    pub required: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fiber_state: Option<FiberState>,
    pub failed: bool,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StartupError {
    pub message: String,
    pub entries: Vec<StartupEntryDiagnostic>,
}

impl std::fmt::Display for StartupError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for StartupError {}

fn failure_detail(outcome: &EntryOutcome, stacks: bool) -> String {
    match outcome {
        EntryOutcome::Failed { error, phase } => {
            let error = if stacks {
                error.clone()
            } else {
                error.lines().next().unwrap_or(error).to_owned()
            };
            format!(
                "{}{}",
                phase
                    .as_deref()
                    .map(|phase| format!("{phase}: "))
                    .unwrap_or_default(),
                error
            )
        }
        EntryOutcome::Pending { .. } => String::new(),
    }
}

/// Stable per-entry text for reload comparisons and optional warnings.
pub fn inactive_diagnostic(entry: &InactiveEntry, stacks: bool) -> String {
    let detail = match &entry.outcome {
        EntryOutcome::Failed { .. } => failure_detail(&entry.outcome, stacks),
        EntryOutcome::Pending { missing } => format!(
            "pending (waiting for {}: {})",
            if missing.len() == 1 {
                "service"
            } else {
                "services"
            },
            if missing.is_empty() {
                "unknown".into()
            } else {
                missing.join(", ")
            }
        ),
    };
    format!("{} ({}): {}", entry.id, entry.name, detail)
}

/// Render optional-only warnings without changing startup policy.
pub fn activation_diagnostic(bin_name: &str, failures: &[InactiveEntry], stacks: bool) -> String {
    let noun = if failures.len() == 1 {
        "entry"
    } else {
        "entries"
    };
    format!(
        "{}: warning: {} {} did not activate\n{}\n",
        bin_name,
        failures.len(),
        noun,
        failures
            .iter()
            .map(|failure| inactive_diagnostic(failure, stacks))
            .collect::<Vec<_>>()
            .join("\n")
    )
}

fn is_required(entry: &InactiveEntry) -> bool {
    entry.bootstrap_include || required_startup_entry_ids().contains(entry.id.as_str())
}

/// Group startup failures and pending services, marking every required entry.
pub fn startup_diagnostic(bin_name: &str, failures: &[InactiveEntry]) -> String {
    let required_count = failures.iter().filter(|entry| is_required(entry)).count();
    let mut lines = vec![format!(
        "{}: startup failed: {} required {} did not activate",
        bin_name,
        required_count,
        if required_count == 1 {
            "plugin"
        } else {
            "plugins"
        }
    )];
    let label = |entry: &InactiveEntry| {
        format!(
            "{}{}",
            entry.id,
            if is_required(entry) {
                " (required)"
            } else {
                ""
            }
        )
    };
    let failed: Vec<_> = failures
        .iter()
        .filter(|entry| matches!(entry.outcome, EntryOutcome::Failed { .. }))
        .collect();
    let mut pending: Vec<_> = failures
        .iter()
        .filter(|entry| matches!(entry.outcome, EntryOutcome::Pending { .. }))
        .collect();
    pending.sort_by_key(|entry| !is_required(entry));
    if !failed.is_empty() {
        lines.push(String::new());
        lines.push(format!("Failed plugins ({}):", failed.len()));
        for entry in failed {
            lines.push(format!("  {}", label(entry)));
            lines.push(format!("    Package: {}", entry.name));
            lines.extend(
                failure_detail(&entry.outcome, true)
                    .split('\n')
                    .map(|line| format!("    {line}")),
            );
        }
    }
    if !pending.is_empty() {
        let width = pending
            .iter()
            .map(|entry| label(entry).len())
            .max()
            .unwrap_or(6)
            .max(6)
            + 2;
        lines.push(String::new());
        lines.push(format!("Plugins waiting for services ({}):", pending.len()));
        lines.push(format!(
            "  {:width$}Missing services",
            "Plugin",
            width = width
        ));
        for entry in pending {
            let missing = match &entry.outcome {
                EntryOutcome::Pending { missing } if !missing.is_empty() => missing.join(", "),
                _ => "unknown".into(),
            };
            lines.push(format!(
                "  {:width$}{}",
                label(entry),
                missing,
                width = width
            ));
        }
    }
    lines.join("\n")
}

/// Apply DSH startup policy to a settled entry inventory.
///
/// Required ids absent from the tree and disabled required entries are ignored;
/// the inventory contains only enabled inactive rows and rejected options.
pub fn audit_startup_entries(
    bin_name: &str,
    failures: &[InactiveEntry],
) -> Result<Vec<String>, StartupError> {
    let required = failures.iter().any(is_required);
    if required {
        return Err(StartupError {
            message: startup_diagnostic(bin_name, failures),
            entries: failures
                .iter()
                .map(|entry| StartupEntryDiagnostic {
                    id: entry.id.clone(),
                    module: entry.name.clone(),
                    required: is_required(entry),
                    fiber_state: entry.fiber_state,
                    failed: matches!(entry.outcome, EntryOutcome::Failed { .. }),
                    detail: inactive_diagnostic(entry, false),
                })
                .collect(),
        });
    }
    if failures.is_empty() {
        Ok(Vec::new())
    } else {
        Ok(vec![activation_diagnostic(bin_name, failures, true)])
    }
}

/// Injectable process slice used by [`FailLoudGuard`].
pub trait FailLoudProcess {
    fn write_stderr(&mut self, chunk: &str);
    fn exit(&mut self, code: i32) -> !;
}

/// First-failure latch for fatal process failures. Runtime adapters register
/// `unhandledRejection` and `uncaughtException` and forward the throwable here.
pub struct FailLoudGuard<'a, P: FailLoudProcess> {
    bin_name: String,
    process: &'a mut P,
    exiting: bool,
}

impl<'a, P: FailLoudProcess> FailLoudGuard<'a, P> {
    pub fn new(bin_name: impl Into<String>, process: &'a mut P) -> Self {
        Self {
            bin_name: bin_name.into(),
            process,
            exiting: false,
        }
    }

    /// Report the first failure. Later failures during terminal release fall
    /// through to the already pending fatal exit and are deliberately swallowed.
    pub fn report(&mut self, error: &str, uncaught_exception: bool) {
        if self.exiting {
            return;
        }
        self.exiting = true;
        let label = if uncaught_exception {
            "fatal uncaught exception"
        } else {
            "fatal load failure"
        };
        self.process
            .write_stderr(&format!("{}: {}: {}\n", self.bin_name, label, error));
        self.process.exit(1);
    }

    pub fn exiting(&self) -> bool {
        self.exiting
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn failed(id: &str) -> InactiveEntry {
        InactiveEntry {
            bootstrap_include: false,
            id: id.into(),
            name: format!("pkg/{id}"),
            fiber_state: Some(FiberState::Failed),
            outcome: EntryOutcome::Failed {
                error: format!("{id} broke\nstack"),
                phase: None,
            },
        }
    }

    #[test]
    fn required_failures_reject_and_optional_warn() {
        let optional = vec![failed("optional")];
        let warnings = audit_startup_entries("dsh", &optional).unwrap();
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("warning: 1 entry did not activate"));
        let required = vec![failed("agent-loop")];
        let error = audit_startup_entries("dsh", &required).unwrap_err();
        assert!(error.message.contains("1 required plugin did not activate"));
        assert!(error.message.contains("agent-loop (required)"));
        assert_eq!(error.entries[0].module, "pkg/agent-loop");
    }

    #[test]
    fn startup_diagnostic_groups_failed_and_pending() {
        let pending = InactiveEntry {
            bootstrap_include: false,
            id: "agent-loop".into(),
            name: "pkg/x".into(),
            fiber_state: Some(FiberState::Pending),
            outcome: EntryOutcome::Pending {
                missing: vec!["sessions".into()],
            },
        };
        let text = startup_diagnostic("dsh", &[failed("optional"), pending]);
        assert!(text.contains("Failed plugins (1):"));
        assert!(text.contains("Plugins waiting for services (1):"));
        assert!(text.contains("sessions"));
    }
}
