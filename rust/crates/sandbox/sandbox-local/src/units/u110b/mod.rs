use dsh_sandbox_sandbox::units::u110b::{
    ConfinedArgv, Enforcement, Policy, SandboxError, SandboxMode, SandboxProvider,
};
use std::ffi::OsString;
use std::path::PathBuf;

pub struct LocalSandbox {
    runner: Option<Runner>,
}

enum Runner {
    Seatbelt(PathBuf),
    Bubblewrap(PathBuf),
}

impl LocalSandbox {
    pub fn for_host(bubblewrap: Option<PathBuf>) -> Self {
        let runner = if cfg!(target_os = "macos") {
            let program = PathBuf::from("/usr/bin/sandbox-exec");
            program.is_file().then_some(Runner::Seatbelt(program))
        } else if cfg!(target_os = "linux") {
            bubblewrap
                .filter(|path| path.is_absolute() && path.is_file())
                .map(Runner::Bubblewrap)
        } else {
            None
        };
        Self { runner }
    }
}

impl SandboxProvider for LocalSandbox {
    fn confine(&self, argv: Vec<OsString>, policy: &Policy) -> Result<ConfinedArgv, SandboxError> {
        if argv.first().is_none_or(|program| program.is_empty()) {
            return Err(SandboxError::Preparation("a command is required".into()));
        }
        if policy.mode == SandboxMode::DangerFullAccess {
            return Ok(ConfinedArgv {
                argv,
                enforcement: Enforcement::Full,
                denial_signatures: &[],
            });
        }
        let (mut wrapped, denial_signatures): (_, &[_]) = match &self.runner {
            Some(Runner::Seatbelt(program)) => (
                vec![
                    program.clone().into_os_string(),
                    "-p".into(),
                    seatbelt_profile(policy)?.into(),
                ],
                &["operation not permitted"],
            ),
            Some(Runner::Bubblewrap(program)) => {
                let mut args = vec![program.clone().into_os_string()];
                args.extend(bwrap_profile(policy)?);
                (args, &["read-only file system"])
            }
            None => {
                return Err(SandboxError::Unavailable {
                    mode: policy.mode.as_str(),
                });
            }
        };
        wrapped.push("--".into());
        wrapped.extend(argv);
        Ok(ConfinedArgv {
            argv: wrapped,
            enforcement: Enforcement::Full,
            denial_signatures,
        })
    }
}

fn bwrap_profile(policy: &Policy) -> Result<Vec<OsString>, SandboxError> {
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
        for root in policy.workspace_writable_roots()? {
            args.extend([
                OsString::from("--bind"),
                root.clone().into_os_string(),
                root.into_os_string(),
            ]);
        }
    }
    Ok(args)
}

fn seatbelt_profile(policy: &Policy) -> Result<String, SandboxError> {
    let mut profile = String::from(
        "(version 1) (allow default) (deny file-write*) (allow file-write* (literal \"/dev/null\"))",
    );
    let roots = policy.writable_roots()?;
    if !roots.is_empty() {
        profile.push_str(" (allow file-write*");
        for root in roots {
            let root = root.to_str().ok_or_else(|| {
                SandboxError::Preparation(format!(
                    "cannot express non-Unicode directory {root:?} in Seatbelt"
                ))
            })?;
            if root.chars().any(char::is_control) {
                return Err(SandboxError::Preparation(format!(
                    "cannot express directory {root:?} in Seatbelt"
                )));
            }
            profile.push_str(&format!(
                " (subpath \"{}\")",
                root.replace('\\', "\\\\").replace('"', "\\\"")
            ));
        }
        profile.push(')');
    }
    Ok(profile)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wraps_literal_argv_only_when_a_confining_runner_is_available() {
        let mut policy = Policy {
            mode: SandboxMode::ReadOnly,
            workspace_root: "/".into(),
            additional_writable_roots: Vec::new(),
        };
        let argv = vec![OsString::from("tool"), OsString::from("arg with spaces")];
        let sandbox = LocalSandbox { runner: None };
        assert_eq!(
            sandbox.confine(argv.clone(), &policy).unwrap_err().code(),
            "SANDBOX_UNAVAILABLE"
        );
        let sandbox = LocalSandbox {
            runner: Some(Runner::Seatbelt("/usr/bin/sandbox-exec".into())),
        };
        let wrapped = sandbox.confine(argv.clone(), &policy).unwrap();
        assert!(
            wrapped.argv[2]
                .to_str()
                .unwrap()
                .contains("(deny file-write*)")
        );
        assert_eq!(wrapped.argv[3], "--");
        assert_eq!(wrapped.argv[4..], argv);
        assert!(sandbox.confine(Vec::new(), &policy).is_err());
        policy.mode = SandboxMode::DangerFullAccess;
        assert_eq!(sandbox.confine(argv.clone(), &policy).unwrap().argv, argv);
    }
}
