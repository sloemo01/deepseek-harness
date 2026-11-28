//! Probe and report the external tools a packaging run will shell out to.

use std::collections::HashMap;
use std::process::Stdio;

use dsh_prelude::tokio::process::Command;

/// One tool the packaging run requires, and what went wrong with it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DesktopToolchainProbeFailure {
    pub tool: String,
    pub detail: String,
}

async fn command_output(
    program: &str,
    args: &[&str],
    cwd: Option<&std::path::Path>,
) -> Result<String, String> {
    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::piped())
        .stdout(Stdio::piped());
    if let Some(cwd) = cwd {
        command.current_dir(cwd);
    }
    let output =
        dsh_prelude::tokio::time::timeout(std::time::Duration::from_secs(20), command.output())
            .await
            .map_err(|_| format!("{program}: timed out"))?
            .map_err(|error| error.to_string())?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        Err(format!("{program} exited with {}", output.status))
    }
}

/// Probe tar using the exact archive-member behavior packaging depends on.
pub async fn probe_tar() -> Option<String> {
    let root = std::env::temp_dir().join(format!("dsh-tar-probe-{}", std::process::id()));
    let result = async {
        dsh_prelude::tokio::fs::create_dir_all(&root)
            .await
            .map_err(|e| e.to_string())?;
        dsh_prelude::tokio::fs::write(root.join("probe.txt"), b"probe\n")
            .await
            .map_err(|e| e.to_string())?;
        command_output("tar", &["-czf", "probe.tar.gz", "probe.txt"], Some(&root)).await?;
        let listed = command_output("tar", &["-tzf", "probe.tar.gz"], Some(&root)).await?;
        if !listed.contains("probe.txt") {
            return Err(format!(
                "tar listed {listed:?} instead of the archived member"
            ));
        }
        Ok(())
    }
    .await;
    let _ = dsh_prelude::tokio::fs::remove_dir_all(&root).await;
    result.err()
}

/// Probe PowerShell and Visual Studio installer tooling for a Windows target.
pub async fn probe_windows_installer_toolchain(
    environment: &HashMap<String, String>,
) -> Vec<DesktopToolchainProbeFailure> {
    let mut failures = Vec::new();
    let ps = "$ErrorActionPreference=\"Stop\"; if ($PSVersionTable.PSVersion.Major -lt 7) { throw \"PowerShell 7 or newer is required\" }; Import-Module \"$PSHOME/Modules/Microsoft.PowerShell.Security/Microsoft.PowerShell.Security.psd1\" -ErrorAction Stop; Get-Command Get-AuthenticodeSignature -ErrorAction Stop | Out-Null";
    if let Err(error) = command_output(
        "pwsh",
        &["-NoProfile", "-NonInteractive", "-Command", ps],
        None,
    )
    .await
    {
        failures.push(DesktopToolchainProbeFailure {
            tool: "pwsh".into(),
            detail: format!(
                "PowerShell 7 with Authenticode support must be available on PATH: {error}"
            ),
        });
    }
    match environment.get("ProgramFiles(x86)") {
        None => failures.push(DesktopToolchainProbeFailure {
            tool: "vswhere".into(),
            detail: "ProgramFiles(x86) is not set, so Visual Studio cannot be located".into(),
        }),
        Some(program_files) => {
            let vswhere = std::path::Path::new(program_files)
                .join("Microsoft Visual Studio/Installer/vswhere.exe");
            match command_output(
                &vswhere.to_string_lossy(),
                &["-latest", "-products", "*", "-requires", "Microsoft.VisualStudio.Component.VC.Tools.x86.x64", "-property", "installationPath"],
                None,
            )
            .await
            {
                Ok(output) if output.trim().is_empty() => failures.push(DesktopToolchainProbeFailure {
                    tool: "vswhere".into(),
                    detail: "Visual Studio C++ build tools are not installed, so the installer helper cannot compile".into(),
                }),
                Ok(_) => {}
                Err(error) => failures.push(DesktopToolchainProbeFailure {
                    tool: "vswhere".into(),
                    detail: error,
                }),
            }
        }
    }
    failures
}

/// Probe every external tool one packaging run needs.
pub async fn probe_desktop_toolchain(
    platform: &str,
    environment: &HashMap<String, String>,
) -> Vec<DesktopToolchainProbeFailure> {
    let mut failures = Vec::new();
    if let Some(tar) = probe_tar().await {
        failures.push(DesktopToolchainProbeFailure {
            tool: "tar".into(),
            detail: tar,
        });
    }
    if platform == "win32" {
        failures.extend(probe_windows_installer_toolchain(environment).await);
    }
    failures
}

/// Fail with every problem the host has.
pub async fn require_desktop_toolchain(
    platform: &str,
    environment: &HashMap<String, String>,
) -> Result<(), String> {
    let failures = probe_desktop_toolchain(platform, environment).await;
    if failures.is_empty() {
        return Ok(());
    }
    Err(format!(
        "desktop package: the build host cannot run this packaging sequence:\n{}",
        failures
            .iter()
            .map(|failure| format!("  {}: {}", failure.tool, failure.detail))
            .collect::<Vec<_>>()
            .join("\n")
    ))
}
