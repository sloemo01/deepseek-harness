//! Native command-management dialogs and the fixed-location worker boundary.

use std::collections::HashSet;
use std::fmt;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use dsh_prelude::anyhow::{Error, anyhow, bail, ensure};
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{self, Value};
use dsh_prelude::tokio::process::Command;
use dsh_prelude::tokio::sync::{Mutex, Notify};
use dsh_prelude::{async_trait, tokio};

use super::command_installation::command_error_code;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", crate = "dsh_prelude::serde")]
pub struct CommandState {
    pub fingerprint: String,
    pub managed: bool,
    pub available: bool,
    pub destination: String,
    pub launcher: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_command: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub backup: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preserved_backup: Option<String>,
    pub occupied: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selection_unknown: Option<bool>,
}

/// Data required to render one command-management decision.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", crate = "dsh_prelude::serde")]
pub struct CommandPresentation {
    pub managed: bool,
    pub available: bool,
    pub destination: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_command: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selection_unknown: Option<bool>,
}

/// Locale fields consumed by command management. Keeping this typed prevents
/// renderer-provided copy while allowing the locale owner to project its table.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct DesktopCommandMessages {
    pub cancel: String,
    pub cli_command_location: String,
    pub cli_command_selected: String,
    pub cli_command_target: String,
    pub cli_command_shadowed: String,
    pub cli_command_selection_unknown: String,
    pub cli_command_title: String,
    pub cli_command_installed: String,
    pub cli_command_broken: String,
    pub cli_command_not_installed: String,
    pub cli_command_close: String,
    pub cli_command_repair: String,
    pub cli_command_remove: String,
    pub cli_command_install: String,
    pub cli_command_install_app: String,
    pub cli_command_updating: String,
    pub cli_command_switch: String,
    pub cli_command_preserve: String,
    pub cli_command_continue: String,
    pub cli_command_removed: String,
    pub cli_command_new_terminal: String,
    pub cli_command_previous_restored: String,
    pub cli_command_other_kept: String,
    pub cli_command_backup_kept: String,
    pub cli_command_changed: String,
    pub cli_command_ownership_error: String,
    pub cli_command_failed: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase", crate = "dsh_prelude::serde")]
pub enum DialogKind {
    Info,
    Warning,
    Error,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", crate = "dsh_prelude::serde")]
pub struct MessageBoxOptions {
    #[serde(rename = "type")]
    pub kind: DialogKind,
    pub title: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    pub buttons: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_id: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cancel_id: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub technical_details: Option<String>,
}

pub type UpdateDialogOptions = MessageBoxOptions;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct MessageBoxReturnValue {
    pub response: usize,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CommandWorkerError {
    pub code: String,
    message: String,
}

impl CommandWorkerError {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }
}

impl fmt::Display for CommandWorkerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for CommandWorkerError {}

fn object(value: &Value) -> bool {
    value.is_object()
}

fn normalize_unixish(path: &str) -> String {
    let absolute = path.starts_with('/');
    let mut output: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if output.last().is_some_and(|last| *last != "..") {
                    output.pop();
                } else if !absolute {
                    output.push(part);
                }
            }
            _ => output.push(part),
        }
    }
    let joined = output.join("/");
    if absolute {
        format!("/{joined}").trim_end_matches('/').to_owned()
    } else {
        joined
    }
}

fn normalize_windows(path: &str) -> String {
    let path = path.replace('/', "\\");
    let mut parts: Vec<String> = Vec::new();
    for part in path.split('\\') {
        match part {
            "." => {}
            ".." if parts.last().is_some_and(|last| last != "..") => {
                parts.pop();
            }
            _ => parts.push(part.to_owned()),
        }
    }
    parts.join("\\")
}

fn normalize(path: &str) -> String {
    let mut output = PathBuf::new();
    for component in Path::new(path).components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                output.pop();
            }
            other => output.push(other.as_os_str()),
        }
    }
    if output.as_os_str().is_empty() {
        ".".to_owned()
    } else {
        output.to_string_lossy().into_owned()
    }
}

