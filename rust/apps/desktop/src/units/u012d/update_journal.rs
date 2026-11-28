//! Opt-in qualification evidence outside the installation directory.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use dsh_prelude::chrono::Utc;
use dsh_prelude::serde::Serialize;
use dsh_prelude::serde_json::{Value, json};
use dsh_prelude::uuid::Uuid;

use super::types::{DesktopUpdatePhase, DesktopUpdateState};

/// User and process milestones that connect update states across restarts.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DesktopUpdateJournalAction {
    Started,
    WorkspaceReady,
    WorkspaceFailed,
    CheckRequested,
    DownloadRequested,
    InstallConfirmed,
    QuitRequested,
    PolicyLoginOpened,
    PolicyLoginReturned,
    PolicyLoginCancelled,
    PolicyLoginFailed,
}

impl DesktopUpdateJournalAction {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Started => "started",
            Self::WorkspaceReady => "workspace-ready",
            Self::WorkspaceFailed => "workspace-failed",
            Self::CheckRequested => "check-requested",
            Self::DownloadRequested => "download-requested",
            Self::InstallConfirmed => "install-confirmed",
            Self::QuitRequested => "quit-requested",
            Self::PolicyLoginOpened => "policy-login-opened",
            Self::PolicyLoginReturned => "policy-login-returned",
            Self::PolicyLoginCancelled => "policy-login-cancelled",
            Self::PolicyLoginFailed => "policy-login-failed",
        }
    }
}

const ERROR_CODES: [&str; 8] = [
    "ETIMEDOUT",
    "ENOSPC",
    "ERR_INTERNET_DISCONNECTED",
    "ERR_CONNECTION_RESET",
    "ERR_CONNECTION_CLOSED",
    "ERR_NAME_NOT_RESOLVED",
    "ERR_UPDATER_INVALID_SIGNATURE",
    "ERR_UPDATER_CHECKSUM_MISMATCH",
];

/// Whitelist one update state for disk; no raw diagnostics or unexpected fields survive.
pub fn desktop_update_journal_state(state: &DesktopUpdateState) -> Value {
    let mut object = dsh_prelude::serde_json::Map::new();
    object.insert("phase".into(), json!(state.phase));
    if let Some(version) = &state.version {
        object.insert("targetVersion".into(), json!(version));
    }
    if state.phase == DesktopUpdatePhase::Downloading {
        if let Some(percent) = state.percent {
            object.insert("percent".into(), json!(percent.floor() as i64));
        }
    }
    if state.phase == DesktopUpdatePhase::Error {
        object.insert("failedOperation".into(), json!(state.failed_operation));
        let message = state.message.as_deref().unwrap_or("");
        let code = ERROR_CODES
            .iter()
            .copied()
            .find(|code| message.contains(code))
            .unwrap_or("UNCLASSIFIED");
        object.insert("errorCode".into(), json!(code));
    }
    Value::Object(object)
}

/// Process-owned JSONL evidence; every append is flushed before the caller continues.
pub struct DesktopUpdateJournal {
    pub path: PathBuf,
    version: String,
    sequence: u64,
    previous_state: Option<String>,
}

impl DesktopUpdateJournal {
    /// Create a unique evidence file in an absolute retained directory and record startup.
    pub fn new(directory: &Path, version: impl Into<String>) -> io::Result<Self> {
        if !directory.is_absolute() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "desktop update journal: directory must be absolute",
            ));
        }
        fs::create_dir_all(directory)?;
        let path = directory.join(format!(
            "{}-{}.jsonl",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis(),
            Uuid::new_v4()
        ));
        fs::write(&path, [])?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
        }
        let mut journal = Self {
            path,
            version: version.into(),
            sequence: 0,
            previous_state: None,
        };
        journal.action(DesktopUpdateJournalAction::Started)?;
        Ok(journal)
    }

    /// Append a fixed action; failures propagate so incomplete qualification is visible.
    pub fn action(&mut self, action: DesktopUpdateJournalAction) -> io::Result<()> {
        self.append(json!({ "event": action.as_str() }))
    }

    /// Retain changed states and integer progress increments exactly once.
    pub fn state(&mut self, state: &DesktopUpdateState) -> io::Result<()> {
        let fields = desktop_update_journal_state(state);
        let encoded = dsh_prelude::serde_json::to_string(&fields).unwrap_or_default();
        if self.previous_state.as_deref() == Some(encoded.as_str()) {
            return Ok(());
        }
        let mut object = dsh_prelude::serde_json::Map::new();
        object.insert("event".into(), json!("state"));
        if let Value::Object(fields) = fields {
            object.extend(fields);
        }
        self.append(Value::Object(object))?;
        self.previous_state = Some(encoded);
        Ok(())
    }

    fn append(&mut self, fields: Value) -> io::Result<()> {
        #[derive(Serialize)]
        struct Record<'a> {
            #[serde(rename = "schemaVersion")]
            schema_version: u8,
            sequence: u64,
            time: String,
            pid: u32,
            version: &'a str,
            #[serde(flatten)]
            fields: Value,
        }
        let sequence = self.sequence;
        self.sequence += 1;
        let record = Record {
            schema_version: 1,
            sequence,
            time: Utc::now().to_rfc3339(),
            pid: std::process::id(),
            version: &self.version,
            fields,
        };
        let mut encoded = dsh_prelude::serde_json::to_vec(&record)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        encoded.push(b'\n');
        use std::io::Write;
        let mut file = fs::OpenOptions::new().append(true).open(&self.path)?;
        file.write_all(&encoded)?;
        file.sync_data()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u012d::types::{DesktopUpdateOperation, DesktopUpdatePhase};

    #[test]
    fn whitelist_redacts_raw_error_and_deduplicates_states() {
        let mut state = DesktopUpdateState {
            phase: DesktopUpdatePhase::Error,
            failed_operation: Some(DesktopUpdateOperation::Download),
            message: Some("secret-token ERR_CONNECTION_RESET detail".into()),
            technical_details: Some("secret".into()),
            ..Default::default()
        };
        let value = desktop_update_journal_state(&state);
        assert_eq!(value["errorCode"], "ERR_CONNECTION_RESET");
        assert!(value.get("technicalDetails").is_none());
        state.phase = DesktopUpdatePhase::Downloading;
        state.percent = Some(4.9);
        assert_eq!(desktop_update_journal_state(&state)["percent"], 4);
    }
}
