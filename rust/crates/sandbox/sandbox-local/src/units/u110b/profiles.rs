//! Platform-profile builders mirroring `packages/sandbox/sandbox-local/src/profiles.ts`.

use dsh_sandbox_sandbox::units::u110b::{Policy, SandboxError, SandboxMode, canonical_path};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

fn quoted_path(path: &Path) -> String {
    format!("{path:?}")
}

fn invalid_root(path: &Path, detail: String) -> SandboxError {
    SandboxError::InvalidRoot {
        path: path.to_path_buf(),
        detail,
    }
}

/// Resolve an explicit additional writable directory with the oracle's
/// physical-path, existing-directory, and no-symlinked-grant rules.
fn additional_root(path: &Path) -> Result<PathBuf, SandboxError> {
    let physical = path
        .canonicalize()
        .map_err(|error| invalid_root(path, format!("cannot read the directory: {error}")))?;
    if !physical.is_dir() {
        return Err(invalid_root(path, "expected an existing directory".into()));
    }
    if physical != path {
        return Err(invalid_root(
            path,
            format!(
                "use the physical directory path {}; symlinked grants are not supported",
                quoted_path(&physical)
            ),
        ));
    }
    Ok(physical)
}

fn push_unique(roots: &mut Vec<PathBuf>, root: PathBuf) {
    if !roots.contains(&root) {
        roots.push(root);
    }
}

/// Canonical workspace-owned writable roots, exactly ordered as workspace root
/// followed by validated explicit grants and deduplicated by path identity.
pub fn workspace_writable_roots(policy: &Policy) -> Result<Vec<PathBuf>, SandboxError> {
    if policy.mode != SandboxMode::WorkspaceWrite {
        return Ok(Vec::new());
    }
    let additional = policy
        .additional_writable_roots
        .iter()
        .map(|path| additional_root(path))
        .collect::<Result<Vec<_>, _>>()?;
    let mut roots = vec![canonical_path(&policy.workspace_root)];
    for root in additional {
        push_unique(&mut roots, root);
    }
    Ok(roots)
}

/// Canonical writable roots shared by Seatbelt and the filesystem fence:
/// workspace-owned roots plus `/tmp` and the platform per-user temp root.
pub fn writable_roots(policy: &Policy) -> Result<Vec<PathBuf>, SandboxError> {
    if policy.mode != SandboxMode::WorkspaceWrite {
        return Ok(Vec::new());
    }
    let mut roots = workspace_writable_roots(policy)?;
    push_unique(&mut roots, canonical_path(Path::new("/tmp")));
    push_unique(&mut roots, canonical_path(&std::env::temp_dir()));
    Ok(roots)
}

/// Build the bwrap profile arguments before the trailing separator and command argv.
pub fn bwrap_profile_args(policy: &Policy) -> Result<Vec<OsString>, SandboxError> {
    let mut args = [
        "--ro-bind",
        "/",
        "/",
        "--dev",
        "/dev",
        "--unshare-pid",
        "--proc",
        "/proc",
        "--die-with-parent",
    ]
    .into_iter()
    .map(OsString::from)
    .collect::<Vec<_>>();
    if policy.mode == SandboxMode::WorkspaceWrite {
        args.extend([OsString::from("--tmpfs"), OsString::from("/tmp")]);
        for root in workspace_writable_roots(policy)? {
            args.extend([
                OsString::from("--bind"),
                root.clone().into_os_string(),
                root.into_os_string(),
            ]);
        }
    }
    Ok(args)
}

/// Build the Landlock launcher grants before the trailing separator and command argv.
pub fn landlock_profile_args(policy: &Policy) -> Result<Vec<OsString>, SandboxError> {
    let mut read_write = vec![PathBuf::from("/dev/null")];
    if policy.mode == SandboxMode::WorkspaceWrite {
        read_write.push(PathBuf::from("/tmp"));
        read_write.extend(workspace_writable_roots(policy)?);
    }
    let mut args = vec![OsString::from("--ro"), OsString::from("/")];
    for root in read_write {
        args.extend([OsString::from("--rw"), root.into_os_string()]);
    }
    Ok(args)
}