fn valid_hex64(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
}

fn is_absolute_platform(path: &str, platform: &str) -> bool {
    if platform == "win32" {
        let bytes = path.as_bytes();
        (bytes.len() >= 3
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && matches!(bytes[2], b'/' | b'\\'))
            || path.starts_with("\\\\")
    } else {
        Path::new(path).is_absolute()
    }
}

fn join_windows(directory: &str, file: &str) -> String {
    format!("{}\\{file}", directory.trim_end_matches(&['\\', '/'][..]))
}

/// Validate and normalize one worker response.
pub fn parse_state(value: &Value, platform: &str) -> dsh_prelude::anyhow::Result<CommandState> {
    ensure!(
        object(value)
            && value["fingerprint"].as_str().is_some_and(valid_hex64)
            && value["managed"].is_boolean()
            && value["available"].is_boolean(),
        "Invalid command-manager response."
    );
    let destination = if platform == "win32" && value["directory"].is_string() {
        value["directory"]
            .as_str()
            .map(|directory| join_windows(directory, "dsh.cmd"))
    } else {
        value["destination"].as_str().map(str::to_owned)
    }
    .ok_or_else(|| anyhow!("Invalid command-manager locations."))?;
    let launcher = if platform == "win32" {
        destination.clone()
    } else {
        value["launcher"]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| anyhow!("Invalid command-manager locations."))?
    };
    ensure!(
        is_absolute_platform(&destination, platform) && is_absolute_platform(&launcher, platform),
        "Invalid command-manager locations."
    );
    for name in ["target", "activeCommand", "backup", "preservedBackup"] {
        let field = &value[name];
        ensure!(
            field.is_null() || field.is_string(),
            "Invalid command-manager detail."
        );
    }
    let text = |name: &str| value[name].as_str().map(str::to_owned);
    Ok(CommandState {
        fingerprint: value["fingerprint"].as_str().expect("checked").to_owned(),
        managed: value["managed"].as_bool().expect("checked"),
        available: value["available"].as_bool().expect("checked"),
        destination,
        launcher,
        occupied: if platform == "win32" {
            value["activeCommand"].is_string()
        } else {
            value["kind"].as_str() != Some("missing")
        },
        target: text("target"),
        active_command: text("activeCommand"),
        backup: text("backup"),
        preserved_backup: text("preservedBackup"),
        selection_unknown: None,
    })
}

fn format_path(text: &str, path: &str) -> String {
    text.replace("{path}", path)
}

/// Command lookup equality follows the host operating system.
pub fn same_command(left: &str, right: &str, platform: &str) -> bool {
    if platform == "win32" {
        normalize_windows(left).eq_ignore_ascii_case(&normalize_windows(right))
    } else {
        normalize_unixish(&normalize(left)) == normalize_unixish(&normalize(right))
    }
}

/// Describe installation state using Desktop-owned copy.
pub fn present_command_management(
    state: &CommandPresentation,
    messages: &DesktopCommandMessages,
    platform: &str,
) -> MessageBoxOptions {
    let other = state
        .active_command
        .as_deref()
        .is_some_and(|active| !same_command(active, &state.destination, platform));
    let mut lines = vec![format_path(
        &messages.cli_command_location,
        &state.destination,
    )];
    if let Some(active) = &state.active_command {
        lines.push(format_path(&messages.cli_command_selected, active));
    }
    if let Some(target) = &state.target {
        lines.push(format_path(&messages.cli_command_target, target));
    }
    if other {
        lines.push(messages.cli_command_shadowed.clone());
    }
    if state.selection_unknown.unwrap_or(false) {
        lines.push(messages.cli_command_selection_unknown.clone());
    }
    MessageBoxOptions {
        kind: if other {
            DialogKind::Warning
        } else {
            DialogKind::Info
        },
        title: messages.cli_command_title.clone(),
        message: if state.managed {
            if state.available {
                messages.cli_command_installed.clone()
            } else {
                messages.cli_command_broken.clone()
            }
        } else {
            messages.cli_command_not_installed.clone()
        },
        detail: Some(lines.join("\n\n")),
        buttons: if state.managed {
            vec![
                messages.cli_command_close.clone(),
                messages.cli_command_repair.clone(),
                messages.cli_command_remove.clone(),
            ]
        } else {
            vec![
                messages.cli_command_install.clone(),
                messages.cancel.clone(),
            ]
        },
        default_id: Some(0),
        cancel_id: Some(if state.managed { 0 } else { 1 }),
        technical_details: None,
    }
}

