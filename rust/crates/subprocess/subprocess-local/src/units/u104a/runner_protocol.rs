//! Strict private transports shared by native subprocess runners.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// Target state restored by the Linux bootstrap after systemd establishes the scope.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LinuxLaunchRequest {
    pub cwd: String,
    pub env: BTreeMap<String, String>,
    /// Only child-owned pipe endpoints may have shared file status flags changed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pipe_fds: Option<Vec<u8>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub control: Option<String>,
}

impl LinuxLaunchRequest {
    pub fn validate(&self) -> Result<(), String> {
        if self
            .control
            .as_deref()
            .is_some_and(|control| control != "pipe")
        {
            return Err("subprocess runner received an invalid Linux launch request".into());
        }
        if self
            .pipe_fds
            .as_ref()
            .is_some_and(|fds| fds.iter().any(|fd| *fd > 2))
        {
            return Err("subprocess runner received an invalid Linux launch request".into());
        }
        Ok(())
    }
}

/// Bounded Node-shaped error fields allowed across a private runner boundary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct SerializedRunnerError {
    pub name: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub syscall: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

/// A Linux pre-exec failure published beside its consumed request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum LinuxStartupError {
    Error { error: SerializedRunnerError },
}

/// The only parent-to-runner start message on Windows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case", deny_unknown_fields)]
pub enum WindowsStartRequest {
    Start {
        cwd: String,
        env: BTreeMap<String, String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        control: Option<String>,
    },
}

/// Exactly one direct-result branch is sent by a connected Windows runner.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum WindowsRunnerResult {
    TargetExit {
        #[serde(rename = "exitCode")]
        exit_code: u32,
    },
    Error {
        error: SerializedRunnerError,
    },
}

/// Private paths owned by one Linux ordinary or PTY spawn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinuxLaunchFiles {
    pub directory: PathBuf,
    pub request_path: PathBuf,
    pub startup_error_path: PathBuf,
}

fn write_private_new(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(bytes)
}

/// Create a private 0700 directory and one complete 0600 launch request.
pub fn create_linux_launch_files(request: &LinuxLaunchRequest) -> io::Result<LinuxLaunchFiles> {
    request.validate().map_err(io::Error::other)?;
    let directory = std::env::temp_dir().join(format!(
        "dsh-subprocess-launch-{}-{}",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    fs::create_dir(&directory)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&directory, fs::Permissions::from_mode(0o700))?;
    }
    let files = LinuxLaunchFiles {
        request_path: directory.join("launch-request.json"),
        startup_error_path: directory.join("startup-error.json"),
        directory,
    };
    let serialized = serde_json::to_vec(request)?;
    if let Err(error) = write_private_new(&files.request_path, &serialized) {
        cleanup_linux_launch_files(&files);
        return Err(error);
    }
    Ok(files)
}

/// Derive the only permitted startup-error path from an absolute request locator.
pub fn linux_launch_files_from_locator(
    request_path: impl AsRef<Path>,
) -> Result<LinuxLaunchFiles, String> {
    let request_path = request_path.as_ref();
    if !request_path.is_absolute()
        || request_path.file_name().and_then(|name| name.to_str()) != Some("launch-request.json")
    {
        return Err("subprocess runner received an invalid Linux launch-request locator".into());
    }
    let directory = request_path.parent().unwrap_or_else(|| Path::new("/"));
    Ok(LinuxLaunchFiles {
        directory: directory.to_path_buf(),
        request_path: request_path.to_path_buf(),
        startup_error_path: directory.join("startup-error.json"),
    })
}

/// Strictly read and remove a one-shot Linux launch request. Removal happens
/// before validation, matching the consume-once oracle contract.
pub fn consume_linux_launch_request(
    request_path: impl AsRef<Path>,
) -> Result<LinuxLaunchRequest, String> {
    let request_path = request_path.as_ref();
    let text = fs::read_to_string(request_path).map_err(|error| error.to_string())?;
    fs::remove_file(request_path).map_err(|error| error.to_string())?;
    let request: LinuxLaunchRequest = serde_json::from_str(&text)
        .map_err(|_| "subprocess runner received an invalid Linux launch request".to_owned())?;
    request.validate()?;
    Ok(request)
}

