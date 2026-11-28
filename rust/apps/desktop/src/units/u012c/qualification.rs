//! Native orchestration for the desktop updater qualification fixtures.
//!
//! The oracle scripts own process environment hygiene, private profile roots,
//! deadlines, and immutable evidence preservation. These functions expose that
//! orchestration without hard-coding a JavaScript runtime into the library.

use crate::units::u012b::common::*;
use dsh_prelude::{
    anyhow::bail,
    serde::{Deserialize, Serialize},
    serde_json,
};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Stdio,
};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct DevelopmentReleaseMetadata {
    #[serde(rename = "schemaVersion")]
    pub schema_version: u32,
    pub version: String,
    #[serde(rename = "nodeVersion")]
    pub node_version: String,
    #[serde(rename = "pnpmVersion")]
    pub pnpm_version: String,
    #[serde(rename = "hostProtocolVersion")]
    pub host_protocol_version: u32,
}

pub fn create_development_project_metadata(
    project: impl AsRef<Path>,
    release: &DevelopmentReleaseMetadata,
) -> Result<()> {
    let project = project.as_ref();
    fs::create_dir_all(project)?;
    fs::write(
        project.join("desktop-runtime-release.json"),
        format!("{}\n", serde_json::to_string_pretty(release)?),
    )?;
    Ok(())
}

pub fn create_plugin_profile(profile: impl AsRef<Path>) -> Result<()> {
    let profile = profile.as_ref();
    fs::create_dir_all(&profile)?;
    fs::write(profile.join("cordis.yml"), "plugins: []\n")?;
    Ok(())
}

pub fn remove_owned_directory(path: impl AsRef<Path>) -> Result<()> {
    let path = path.as_ref();
    let metadata = fs::symlink_metadata(path)?;
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        bail!(
            "owned directory: refusing to remove unowned directory {}",
            path.display()
        );
    }
    fs::remove_dir_all(path)?;
    Ok(())
}

fn operational_environment() -> Environment {
    std::env::vars()
        .filter(|(name, _)| {
            matches!(
                name.to_ascii_lowercase().as_str(),
                "path" | "systemroot" | "windir" | "comspec" | "pathext"
            )
        })
        .collect()
}