/// Quote one path as an SBPL string literal: backslashes and quotes are escaped.
pub fn sbpl_string(path: &str) -> String {
    format!("\"{}\"", path.replace('\\', "\\\\").replace('"', "\\\""))
}

fn seatbelt_profile(policy: &Policy) -> Result<String, SandboxError> {
    let mut forms = vec![
        "(version 1)".to_owned(),
        "(allow default)".to_owned(),
        "(deny file-write*)".to_owned(),
        format!("(allow file-write* (literal {}))", sbpl_string("/dev/null")),
    ];
    let roots = writable_roots(policy)?;
    if !roots.is_empty() {
        let mut subpaths = Vec::with_capacity(roots.len());
        for root in roots {
            let root = root.to_str().ok_or_else(|| {
                SandboxError::Preparation(format!(
                    "cannot express non-Unicode directory {root:?} in Seatbelt"
                ))
            })?;
            subpaths.push(format!("(subpath {})", sbpl_string(root)));
        }
        forms.push(format!("(allow file-write* {})", subpaths.join(" ")));
    }
    Ok(forms.join(" "))
}

/// Build the `sandbox-exec` arguments before the trailing separator and command argv.
pub fn seatbelt_profile_args(policy: &Policy) -> Result<Vec<OsString>, SandboxError> {
    Ok(vec![
        OsString::from("-p"),
        OsString::from(seatbelt_profile(policy)?),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn policy(mode: SandboxMode, root: &str) -> Policy {
        Policy {
            mode,
            workspace_root: root.into(),
            additional_writable_roots: Vec::new(),
        }
    }

    fn strings(args: Vec<OsString>) -> Vec<String> {
        args.into_iter()
            .map(|arg| arg.into_string().unwrap())
            .collect()
    }

    #[test]
    fn bwrap_read_only_matches_the_contract() {
        assert_eq!(
            strings(bwrap_profile_args(&policy(SandboxMode::ReadOnly, "/ws")).unwrap()),
            [
                "--ro-bind",
                "/",
                "/",
                "--dev",
                "/dev",
                "--unshare-pid",
                "--proc",
                "/proc",
                "--die-with-parent"
            ]
        );
    }

    #[test]
    fn bwrap_workspace_write_binds_workspace_after_tmpfs() {
        assert_eq!(
            strings(bwrap_profile_args(&policy(SandboxMode::WorkspaceWrite, "/ws")).unwrap()),
            [
                "--ro-bind",
                "/",
                "/",
                "--dev",
                "/dev",
                "--unshare-pid",
                "--proc",
                "/proc",
                "--die-with-parent",
                "--tmpfs",
                "/tmp",
                "--bind",
                "/ws",
                "/ws"
            ]
        );
    }

    #[test]
    fn landlock_read_only_grants_only_dev_null_for_writing() {
        assert_eq!(
            strings(landlock_profile_args(&policy(SandboxMode::ReadOnly, "/ws")).unwrap()),
            ["--ro", "/", "--rw", "/dev/null"]
        );
    }

    #[test]
    fn landlock_workspace_write_grants_tmp_then_workspace() {
        assert_eq!(
            strings(landlock_profile_args(&policy(SandboxMode::WorkspaceWrite, "/ws")).unwrap()),
            [
                "--ro",
                "/",
                "--rw",
                "/dev/null",
                "--rw",
                "/tmp",
                "--rw",
                "/ws"
            ]
        );
    }

    #[test]
    fn seatbelt_read_only_is_exact() {
        assert_eq!(
            strings(seatbelt_profile_args(&policy(SandboxMode::ReadOnly, "/ws")).unwrap()),
            [
                "-p",
                "(version 1) (allow default) (deny file-write*) (allow file-write* (literal \"/dev/null\"))"
            ]
        );
    }

    #[test]
    fn sbpl_escapes_quotes_and_backslashes() {
        assert_eq!(sbpl_string(r#"a\b"c"#), r#""a\\b\"c""#);
    }

    #[test]
    fn read_only_ignores_extra_roots() {
        let mut policy = policy(SandboxMode::ReadOnly, "/ws");
        policy
            .additional_writable_roots
            .push("/definitely-missing".into());
        assert!(!strings(bwrap_profile_args(&policy).unwrap()).contains(&"--bind".to_owned()));
        assert_eq!(
            strings(landlock_profile_args(&policy).unwrap()),
            ["--ro", "/", "--rw", "/dev/null"]
        );
    }

    fn unique_temp_dir(name: &str) -> PathBuf {
        let path =
            std::env::temp_dir().join(format!("dsh-profile-test-{}-{}", std::process::id(), name));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir(&path).unwrap();
        path.canonicalize().unwrap()
    }

    #[test]
    fn bwrap_and_landlock_include_each_explicit_extra_root() {
        let base = unique_temp_dir("roots");
        let workspace = base.join("workspace");
        let extra = base.join("extra");
        std::fs::create_dir(&workspace).unwrap();
        std::fs::create_dir(&extra).unwrap();
        let workspace = workspace.canonicalize().unwrap();
        let extra = extra.canonicalize().unwrap();
        let mut policy = policy(SandboxMode::WorkspaceWrite, workspace.to_str().unwrap());
        policy.additional_writable_roots.push(extra.clone());

        let bwrap = strings(bwrap_profile_args(&policy).unwrap());
        let tail = [
            "--bind".to_owned(),
            workspace.to_string_lossy().into_owned(),
            workspace.to_string_lossy().into_owned(),
            "--bind".to_owned(),
            extra.to_string_lossy().into_owned(),
            extra.to_string_lossy().into_owned(),
        ];
        assert_eq!(bwrap[bwrap.len() - 6..], tail);

        let landlock = strings(landlock_profile_args(&policy).unwrap());
        assert_eq!(
            landlock[landlock.len() - 4..],
            [
                "--rw".to_owned(),
                workspace.to_string_lossy().into_owned(),
                "--rw".to_owned(),
                extra.to_string_lossy().into_owned()
            ]
        );
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn seatbelt_workspace_write_grants_workspace_tmp_and_user_temp() {
        let args =
            strings(seatbelt_profile_args(&policy(SandboxMode::WorkspaceWrite, "/ws")).unwrap());
        let mut roots = vec!["/ws".to_owned()];
        for path in [PathBuf::from("/tmp"), std::env::temp_dir()] {
            let canonical = canonical_path(&path).to_string_lossy().into_owned();
            if !roots.contains(&canonical) {
                roots.push(canonical);
            }
        }
        let allow = format!(
            "(allow file-write* {})",
            roots
                .iter()
                .map(|root| format!("(subpath \"{root}\")"))
                .collect::<Vec<_>>()
                .join(" ")
        );
        assert_eq!(
            args,
            [
                "-p".to_owned(),
                format!(
                    "(version 1) (allow default) (deny file-write*) (allow file-write* (literal \"/dev/null\")) {allow}"
                )
            ]
        );
    }

    #[test]
    fn seatbelt_workspace_write_deduplicates_workspace_that_is_temp() {
        let temp = std::env::temp_dir().to_string_lossy().into_owned();
        let args =
            strings(seatbelt_profile_args(&policy(SandboxMode::WorkspaceWrite, &temp)).unwrap());
        let grant = format!(
            "(subpath \"{}\")",
            canonical_path(&std::env::temp_dir()).to_string_lossy()
        );
        assert_eq!(args[1].matches(&grant).count(), 1);
    }
}