/// Publish one strict 0600 Linux pre-exec error.
pub fn write_linux_startup_error(
    files: &LinuxLaunchFiles,
    error: &LinuxStartupError,
) -> io::Result<()> {
    write_private_new(&files.startup_error_path, &serde_json::to_vec(error)?)
}

/// Read the Linux pre-exec error, if the bootstrap published one.
pub fn read_linux_startup_error(
    path: impl AsRef<Path>,
) -> Result<Option<LinuxStartupError>, String> {
    let path = path.as_ref();
    if !path.exists() {
        return Ok(None);
    }
    let text = fs::read_to_string(path).map_err(|error| error.to_string())?;
    serde_json::from_str(&text)
        .map(Some)
        .map_err(|_| "subprocess runner emitted an invalid startup error".to_owned())
}

/// Strictly parse the single Windows start message.
pub fn parse_windows_start_request(
    value: serde_json::Value,
) -> Result<WindowsStartRequest, String> {
    let request: WindowsStartRequest = serde_json::from_value(value)
        .map_err(|_| "subprocess runner received an invalid Windows start request".to_owned())?;
    if let WindowsStartRequest::Start { control, .. } = &request
        && control.as_deref().is_some_and(|control| control != "pipe")
    {
        return Err("subprocess runner received an invalid Windows start request".into());
    }
    Ok(request)
}

/// True only for the exact, payload-free Windows terminate control.
pub fn is_windows_terminate_request(value: &serde_json::Value) -> bool {
    value.as_object().is_some_and(|object| {
        object.len() == 1
            && object.get("type").and_then(|type_| type_.as_str()) == Some("terminate")
    })
}

/// Strictly parse one of the two Windows direct-result branches.
pub fn parse_windows_runner_result(
    value: serde_json::Value,
) -> Result<WindowsRunnerResult, String> {
    let type_name = value
        .get("type")
        .and_then(|type_| type_.as_str())
        .unwrap_or("")
        .to_owned();
    serde_json::from_value(value).map_err(|_| {
        if type_name.is_empty() {
            "subprocess runner emitted an invalid Windows result".to_owned()
        } else if type_name == "target-exit" {
            "subprocess runner emitted an invalid target-exit result".to_owned()
        } else if type_name == "error" {
            "subprocess runner emitted an invalid error result".to_owned()
        } else {
            format!("subprocess runner emitted an unknown Windows result: {type_name}")
        }
    })
}

/// Convert bounded error fields into the cross-process record.
pub fn serialize_runner_error(
    name: impl Into<String>,
    message: impl Into<String>,
    code: Option<String>,
    syscall: Option<String>,
    path: Option<String>,
) -> SerializedRunnerError {
    SerializedRunnerError {
        name: name.into(),
        message: message.into(),
        code,
        syscall,
        path,
    }
}

/// Best-effort removal of only the private paths created for this Linux spawn.
pub fn cleanup_linux_launch_files(files: &LinuxLaunchFiles) {
    let _ = remove_linux_launch_files(files);
}

fn remove_linux_launch_files(files: &LinuxLaunchFiles) -> io::Result<()> {
    if files.directory.symlink_metadata()?.file_type().is_symlink() {
        fs::remove_file(&files.directory)?;
        return Ok(());
    }
    for path in [&files.request_path, &files.startup_error_path] {
        match fs::remove_file(path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            result => result?,
        }
    }
    fs::remove_dir(&files.directory)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn terminate_requires_exact_payload_free_shape() {
        assert!(is_windows_terminate_request(&json!({"type":"terminate"})));
        assert!(!is_windows_terminate_request(
            &json!({"type":"terminate","x":1})
        ));
    }

    #[test]
    fn runner_result_rejects_negative_or_unknown_results() {
        assert!(parse_windows_runner_result(json!({"type":"target-exit","exitCode":0})).is_ok());
        assert!(parse_windows_runner_result(json!({"type":"target-exit","exitCode":-1})).is_err());
        assert!(parse_windows_runner_result(json!({"type":"other"})).is_err());
    }

    #[test]
    fn locator_accepts_only_absolute_launch_request_name() {
        assert!(linux_launch_files_from_locator("/tmp/launch-request.json").is_ok());
        assert!(linux_launch_files_from_locator("tmp/launch-request.json").is_err());
        assert!(linux_launch_files_from_locator("/tmp/other.json").is_err());
    }
}
