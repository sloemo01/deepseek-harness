//! Retained-installer signature verification and runtime archive integrity checks.

use super::asar::*;
use crate::units::u012b::{common::*, publication::DesktopRetainedManifest, runtime::*};
use dsh_prelude::{
    anyhow::bail,
    serde::{Deserialize, Serialize},
    serde_json,
};
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct WindowsPublishSignerConfig {
    #[serde(rename = "certificateThumbprint")]
    pub certificate_thumbprint: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct MacOSPublishSignerConfig {
    #[serde(rename = "signingIdentity")]
    pub signing_identity: String,
    #[serde(rename = "teamId")]
    pub team_id: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct DesktopPublishConfig {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub windows: Option<WindowsPublishSignerConfig>,
    #[serde(rename = "macOS", skip_serializing_if = "Option::is_none")]
    pub macos: Option<MacOSPublishSignerConfig>,
}

fn scrubbed_environment() -> Environment {
    std::env::vars()
        .filter(|(name, _)| {
            let upper = name.to_ascii_uppercase();
            !(upper.contains("KEY")
                || upper.contains("SECRET")
                || upper.contains("TOKEN")
                || upper.contains("PASSWORD"))
        })
        .collect()
}

fn run_scrubbed(command: &str, args: &[&str]) -> Result<String> {
    let mut process = std::process::Command::new(command);
    process.args(args).env_clear().envs(scrubbed_environment());
    let output = process.output()?;
    if !output.status.success() {
        bail!("{command} verification failed");
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

pub async fn verify_retained_desktop_signatures(
    directory: impl AsRef<Path>,
    manifest: &DesktopRetainedManifest,
    config: &DesktopPublishConfig,
) -> Result<()> {
    let directory = directory.as_ref();
    let source = &manifest.source;
    if source.target == "win-x64" {
        if !cfg!(windows) || source.qualification != "signed" || config.windows.is_none() {
            bail!(
                "desktop publish: signed Windows package and signer configuration required on Windows"
            );
        }
        let installer = manifest
            .files
            .iter()
            .find(|file| file.name.ends_with(".exe"))
            .ok_or_else(|| dsh_prelude::anyhow::anyhow!("desktop publish: installer missing"))?;
        let thumbprint = config
            .windows
            .as_ref()
            .unwrap()
            .certificate_thumbprint
            .clone();
        run_scrubbed(
            "pwsh",
            &[
                "-NoProfile",
                "-NonInteractive",
                "-File",
                "verify-published-windows.ps1",
                "-Installer",
                &directory.join(&installer.name).to_string_lossy(),
                "-Thumbprint",
                &thumbprint,
            ],
        )?;
        return Ok(());
    }
    if !cfg!(target_os = "macos") || source.qualification != "notarized" || config.macos.is_none() {
        bail!("desktop publish: notarized package and signer configuration required on macOS");
    }
    let dmg = manifest
        .files
        .iter()
        .find(|file| file.name.ends_with(".dmg"));
    let zip = manifest
        .files
        .iter()
        .find(|file| file.name.ends_with(".zip"));
    let (Some(dmg), Some(zip)) = (dmg, zip) else {
        bail!("desktop publish: DMG and ZIP are required");
    };
    run_scrubbed(
        "/usr/bin/codesign",
        &[
            "--verify",
            "--deep",
            "--strict",
            &directory.join(&dmg.name).to_string_lossy(),
        ],
    )?;
    let zip_path = directory.join(&zip.name);
    let listing = run_scrubbed("/usr/bin/unzip", &["-Z1", &zip_path.to_string_lossy()])?;
    if listing.lines().any(|name| {
        name.starts_with('/') || name.contains('\\') || name.split('/').any(|part| part == "..")
    }) {
        bail!("desktop publish: unsafe ZIP path");
    }
    let extracted = std::env::temp_dir().join(format!(
        "desktop-publish-verify-{}",
        dsh_prelude::uuid::Uuid::new_v4()
    ));
    fs::create_dir(&extracted)?;
    let result = (|| -> Result<()> {
        run_scrubbed(
            "/usr/bin/ditto",
            &[
                "-x",
                "-k",
                &zip_path.to_string_lossy(),
                &extracted.to_string_lossy(),
            ],
        )?;
        let app = extracted.join("DeepSeek Harness.app");
        run_scrubbed(
            "/usr/bin/codesign",
            &["--verify", "--deep", "--strict", &app.to_string_lossy()],
        )?;
        run_scrubbed(
            "/usr/sbin/spctl",
            &[
                "--assess",
                "--type",
                "execute",
                "-vv",
                &app.to_string_lossy(),
            ],
        )?;
        Ok(())
    })();
    let _ = fs::remove_dir_all(extracted);
    result
}

fn executable_mode(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::metadata(path)
            .map(|metadata| metadata.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        false
    }
}

pub async fn verify_runtime_archive(
    archive_path: impl AsRef<Path>,
    expected: &DesktopRuntimeDescriptor,
) -> Result<()> {
    let archive_path = archive_path.as_ref();
    let archive = AsarArchive::read(archive_path)?;
    let descriptor = archive.read_file("dsh/desktop-runtime.json")?;
    if descriptor != format!("{}\n", serde_json::to_string_pretty(expected)?).as_bytes() {
        bail!("desktop runtime: archived descriptor differs from preparation");
    }
    let mut files = Vec::new();
    let mut unpacked = std::collections::HashSet::new();
    fn visit(
        archive: &AsarArchive,
        node: &AsarNode,
        path: String,
        files: &mut Vec<DesktopRuntimeFile>,
        unpacked: &mut std::collections::HashSet<PathBuf>,
    ) -> Result<()> {
        if node.link.is_some() {
            bail!("desktop runtime: unexpected ASAR link {path}");
        }
        if let Some(children) = &node.files {
            for (name, child) in children {
                let child_path = if path.is_empty() {
                    name.clone()
                } else {
                    format!("{path}/{name}")
                };
                visit(archive, child, child_path, files, unpacked)?;
            }
            return Ok(());
        }
        let archive_name = format!("dsh/{path}");
        let physical = unpacked_path(&archive.path, &archive_name);
        let metadata = if node.unpacked {
            Some(fs::symlink_metadata(&physical)?)
        } else {
            None
        };
        if metadata
            .as_ref()
            .is_some_and(|metadata| !metadata.is_file())
        {
            bail!("desktop runtime: unexpected unpacked entry {path}");
        }
        if node.unpacked {
            unpacked.insert(physical.clone());
        }
        if path == "desktop-runtime.json" {
            return Ok(());
        }
        let body = archive.read_file_node(&archive_name, node)?;
        let executable = !cfg!(windows)
            && metadata
                .as_ref()
                .map(|_| executable_mode(&physical))
                .unwrap_or(node.executable);
        files.push(DesktopRuntimeFile {
            path,
            bytes: body.len() as u64,
            sha256: sha256_hex(&body),
            executable,
        });
        Ok(())
    }
    let root = archive.get_file("dsh", false)?;
    visit(&archive, root, String::new(), &mut files, &mut unpacked)?;
    let unpacked_root = unpacked_path(archive_path, "dsh");
    if unpacked_root.exists() {
        fn walk(path: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
            for entry in fs::read_dir(path)? {
                let entry = entry?;
                let path = entry.path();
                let metadata = fs::symlink_metadata(&path)?;
                if metadata.is_dir() {
                    walk(&path, out)?;
                } else {
                    out.push(path);
                }
            }
            Ok(())
        }
        let mut entries = Vec::new();
        walk(&unpacked_root, &mut entries)?;
        for path in entries {
            if !unpacked.contains(&path) {
                bail!(
                    "desktop runtime: unexpected unpacked entry {}",
                    path.display()
                );
            }
        }
    } else if !unpacked.is_empty() {
        bail!(
            "desktop runtime: unexpected unpacked entry {}",
            unpacked_root.display()
        );
    }
    files.sort_by(|left, right| left.path.cmp(&right.path));
    if serde_json::to_string(&files)? != serde_json::to_string(&expected.files)? {
        bail!("desktop runtime: ASAR integrity verification failed");
    }
    Ok(())
}

pub async fn test_file_digest(file: impl AsRef<Path>) -> Result<String> {
    file_sha512_base64(file).await
}
