//! macOS development bundle preparation and persistent development state.

use super::common::*;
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
pub struct DevelopmentAppOptions {
    pub electron: String,
    #[serde(rename = "appRoot")]
    pub app_root: String,
    pub directory: String,
    pub home: String,
    #[serde(rename = "userData")]
    pub user_data: String,
    #[serde(rename = "mainPort")]
    pub main_port: u16,
    #[serde(rename = "rendererPort")]
    pub renderer_port: u16,
    #[serde(rename = "hostPort")]
    pub host_port: u16,
    #[serde(rename = "openDevtools")]
    pub open_devtools: String,
}

pub fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

pub fn development_launcher(options: &DevelopmentAppOptions, bundle: &str) -> String {
    let environment = [
        ("DSH_HOME", options.home.clone()),
        ("DSH_DESKTOP_DEV_APP", "1".to_owned()),
        (
            "DSH_DESKTOP_HOST_INSPECT_PORT",
            options.host_port.to_string(),
        ),
        ("DSH_DESKTOP_OPEN_DEVTOOLS", options.open_devtools.clone()),
        ("ELECTRON_ENABLE_LOGGING", "1".to_owned()),
    ];
    let electron = Path::new(bundle).join("Contents/MacOS/Electron");
    let args = [
        electron.to_string_lossy().into_owned(),
        format!("--inspect=127.0.0.1:{}", options.main_port),
        format!("--remote-debugging-port={}", options.renderer_port),
        format!("--user-data-dir={}", options.user_data),
        options.app_root.clone(),
    ];
    let mut lines = vec!["#!/bin/sh".to_owned()];
    lines.extend(
        environment
            .iter()
            .map(|(key, value)| format!("export {key}={}", shell_quote(value))),
    );
    lines.push(format!("cd {}", shell_quote(&options.app_root)));
    lines.push(format!(
        "exec {} \"$@\"",
        args.iter()
            .map(|arg| shell_quote(arg))
            .collect::<Vec<_>>()
            .join(" ")
    ));
    lines.push(String::new());
    lines.join("\n")
}

pub fn prepare_development_app(options: &DevelopmentAppOptions) -> Result<String> {
    let source = Path::new(&options.electron)
        .parent()
        .and_then(Path::parent)
        .and_then(Path::parent)
        .ok_or_else(|| {
            dsh_prelude::anyhow::anyhow!("desktop development: invalid Electron executable path")
        })?;
    let bundle = Path::new(&options.directory).join("Harness Dev.app");
    let executable = bundle.join("Contents/MacOS/HarnessDev");
    let stamp = bundle.join("Contents/Resources/dsh-development.json");
    let launcher = development_launcher(options, &bundle.to_string_lossy());
    let plist_source = source.join("Contents/Info.plist");
    let identity = serde_json::to_string(&serde_json::json!({
        "electron": options.electron,
        "appRoot": options.app_root,
        "directory": options.directory,
        "home": options.home,
        "userData": options.user_data,
        "mainPort": options.main_port,
        "rendererPort": options.renderer_port,
        "hostPort": options.host_port,
        "openDevtools": options.open_devtools,
        "launcher": launcher,
        "plist": fs::read_to_string(&plist_source)?,
    }))?;
    if !stamp.exists() || fs::read_to_string(&stamp).unwrap_or_default() != identity {
        let _ = fs::remove_dir_all(&bundle);
        let output = command_output("/usr/bin/ditto", &[source, &bundle], None)?;
        if !output.status.success() {
            bail!("desktop development: ditto failed while creating the development bundle");
        }
        let plist = bundle.join("Contents/Info.plist");
        let identifier_hash = sha256_hex(options.app_root.as_bytes());
        let values = [
            (
                "CFBundleIdentifier",
                serde_json::json!(format!(
                    "com.deepseek.harness.dev.{}",
                    &identifier_hash[..12]
                )),
            ),
            ("CFBundleName", serde_json::json!("Harness Dev")),
            ("CFBundleDisplayName", serde_json::json!("Harness Dev")),
            ("CFBundleExecutable", serde_json::json!("HarnessDev")),
            (
                "CFBundleURLTypes",
                serde_json::json!([{ "CFBundleURLName": "DeepSeek Harness", "CFBundleURLSchemes": ["dsh"], "CFBundleTypeRole": "Viewer" }]),
            ),
        ];
        for (key, value) in values {
            let json = serde_json::to_string(&value)?;
            let output = command_output(
                "/usr/bin/plutil",
                &["-replace", key, "-json", &json, &plist.to_string_lossy()],
                None,
            )?;
            if !output.status.success() {
                bail!("desktop development: plutil failed while updating {key}");
            }
        }
        fs::write(&executable, launcher)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&executable, fs::Permissions::from_mode(0o755))?;
        }
        write_exclusive_or_replace(&stamp, &identity)?;
        let output = command_output(
            "/usr/bin/codesign",
            &[
                "--force",
                "--deep",
                "--sign",
                "-",
                &bundle.to_string_lossy(),
            ],
            None,
        )?;
        if !output.status.success() {
            bail!("desktop development: ad-hoc codesign failed");
        }
    }
    let output = command_output(
        "/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister",
        &["-f", &bundle.to_string_lossy()],
        None,
    )?;
    if !output.status.success() {
        bail!("desktop development: Launch Services registration failed");
    }
    Ok(executable.to_string_lossy().into_owned())
}