fn command_json(stdout: &[u8]) -> dsh_prelude::anyhow::Result<Value> {
    let text = String::from_utf8_lossy(stdout);
    Ok(serde_json::from_str(text.trim())?)
}

/// Production subprocess worker. The executable and protocol shape deliberately
/// match the Electron oracle while keeping sensitive environment variables out
/// of the child. In the native shell the implementation behind that entrypoint
/// is Rust-owned; tests can substitute the trait below.
#[async_trait]
pub trait CommandWorker: Send + Sync {
    async fn invoke(
        &self,
        operation: &str,
        expected: Option<&str>,
        elevated: bool,
    ) -> Result<CommandState, Error>;
}

/// Node-runtime-compatible worker used while the native shell still ships its
/// fixed privileged command entrypoint as a resource.
pub struct ProcessCommandWorker {
    pub resources: PathBuf,
    pub platform: String,
}

impl ProcessCommandWorker {
    fn node(&self) -> PathBuf {
        self.resources
            .join("runtime/primary-runtime/dependencies/node/bin")
            .join(if self.platform == "win32" {
                "node.exe"
            } else {
                "node"
            })
    }

    fn entry(&self) -> PathBuf {
        self.resources.join("runtime/cli/command-manager.js")
    }
}

#[async_trait]
impl CommandWorker for ProcessCommandWorker {
    async fn invoke(
        &self,
        operation: &str,
        expected: Option<&str>,
        elevated: bool,
    ) -> Result<CommandState, Error> {
        let node = self.node();
        let entry = self.entry();
        let output = if elevated {
            let script = "on run argv\nset cmd to \"/usr/bin/env -i \" & quoted form of (item 1 of argv) & \" \" & quoted form of (item 2 of argv) & \" \" & quoted form of (item 3 of argv) & \" \" & quoted form of (item 4 of argv)\ndo shell script cmd with administrator privileges\nend run";
            let mut command = Command::new("/usr/bin/osascript");
            command
                .arg("-e")
                .arg(script)
                .arg(node)
                .arg(entry)
                .arg(operation)
                .arg(expected.unwrap_or(""));
            tokio::time::timeout(Duration::from_secs(30), command.output()).await??
        } else {
            let mut command = Command::new(node);
            command.arg(entry).arg(operation);
            if let Some(expected) = expected {
                command.arg(expected);
            }
            command.env_clear();
            for (name, value) in std::env::vars() {
                let secret = name.to_ascii_uppercase().contains("KEY")
                    || name.to_ascii_uppercase().contains("SECRET")
                    || name.to_ascii_uppercase().contains("TOKEN")
                    || name.to_ascii_uppercase().contains("PASSWORD")
                    || name.eq_ignore_ascii_case("NODE_OPTIONS")
                    || name.eq_ignore_ascii_case("NODE_PATH");
                if !secret {
                    command.env(name, value);
                }
            }
            #[cfg(windows)]
            {
                use dsh_prelude::tokio::process::windows::CommandExt;

                command.creation_flags(0x0800_0000);
            }
            tokio::time::timeout(Duration::from_secs(30), command.output()).await??
        };
        let stdout_text = String::from_utf8_lossy(&output.stdout);
        if !output.status.success() {
            if elevated
                && String::from_utf8_lossy(&output.stderr)
                    .trim_end()
                    .ends_with("(-128)")
            {
                return Err(CommandWorkerError::new(
                    "ECANCELED",
                    "Command authorization was cancelled.",
                )
                .into());
            }
            if !stdout_text.trim().starts_with('{') {
                return Err(
                    CommandWorkerError::new("EIO", "Command-manager process failed.").into(),
                );
            }
        }
        let response: Value = command_json(&output.stdout)?;
        ensure!(
            response.is_object() && response["ok"].is_boolean(),
            "Invalid command-manager response."
        );
        if response["ok"] != true {
            let code = response["code"].as_str().unwrap_or("EIO");
            if !elevated
                && self.platform == "darwin"
                && operation != "inspect"
                && matches!(code, "EACCES" | "EPERM")
            {
                return Box::pin(self.invoke(operation, expected, true)).await;
            }
            return Err(CommandWorkerError::new(
                code,
                response["message"]
                    .as_str()
                    .unwrap_or("Command management failed."),
            )
            .into());
        }
        parse_state(&response["state"], &self.platform)
    }
}

