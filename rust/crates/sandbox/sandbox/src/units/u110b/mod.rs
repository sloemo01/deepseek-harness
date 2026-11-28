use serde::{Deserialize, Serialize};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use thiserror::Error;

#[derive(Debug, Copy, Clone, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SandboxMode {
    ReadOnly,
    WorkspaceWrite,
    DangerFullAccess,
}

impl SandboxMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ReadOnly => "read-only",
            Self::WorkspaceWrite => "workspace-write",
            Self::DangerFullAccess => "danger-full-access",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Policy {
    pub mode: SandboxMode,
    pub workspace_root: PathBuf,
    pub additional_writable_roots: Vec<PathBuf>,
}

#[derive(Debug, Error)]
pub enum SandboxError {
    #[error("Invalid additional writable directory {path:?}: {detail}")]
    InvalidRoot { path: PathBuf, detail: String },
    #[error(
        "sandbox mode \"{mode}\" is requested but no sandbox backend is usable on this host; refusing to run the command unconfined."
    )]
    Unavailable { mode: &'static str },
    #[error("sandbox-local: {0}")]
    Preparation(String),
}

impl SandboxError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::InvalidRoot { .. } => "SANDBOX_INVALID_ROOT",
            Self::Unavailable { .. } => "SANDBOX_UNAVAILABLE",
            Self::Preparation(_) => "SANDBOX_PREPARATION_FAILED",
        }
    }
}

pub fn canonical_path(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

fn additional_root(path: &Path) -> Result<PathBuf, SandboxError> {
    let fail = |detail| SandboxError::InvalidRoot {
        path: path.to_path_buf(),
        detail,
    };
    if !path.is_absolute() {
        return Err(fail("expected an absolute directory".into()));
    }
    let physical = path
        .canonicalize()
        .map_err(|error| fail(format!("cannot read the directory: {error}")))?;
    if !physical.is_dir() {
        return Err(fail("expected an existing directory".into()));
    }
    if physical != path {
        return Err(fail(format!(
            "use the physical directory path {physical:?}; symlinked grants are not supported"
        )));
    }
    Ok(physical)
}

impl Policy {
    pub fn workspace_writable_roots(&self) -> Result<Vec<PathBuf>, SandboxError> {
        if self.mode != SandboxMode::WorkspaceWrite {
            return Ok(Vec::new());
        }
        if !self.workspace_root.is_absolute() {
            return Err(SandboxError::Preparation(
                "workspace root must be absolute".into(),
            ));
        }
        let mut roots = vec![canonical_path(&self.workspace_root)];
        for extra in &self.additional_writable_roots {
            push_unique(&mut roots, additional_root(extra)?);
        }
        Ok(roots)
    }

    pub fn writable_roots(&self) -> Result<Vec<PathBuf>, SandboxError> {
        let mut roots = self.workspace_writable_roots()?;
        if self.mode == SandboxMode::WorkspaceWrite {
            for extra in [PathBuf::from("/tmp"), std::env::temp_dir()] {
                push_unique(&mut roots, canonical_path(&extra));
            }
        }
        Ok(roots)
    }
}

fn push_unique(roots: &mut Vec<PathBuf>, root: PathBuf) {
    if !roots.contains(&root) {
        roots.push(root);
    }
}

#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub enum Enforcement {
    Full,
    Partial,
}

#[derive(Debug)]
pub struct ConfinedArgv {
    pub argv: Vec<OsString>,
    pub enforcement: Enforcement,
    pub denial_signatures: &'static [&'static str],
}

pub trait SandboxProvider: Send + Sync {
    fn confine(&self, argv: Vec<OsString>, policy: &Policy) -> Result<ConfinedArgv, SandboxError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_workspace_write_validates_and_grants_roots() {
        let cwd = std::env::current_dir().unwrap().canonicalize().unwrap();
        let mut policy = Policy {
            mode: SandboxMode::ReadOnly,
            workspace_root: cwd.clone(),
            additional_writable_roots: vec![cwd.clone(), PathBuf::from("relative")],
        };
        assert!(policy.writable_roots().unwrap().is_empty());
        policy.mode = SandboxMode::WorkspaceWrite;
        assert_eq!(
            policy.writable_roots().unwrap_err().code(),
            "SANDBOX_INVALID_ROOT"
        );
        policy.additional_writable_roots.pop();
        assert_eq!(policy.workspace_writable_roots().unwrap(), [cwd]);
        policy.mode = SandboxMode::DangerFullAccess;
        assert!(policy.writable_roots().unwrap().is_empty());
    }
}
