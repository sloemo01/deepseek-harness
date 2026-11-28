use dsh_sandbox_sandbox::units::u110b::{Policy, SandboxError, SandboxMode};
use std::path::{Path, PathBuf};

pub struct SandboxPolicy {
    defaults: Policy,
}

pub struct SessionPolicy<'a> {
    pub cwd: Option<&'a Path>,
    pub mode_override: Option<SandboxMode>,
    pub active_writable_roots: &'a [PathBuf],
}

impl SandboxPolicy {
    pub fn new(defaults: Policy) -> Result<Self, SandboxError> {
        let resolver = Self { defaults };
        resolver.resolve(None, None)?;
        Ok(resolver)
    }

    pub fn resolve(
        &self,
        session: Option<SessionPolicy<'_>>,
        approved_mode: Option<SandboxMode>,
    ) -> Result<Policy, SandboxError> {
        let mut policy = self.defaults.clone();
        if let Some(session) = session {
            if let Some(cwd) = session.cwd {
                policy.workspace_root = cwd.into();
            }
            if let Some(mode) = session.mode_override {
                policy.mode = mode;
            }
            policy
                .additional_writable_roots
                .extend_from_slice(session.active_writable_roots);
        }
        valid_path(&policy.workspace_root)?;
        let mut roots = Vec::new();
        for path in policy.additional_writable_roots {
            valid_path(&path)?;
            if !roots.contains(&path) {
                roots.push(path);
            }
        }
        policy.additional_writable_roots = roots;
        policy.mode = approved_mode.unwrap_or(policy.mode);
        Ok(policy)
    }
}

fn valid_path(path: &Path) -> Result<(), SandboxError> {
    if !path.is_absolute() || path.as_os_str().as_encoded_bytes().contains(&0) {
        return Err(SandboxError::InvalidRoot {
            path: path.into(),
            detail: "expected an absolute execution-world path without NUL bytes".into(),
        });
    }
    Ok(())
}

pub fn session_mode(events: impl IntoIterator<Item = SandboxMode>) -> Option<SandboxMode> {
    events.into_iter().last()
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn resolves_the_latest_session_mode_below_approval_without_mutating_defaults() {
        let resolver = SandboxPolicy::new(Policy {
            mode: SandboxMode::ReadOnly,
            workspace_root: "/default".into(),
            additional_writable_roots: vec!["/extra".into()],
        })
        .unwrap();
        let session = SessionPolicy {
            cwd: Some(Path::new("/workspace")),
            mode_override: session_mode([SandboxMode::ReadOnly, SandboxMode::WorkspaceWrite]),
            active_writable_roots: &["/extra".into(), "/extension".into()],
        };
        let approved = resolver
            .resolve(Some(session), Some(SandboxMode::DangerFullAccess))
            .unwrap();
        assert_eq!(approved.mode, SandboxMode::DangerFullAccess);
        assert_eq!(approved.workspace_root, Path::new("/workspace"));
        assert_eq!(
            approved.additional_writable_roots,
            [PathBuf::from("/extra"), "/extension".into()]
        );
        assert!(session_mode([]).is_none());
        assert_eq!(
            resolver.resolve(None, None).unwrap().mode,
            SandboxMode::ReadOnly
        );
        let invalid = SessionPolicy {
            cwd: Some(Path::new("relative")),
            mode_override: None,
            active_writable_roots: &[],
        };
        assert_eq!(
            resolver.resolve(Some(invalid), None).unwrap_err().code(),
            "SANDBOX_INVALID_ROOT"
        );
    }
}
