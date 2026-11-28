use dsh_fs_fs::{
    DirEntry, EditOutcome, EditRequest, FileSystem, FsError, FsErrorCode, FsInfo, FsResult,
    FsTarget, FsVersion, WriteIntent, WriteOutcome,
};
use dsh_sandbox_sandbox::units::u110b::{Policy, SandboxMode};
use std::path::Path;
use std::sync::Arc;

pub struct SandboxedFileSystem {
    pub provider: Arc<dyn FileSystem>,
    pub policy: Policy,
}

impl SandboxedFileSystem {
    fn checked_target(&self, target: &FsTarget) -> FsResult<FsTarget> {
        let denied = || {
            FsError::at(
                FsErrorCode::SandboxDenied,
                "write",
                &target.display_path,
                &format!(
                    "file access denied under {} mode",
                    self.policy.mode.as_str()
                ),
            )
        };
        match self.policy.mode {
            SandboxMode::DangerFullAccess => Ok(target.clone()),
            SandboxMode::ReadOnly => Err(denied()),
            SandboxMode::WorkspaceWrite => {
                let fresh = self.provider.resolve(&target.display_path)?;
                let roots = self
                    .policy
                    .writable_roots()
                    .map_err(|error| FsError::new(FsErrorCode::SandboxDenied, error.to_string()))?;
                if roots.iter().any(|root| fresh.key.starts_with(root)) {
                    Ok(fresh)
                } else {
                    Err(denied())
                }
            }
        }
    }
}

impl FileSystem for SandboxedFileSystem {
    fn resolve(&self, path: &Path) -> FsResult<FsTarget> {
        self.provider.resolve(path)
    }
    fn stat(&self, target: &FsTarget) -> FsResult<Option<FsInfo>> {
        self.provider.stat(target)
    }
    fn lstat(&self, path: &Path) -> FsResult<Option<FsInfo>> {
        self.provider.lstat(path)
    }
    fn list_dir(&self, target: &FsTarget) -> FsResult<Vec<DirEntry>> {
        self.provider.list_dir(target)
    }
    fn read_text(&self, target: &FsTarget) -> FsResult<String> {
        self.provider.read_text(target)
    }
    fn read_bytes(&self, target: &FsTarget, max_bytes: u64) -> FsResult<Vec<u8>> {
        self.provider.read_bytes(target, max_bytes)
    }
    fn write_text(
        &self,
        target: &FsTarget,
        text: &str,
        intent: Option<WriteIntent<'_>>,
    ) -> FsResult<WriteOutcome> {
        self.provider
            .write_text(&self.checked_target(target)?, text, intent)
    }
    fn edit_text(
        &self,
        target: &FsTarget,
        request: EditRequest<'_>,
        expected: Option<&FsVersion>,
    ) -> FsResult<EditOutcome> {
        self.provider
            .edit_text(&self.checked_target(target)?, request, expected)
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use dsh_fs_fs_local::LocalFileSystem;
    use std::fs;

    #[test]
    fn denies_read_only_writes_and_rechecks_swapped_symlinks() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        let workspace = root.join("workspace");
        fs::create_dir(&workspace).unwrap();
        let file = workspace.join("file");
        fs::write(&file, "original").unwrap();
        let mut sandbox = SandboxedFileSystem {
            provider: Arc::new(LocalFileSystem::new(&root, 128).unwrap()),
            policy: Policy {
                mode: SandboxMode::ReadOnly,
                workspace_root: workspace,
                additional_writable_roots: Vec::new(),
            },
        };
        let target = sandbox.resolve(&file).unwrap();
        assert_eq!(sandbox.read_text(&target).unwrap(), "original");
        assert_eq!(
            sandbox
                .write_text(&target, "blocked", None)
                .unwrap_err()
                .code,
            FsErrorCode::SandboxDenied
        );
        sandbox.policy.mode = SandboxMode::WorkspaceWrite;
        sandbox.write_text(&target, "updated", None).unwrap();
        let outside = Path::new("/etc/hosts");
        fs::remove_file(&file).unwrap();
        std::os::unix::fs::symlink(outside, &file).unwrap();
        assert_eq!(
            sandbox.checked_target(&target).unwrap_err().code,
            FsErrorCode::SandboxDenied
        );
    }
}
