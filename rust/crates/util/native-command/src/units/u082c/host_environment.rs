//! Host facts used to distinguish Windows interoperation from ordinary Linux.

use std::env;
use std::fs;

use super::types::ProcessEnv;

/// Injectable process and kernel facts; detection does not establish desktop availability.
#[derive(Debug, Clone, Default)]
pub struct HostEnvironmentFacts {
    pub platform: Option<String>,
    pub env: Option<ProcessEnv>,
    pub os_release: Option<String>,
}

/// Rust host operating system spelled as Node's `process.platform` spelling.
pub(crate) fn current_platform() -> String {
    match env::consts::OS {
        "macos" => "darwin".to_string(),
        "windows" => "win32".to_string(),
        "solaris" | "illumos" => "sunos".to_string(),
        other => other.to_string(),
    }
}

pub(crate) fn current_process_env() -> ProcessEnv {
    env::vars().collect()
}

pub(crate) fn current_os_release() -> String {
    if cfg!(target_os = "linux") {
        if let Ok(release) = fs::read_to_string("/proc/sys/kernel/osrelease") {
            return release.trim().to_string();
        }
    }
    String::new()
}

fn nonempty(value: Option<&String>) -> bool {
    value.is_some_and(|value| !value.is_empty())
}

/// Identify a Linux process running under Windows Subsystem for Linux. WSL
/// markers count even when interoperation is disabled.
pub fn is_wsl(facts: &HostEnvironmentFacts) -> bool {
    if facts.platform.clone().unwrap_or_else(current_platform) != "linux" {
        return false;
    }
    let default_env;
    let env = match &facts.env {
        Some(env) => env,
        None => {
            default_env = current_process_env();
            &default_env
        }
    };
    nonempty(env.get("WSL_DISTRO_NAME"))
        || nonempty(env.get("WSL_INTEROP"))
        || facts
            .os_release
            .clone()
            .unwrap_or_else(current_os_release)
            .to_lowercase()
            .contains("microsoft")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_wsl_markers() {
        for (platform, key, release, expected) in [
            ("win32", "WSL_DISTRO_NAME", "microsoft", false),
            ("darwin", "WSL_INTEROP", "Darwin", false),
            ("linux", "WSL_DISTRO_NAME", "generic", true),
            ("linux", "WSL_INTEROP", "generic", true),
        ] {
            let facts = HostEnvironmentFacts {
                platform: Some(platform.into()),
                env: Some([(key.into(), "marker".into())].into_iter().collect()),
                os_release: Some(release.into()),
            };
            assert_eq!(is_wsl(&facts), expected);
        }
        assert!(is_wsl(&HostEnvironmentFacts {
            platform: Some("linux".into()),
            env: Some(ProcessEnv::new()),
            os_release: Some("5.15.153.1-microsoft-standard-WSL2".into()),
        }));
        assert!(!is_wsl(&HostEnvironmentFacts {
            platform: Some("linux".into()),
            env: Some(ProcessEnv::new()),
            os_release: Some("6.8.0-generic".into()),
        }));
    }
}