fn scrubbed_update_environment() -> Environment {
    std::env::vars()
        .filter(|(name, _)| {
            let upper = name.to_ascii_uppercase();
            !(upper.contains("KEY")
                || upper.contains("SECRET")
                || upper.contains("TOKEN")
                || upper.contains("PASSWORD")
                || upper == "NODE_OPTIONS"
                || upper == "ELECTRON_RUN_AS_NODE")
        })
        .collect()
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct QualificationExit {
    pub code: Option<i32>,
    pub signal: bool,
    pub timed_out: bool,
}

pub async fn run_qualification_child(
    executable: impl AsRef<Path>,
    args: &[String],
    cwd: impl AsRef<Path>,
    environment: Environment,
    timeout: std::time::Duration,
) -> Result<QualificationExit> {
    let mut child = dsh_prelude::tokio::process::Command::new(executable.as_ref())
        .args(args)
        .current_dir(cwd.as_ref())
        .env_clear()
        .envs(environment)
        .stdin(Stdio::null())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .kill_on_drop(true)
        .spawn()?;
    match dsh_prelude::tokio::time::timeout(timeout, child.wait()).await {
        Ok(status) => {
            let status = status?;
            Ok(QualificationExit {
                code: status.code(),
                signal: status.code().is_none(),
                timed_out: false,
            })
        }
        Err(_) => {
            let _ = child.kill().await;
            let _ = child.wait().await;
            Ok(QualificationExit {
                code: None,
                signal: false,
                timed_out: true,
            })
        }
    }
}

pub struct HostUpdateQualification {
    pub evidence_root: PathBuf,
    pub host_fixture: PathBuf,
    pub control_fixture_url: String,
    pub release: DevelopmentReleaseMetadata,
}

pub async fn test_host_updates(
    options: HostUpdateQualification,
    node: impl AsRef<Path>,
) -> Result<PathBuf> {
    fs::create_dir_all(&options.evidence_root)?;
    let root = options.evidence_root.join(format!(
        "host-updates-{}",
        dsh_prelude::uuid::Uuid::new_v4()
    ));
    let project = root.join("project");
    fs::create_dir_all(&root)?;
    let result = async {
        create_development_project_metadata(&project, &options.release)?;
        #[cfg(unix)]
        std::os::unix::fs::symlink("node_modules", project.join("node_modules"))?;
        fs::write(
            project.join("cordis.patch.yml"),
            serde_json::to_string(&serde_json::json!([
                {"id":"webserver","config":{"host":"127.0.0.1","port":0}},
                {"id":"llm-deepseek","disabled":true},
                {"id":"session-title-llm","disabled":true},
                {"id":"session-telemetry-otel","disabled":true},
                {"id":"agent-instructions","disabled":true},
                {"id":"agent-preset-registry","config":{"default":"standard"}},
                {"insert":[{"id":"update-qualification","name":options.control_fixture_url}]},
            ]))?,
        )?;
        let mut environment = operational_environment();
        environment.insert(
            "DSH_HOME".into(),
            root.join("home").to_string_lossy().into_owned(),
        );
        environment.insert("USERPROFILE".into(), root.to_string_lossy().into_owned());
        environment.insert("HOME".into(), root.to_string_lossy().into_owned());
        environment.insert("TEMP".into(), root.to_string_lossy().into_owned());
        environment.insert("TMP".into(), root.to_string_lossy().into_owned());
        environment.insert("TMPDIR".into(), root.to_string_lossy().into_owned());
        let result = run_qualification_child(
            node,
            &[
                options.host_fixture.to_string_lossy().into_owned(),
                root.to_string_lossy().into_owned(),
            ],
            &root,
            environment,
            std::time::Duration::from_secs(120),
        )
        .await?;
        if result.timed_out || result.signal || result.code != Some(0) {
            bail!(
                "Host update qualification failed: timeout={}, signal={}, code={:?}",
                result.timed_out,
                result.signal,
                result.code
            );
        }
        Ok(())
    }
    .await;
    let _ = remove_owned_directory(&project);
    result?;
    Ok(root)
}

pub async fn test_local_updater(
    electron: impl AsRef<Path>,
    fixture: impl AsRef<Path>,
    evidence_parent: impl AsRef<Path>,
) -> Result<PathBuf> {
    if !cfg!(windows) {
        bail!("Local NSIS updater qualification requires Windows");
    }
    let root = std::env::temp_dir().join(format!(
        "dsh-local-updater-{}",
        dsh_prelude::uuid::Uuid::new_v4()
    ));
    fs::create_dir(&root)?;
    let result = async {
        let mut environment = scrubbed_update_environment();
        environment.insert(
            "DSH_LOCAL_UPDATE_TEST_ROOT".into(),
            root.to_string_lossy().into_owned(),
        );
        let exit = run_qualification_child(
            electron,
            &[fixture.as_ref().to_string_lossy().into_owned()],
            &root,
            environment,
            std::time::Duration::from_secs(120),
        )
        .await?;
        if exit.timed_out {
            bail!("Local updater qualification exceeded its 120-second deadline");
        }
        if exit.signal {
            bail!("Electron exited on a signal");
        }
        if exit.code != Some(0) {
            bail!("Local updater qualification failed: exit={:?}", exit.code);
        }
        fs::create_dir_all(evidence_parent.as_ref())?;
        let evidence = evidence_parent.as_ref().join(format!(
            "local-updater-{}",
            dsh_prelude::uuid::Uuid::new_v4()
        ));
        fs::create_dir(&evidence)?;
        let report: dsh_prelude::serde_json::Value =
            serde_json::from_str(&fs::read_to_string(root.join("result.json"))?)?;
        fs::copy(root.join("result.json"), evidence.join("result.json"))?;
        if report
            .pointer("/screenshot/captured")
            .and_then(|x| x.as_bool())
            .unwrap_or(false)
        {
            fs::copy(
                root.join("mandatory-update.png"),
                evidence.join("mandatory-update.png"),
            )?;
        }
        if let Some(names) = report.get("dialogScreenshots").and_then(|x| x.as_array()) {
            for name in names.iter().filter_map(|x| x.as_str()) {
                fs::copy(root.join(name), evidence.join(name))?;
            }
        }
        Ok(evidence)
    }
    .await;
    let _ = fs::remove_dir_all(&root);
    result
}

pub async fn test_signed_updates(
    electron: impl AsRef<Path>,
    fixture: impl AsRef<Path>,
    certificate: impl AsRef<Path>,
    signed: impl AsRef<Path>,
    unsigned: impl AsRef<Path>,
    old: Option<&Path>,
    evidence_parent: impl AsRef<Path>,
) -> Result<PathBuf> {
    if !cfg!(windows) {
        bail!("Signed NSIS download qualification requires Windows");
    }
    fs::create_dir_all(evidence_parent.as_ref())?;
    let root = evidence_parent.as_ref().join(format!(
        "signed-downloads-{}",
        dsh_prelude::uuid::Uuid::new_v4()
    ));
    fs::create_dir(&root)?;
    fs::create_dir(root.join("runtime"))?;
    let timeout_ms = std::env::var("DSH_SIGNED_UPDATE_TEST_TIMEOUT_MS")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(180_000);
    if !(1000..=180_000).contains(&timeout_ms) {
        bail!("DSH_SIGNED_UPDATE_TEST_TIMEOUT_MS must be an integer from 1000 to 180000");
    }
    let mut environment = scrubbed_update_environment();
    environment.insert(
        "DSH_SIGNED_UPDATE_TEST_ROOT".into(),
        root.to_string_lossy().into_owned(),
    );
    environment.insert(
        "DSH_SIGNED_UPDATE_CERTIFICATE".into(),
        certificate
            .as_ref()
            .canonicalize()?
            .to_string_lossy()
            .into_owned(),
    );
    environment.insert(
        "DSH_SIGNED_UPDATE_SIGNED".into(),
        signed
            .as_ref()
            .canonicalize()?
            .to_string_lossy()
            .into_owned(),
    );
    environment.insert(
        "DSH_SIGNED_UPDATE_UNSIGNED".into(),
        unsigned
            .as_ref()
            .canonicalize()?
            .to_string_lossy()
            .into_owned(),
    );
    environment.insert(
        "DSH_SIGNED_UPDATE_OLD".into(),
        old.map(|path| {
            path.canonicalize()
                .map(|x| x.to_string_lossy().into_owned())
        })
        .transpose()?
        .unwrap_or_default(),
    );
    let started_at = dsh_prelude::chrono::Utc::now().to_rfc3339();
    let exit = run_qualification_child(
        electron,
        &[fixture.as_ref().to_string_lossy().into_owned()],
        &root,
        environment,
        std::time::Duration::from_millis(timeout_ms),
    )
    .await?;
    fs::write(
        root.join("process.json"),
        format!(
            "{}\n",
            serde_json::to_string_pretty(&serde_json::json!({
                "code":exit.code,"signal":exit.signal,"timedOut":exit.timed_out,"startedAt":started_at,
                "completedAt":dsh_prelude::chrono::Utc::now().to_rfc3339(),
            }))?
        ),
    )?;
    if exit.timed_out {
        bail!("Signed download qualification exceeded {timeout_ms} ms");
    }
    if exit.signal {
        bail!("Electron exited on a signal");
    }
    if exit.code != Some(0) {
        bail!(
            "Signed download qualification failed; see {}",
            root.display()
        );
    }
    let report: dsh_prelude::serde_json::Value =
        serde_json::from_str(&fs::read_to_string(root.join("result.json"))?)?;
    if report.get("passed").and_then(|x| x.as_bool()) != Some(true) {
        bail!(
            "Signed download qualification failed; see {}",
            root.display()
        );
    }
    let _ = fs::remove_dir_all(root.join("runtime"));
    Ok(root)
}