fn write_exclusive_or_replace(path: &Path, contents: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, contents)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct DevelopmentState {
    pub home: String,
    #[serde(rename = "userData")]
    pub user_data: String,
}

pub fn running(pid: u32) -> bool {
    process_running(pid)
}

pub fn profile_in_use(user_data: impl AsRef<Path>) -> Result<bool> {
    let lock = user_data.as_ref().join("SingletonLock");
    let target = match fs::read_link(lock) {
        Ok(target) => target.to_string_lossy().into_owned(),
        Err(error)
            if error.kind() == std::io::ErrorKind::NotFound
                || error.kind() == std::io::ErrorKind::InvalidInput =>
        {
            return Ok(false);
        }
        Err(error) => return Err(error.into()),
    };
    let pid = target
        .rsplit('-')
        .next()
        .and_then(|value| value.parse::<u32>().ok())
        .filter(|_| target.rsplit_once('-').is_some());
    Ok(pid.is_some_and(process_running))
}

pub fn prepare_development_state(
    app_root: impl AsRef<Path>,
    environment: &Environment,
) -> Result<DevelopmentState> {
    let app_root = app_root.as_ref();
    let legacy_root = app_root.join(".desktop-build/development");
    let select = |override_value: Option<&String>, name: &str| -> Result<String> {
        if let Some(override_value) = override_value {
            return Ok(fs::canonicalize(override_value)
                .unwrap_or_else(|_| PathBuf::from(override_value))
                .to_string_lossy()
                .into_owned());
        }
        let path = app_root.join(".desktop-dev").join(name);
        let legacy = legacy_root.join(name);
        if !path.exists() && legacy.exists() {
            if profile_in_use(legacy_root.join("electron-user-data"))? {
                bail!(
                    "desktop development: a running Harness Dev still uses {}; quit it and retry",
                    legacy_root.display()
                );
            }
            fs::create_dir_all(app_root.join(".desktop-dev"))?;
            fs::rename(&legacy, &path).map_err(|error| {
                dsh_prelude::anyhow::anyhow!(
                    "desktop development: cannot move {} to {}: {error}",
                    legacy.display(),
                    path.display()
                )
            })?;
            println!(
                "desktop development: moved {} to {}",
                legacy.display(),
                path.display()
            );
        }
        Ok(path.to_string_lossy().into_owned())
    };
    Ok(DevelopmentState {
        home: select(environment.get("DSH_HOME"), "home")?,
        user_data: select(
            environment.get("DSH_DESKTOP_USER_DATA_DIR"),
            "electron-user-data",
        )?,
    })
}