async fn shell_command() -> (Option<String>, Option<bool>) {
    let Some(shell) = std::env::var_os("SHELL") else {
        return (None, Some(true));
    };
    let script = "printf '\\0DSH_COMMAND\\0'; command -v dsh; printf '\\0'";
    let output = tokio::time::timeout(
        Duration::from_secs(5),
        Command::new(shell).arg("-ilc").arg(script).output(),
    )
    .await;
    let Ok(Ok(output)) = output else {
        return (None, Some(true));
    };
    if !output.status.success() {
        return (None, Some(true));
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let Some(value) = stdout
        .split("\0DSH_COMMAND\0")
        .nth(1)
        .and_then(|rest| rest.split('\0').next())
        .map(str::trim)
    else {
        return (None, Some(true));
    };
    if value.is_empty() {
        return (None, None);
    }
    if Path::new(value).is_absolute() && !value.contains(['\r', '\n']) {
        (Some(value.to_owned()), None)
    } else {
        (None, Some(true))
    }
}

/// Shell-owned operations needed by the command manager.
#[async_trait]
pub trait CommandManagerHost: Send + Sync {
    fn is_packaged(&self) -> bool;
    fn is_installed_location(&self) -> bool;
    fn is_installing(&self) -> bool;
    fn is_quitting(&self) -> bool;
    fn messages(&self) -> DesktopCommandMessages;
    async fn show(&self, options: UpdateDialogOptions) -> MessageBoxReturnValue;
    fn platform(&self) -> String {
        match std::env::consts::OS {
            "macos" => "darwin".to_owned(),
            "windows" => "win32".to_owned(),
            other => other.to_owned(),
        }
    }
}

/// One visible operation; updater preparation waits for its started worker to finish.
pub struct DesktopCommandManager {
    worker: Arc<dyn CommandWorker>,
    host: Arc<dyn CommandManagerHost>,
    operation: Mutex<Option<Arc<Notify>>>,
}

impl DesktopCommandManager {
    pub fn new(worker: Arc<dyn CommandWorker>, host: Arc<dyn CommandManagerHost>) -> Self {
        Self {
            worker,
            host,
            operation: Mutex::new(None),
        }
    }

    /// Open or join the command-management operation.
    pub async fn show(&self) {
        let (notify, owner) = {
            let mut operation = self.operation.lock().await;
            if let Some(existing) = operation.as_ref() {
                (Arc::clone(existing), false)
            } else {
                let notify = Arc::new(Notify::new());
                *operation = Some(Arc::clone(&notify));
                (notify, true)
            }
        };
        if owner {
            self.run().await;
            *self.operation.lock().await = None;
            notify.notify_waiters();
        } else {
            notify.notified().await;
        }
    }

    /// Wait for a command operation already started by the user.
    pub async fn idle(&self) {
        let current = self.operation.lock().await.as_ref().map(Arc::clone);
        if let Some(current) = current {
            current.notified().await;
        }
    }

    async fn invoke(&self, operation: &str, expected: Option<&str>) -> Result<CommandState, Error> {
        self.worker.invoke(operation, expected, false).await
    }

    async fn inspect(&self) -> Result<CommandState, Error> {
        let mut state = self.invoke("inspect", None).await?;
        if self.host.platform() != "darwin"
            && !(cfg!(target_os = "macos") && self.host.platform() == "macos")
        {
            return Ok(state);
        }
        let (active, unknown) = shell_command().await;
        state.active_command = active.or(state.active_command);
        state.selection_unknown = unknown;
        Ok(state)
    }

    async fn run(&self) {
        let messages = self.host.messages();
        if !self.host.is_packaged() || !self.host.is_installed_location() {
            self.host
                .show(MessageBoxOptions {
                    kind: DialogKind::Info,
                    title: messages.cli_command_title.clone(),
                    message: messages.cli_command_install_app.clone(),
                    detail: None,
                    buttons: vec![messages.cli_command_close.clone()],
                    default_id: None,
                    cancel_id: None,
                    technical_details: None,
                })
                .await;
            return;
        }
        if self.host.is_installing() {
            self.host
                .show(MessageBoxOptions {
                    kind: DialogKind::Info,
                    title: messages.cli_command_title.clone(),
                    message: messages.cli_command_updating.clone(),
                    detail: None,
                    buttons: vec![messages.cli_command_close.clone()],
                    default_id: None,
                    cancel_id: None,
                    technical_details: None,
                })
                .await;
            return;
        }
        let result = async {
            let state = self.inspect().await?;
            let presentation = CommandPresentation {
                managed: state.managed,
                available: state.available,
                destination: state.destination.clone(),
                active_command: state.active_command.clone(),
                target: state.target.clone(),
                selection_unknown: state.selection_unknown,
            };
            let choice = self
                .host
                .show(present_command_management(
                    &presentation,
                    &messages,
                    &self.host.platform(),
                ))
                .await;
            if self.host.is_quitting() {
                return Ok(());
            }
            let operation = if state.managed {
                match choice.response {
                    1 => Some("install"),
                    2 => Some("remove"),
                    _ => None,
                }
            } else if choice.response == 0 {
                Some("install")
            } else {
                None
            };
            let Some(operation) = operation else {
                return Ok(());
            };
            let owns_selection = state.managed
                && state.active_command.as_deref().is_none_or(|active| {
                    same_command(active, &state.destination, &self.host.platform())
                });
            if operation == "install"
                && (state.selection_unknown.unwrap_or(false)
                    || (!owns_selection && (state.occupied || state.active_command.is_some())))
            {
                let detail = format!(
                    "{}\n\n{}",
                    if state.selection_unknown.unwrap_or(false) {
                        messages.cli_command_selection_unknown.clone()
                    } else {
                        format_path(
                            &messages.cli_command_selected,
                            state
                                .active_command
                                .as_deref()
                                .unwrap_or(&state.destination),
                        )
                    },
                    messages.cli_command_preserve
                );
                let confirmation = self
                    .host
                    .show(MessageBoxOptions {
                        kind: DialogKind::Warning,
                        title: messages.cli_command_title.clone(),
                        message: messages.cli_command_switch.clone(),
                        detail: Some(detail),
                        buttons: vec![
                            messages.cli_command_continue.clone(),
                            messages.cancel.clone(),
                        ],
                        default_id: Some(1),
                        cancel_id: Some(1),
                        technical_details: None,
                    })
                    .await;
                if confirmation.response != 0 || self.host.is_quitting() {
                    return Ok(());
                }
            }
            let result = self.invoke(operation, Some(&state.fingerprint)).await?;
            if self.host.is_quitting() {
                return Ok(());
            }
            let current = self.inspect().await?;
            let platform = self.host.platform();
            let shadowed = current
                .active_command
                .as_deref()
                .is_some_and(|active| !same_command(active, &current.destination, &platform));
            let mut detail = vec![if operation == "install" {
                messages.cli_command_new_terminal.clone()
            } else if state.backup.is_some() && state.managed {
                messages.cli_command_previous_restored.clone()
            } else {
                messages.cli_command_other_kept.clone()
            }];
            if shadowed && operation == "install" {
                if let Some(active) = &current.active_command {
                    detail.push(format_path(&messages.cli_command_selected, active));
                    detail.push(messages.cli_command_shadowed.clone());
                }
            }
            if current.selection_unknown.unwrap_or(false) && operation == "install" {
                detail.push(messages.cli_command_selection_unknown.clone());
            }
            if let Some(backup) = &result.preserved_backup {
                detail.push(format_path(&messages.cli_command_backup_kept, backup));
            }
            self.host
                .show(MessageBoxOptions {
                    kind: if shadowed && operation == "install" {
                        DialogKind::Warning
                    } else {
                        DialogKind::Info
                    },
                    title: messages.cli_command_title.clone(),
                    message: if operation == "remove" {
                        messages.cli_command_removed.clone()
                    } else {
                        messages.cli_command_installed.clone()
                    },
                    detail: Some(detail.join("\n\n")),
                    buttons: vec![messages.cli_command_close.clone()],
                    default_id: None,
                    cancel_id: None,
                    technical_details: None,
                })
                .await;
            dsh_prelude::anyhow::Result::<()>::Ok(())
        }
        .await;
        if let Err(error) = result {
            if self.host.is_quitting() {
                return;
            }
            let code = error
                .downcast_ref::<CommandWorkerError>()
                .map_or_else(|| command_error_code(&error), |error| error.code.as_str());
            if code == "ECANCELED" {
                return;
            }
            self.host
                .show(MessageBoxOptions {
                    kind: DialogKind::Error,
                    title: messages.cli_command_title.clone(),
                    message: match code {
                        "ESTALE" => messages.cli_command_changed.clone(),
                        "EOWNERSHIP" => messages.cli_command_ownership_error.clone(),
                        _ => messages.cli_command_failed.clone(),
                    },
                    detail: None,
                    buttons: vec![messages.cli_command_close.clone()],
                    default_id: None,
                    cancel_id: None,
                    technical_details: Some(format!("{error:#}")),
                })
                .await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn presentation_keeps_button_indices_and_shadow_warning() {
        let mut messages = DesktopCommandMessages::default();
        messages.cli_command_location = "At {path}".into();
        messages.cli_command_selected = "Selected {path}".into();
        messages.cli_command_target = "Target {path}".into();
        messages.cli_command_shadowed = "Shadowed".into();
        messages.cli_command_title = "Command".into();
        messages.cli_command_not_installed = "Install?".into();
        messages.cli_command_install = "Install".into();
        messages.cancel = "Cancel".into();
        let presentation = CommandPresentation {
            managed: false,
            available: false,
            destination: "/usr/local/bin/dsh".into(),
            active_command: Some("/opt/dsh".into()),
            target: None,
            selection_unknown: None,
        };
        let dialog = present_command_management(&presentation, &messages, "darwin");
        assert_eq!(dialog.kind, DialogKind::Warning);
        assert_eq!(dialog.buttons, ["Install", "Cancel"]);
        assert_eq!(dialog.cancel_id, Some(1));
        assert!(dialog.detail.unwrap().contains("Shadowed"));
    }

    #[test]
    fn windows_command_comparison_is_case_insensitive_and_normalized() {
        assert!(same_command(
            "C:\\Tools\\dsh.cmd",
            "c:/tools/./dsh.cmd",
            "win32"
        ));
        assert!(!same_command("/a/dsh", "/A/dsh", "darwin"));
    }

    #[test]
    fn response_parser_rejects_bad_fingerprint() {
        assert!(
            parse_state(
                &json!({"fingerprint":"bad","managed":false,"available":false}),
                "darwin"
            )
            .is_err()
        );
    }
}
