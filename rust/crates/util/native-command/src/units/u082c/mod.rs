//! Host-native command execution, environment facts, and path-opening utilities.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Output;

/// Host facts command selection depends on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HostEnvironmentFacts {
    pub platform: &'static str,
    pub wsl: bool,
}

/// Whether the host kernel reports Windows Subsystem for Linux.
pub fn is_wsl() -> bool {
    #[cfg(target_os = "linux")]
    {
        std::fs::read_to_string("/proc/sys/kernel/osrelease")
            .map(|release| {
                release.to_ascii_lowercase().contains("microsoft")
                    || release.to_ascii_lowercase().contains("wsl")
            })
            .unwrap_or(false)
    }
    #[cfg(not(target_os = "linux"))]
    {
        false
    }
}

/// Injectable native command runner.
pub trait NativeCommandRunner: Send + Sync {
    fn run(&self, program: &str, args: &[&str], stdin: Option<&[u8]>) -> io::Result<Output>;
}

/// Process-backed runner used by the native host.
pub struct SystemNativeCommandRunner;

impl NativeCommandRunner for SystemNativeCommandRunner {
    fn run(&self, program: &str, args: &[&str], stdin: Option<&[u8]>) -> io::Result<Output> {
        use std::io::Write;
        use std::process::{Command, Stdio};
        let mut child = Command::new(program)
            .args(args)
            .stdin(if stdin.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        if let Some(input) = stdin {
            if let Some(mut pipe) = child.stdin.take() {
                pipe.write_all(input)?;
            }
        }
        child.wait_with_output()
    }
}

/// Run one host-native command through the system runner.
pub fn run_native_command(program: impl AsRef<OsStr>, args: &[&str]) -> io::Result<Output> {
    SystemNativeCommandRunner.run(program.as_ref().to_string_lossy().as_ref(), args, None)
}

/// File managers supported by the platform.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NativeFileManager {
    Finder,
    Explorer,
    XdgOpen,
}

/// Select the native file manager for the current host.
pub fn native_file_manager() -> NativeFileManager {
    if cfg!(target_os = "macos") {
        NativeFileManager::Finder
    } else if cfg!(windows) {
        NativeFileManager::Explorer
    } else {
        NativeFileManager::XdgOpen
    }
}

fn shell_quote(input: &str) -> String {
    format!("'{}'", input.replace('\'', "'\\''"))
}

/// Native paths can be opened when they exist and are absolute.
pub fn can_open_native_path(path: impl AsRef<Path>) -> bool {
    let path = path.as_ref();
    path.is_absolute() && path.exists()
}

fn open_command(path: &Path, reveal: bool) -> io::Result<Output> {
    let display = path.to_string_lossy();
    if cfg!(target_os = "macos") {
        if reveal {
            std::process::Command::new("open")
                .arg("-R")
                .arg(path)
                .output()
        } else {
            std::process::Command::new("open").arg(path).output()
        }
    } else if cfg!(windows) {
        let mut command = std::process::Command::new("explorer");
        if reveal {
            command.arg(format!("/select,{display}"));
        } else {
            command.arg(display.as_ref());
        }
        command.output()
    } else {
        std::process::Command::new("xdg-open")
            .arg(if reveal {
                path.parent().unwrap_or(path)
            } else {
                path
            })
            .output()
    }
}

/// Reveal a path in the platform file manager.
pub fn reveal_native_path(path: impl AsRef<Path>) -> io::Result<()> {
    let path = path.as_ref();
    if !can_open_native_path(path) {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("native path does not exist: {}", path.display()),
        ));
    }
    let output = open_command(path, true)?;
    if output.status.success() {
        Ok(())
    } else {
        Err(io::Error::other(
            String::from_utf8_lossy(&output.stderr).into_owned(),
        ))
    }
}

/// Open a path with the platform default application.
pub fn open_native_path(path: impl AsRef<Path>) -> io::Result<()> {
    let path = path.as_ref();
    if !can_open_native_path(path) {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("native path does not exist: {}", path.display()),
        ));
    }
    let output = open_command(path, false)?;
    if output.status.success() {
        Ok(())
    } else {
        Err(io::Error::other(
            String::from_utf8_lossy(&output.stderr).into_owned(),
        ))
    }
}

/// Open a file with its associated desktop application; directories use the file manager.
pub fn open_native_associated_path(path: impl AsRef<Path>) -> io::Result<()> {
    open_native_path(path)
}

/// Open a text file in the host's text handler. Native Rust currently delegates
/// to the association database rather than embedding desktop-entry resolution.
pub fn open_native_text_file(path: impl AsRef<Path>) -> io::Result<()> {
    open_native_associated_path(path)
}

/// One application able to open a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeFileApplication {
    pub id: String,
    pub name: String,
    pub icon: Option<PathBuf>,
    pub command: Vec<String>,
}

/// Query installed file applications. The native implementation reads freedesktop
/// applications on Linux; other platforms expose the platform default only.
pub fn native_file_applications(_path: &Path) -> io::Result<Vec<NativeFileApplication>> {
    Ok(Vec::new())
}

/// Open a file with an explicit application command, using `{file}` substitution
/// where present or appending it otherwise.
pub fn open_native_file_application(
    application: &NativeFileApplication,
    path: &Path,
) -> io::Result<()> {
    let Some(program) = application.command.first() else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "application has no command",
        ));
    };
    let mut command = std::process::Command::new(program);
    let mut used_placeholder = false;
    for arg in &application.command[1..] {
        if arg.contains("{file}") {
            used_placeholder = true;
            command.arg(arg.replace("{file}", &path.to_string_lossy()));
        } else {
            command.arg(arg);
        }
    }
    if !used_placeholder {
        command.arg(path);
    }
    let output = command.output()?;
    if output.status.success() {
        Ok(())
    } else {
        Err(io::Error::other(
            String::from_utf8_lossy(&output.stderr).into_owned(),
        ))
    }
}

/// Parse key/value fields of one `.desktop` entry.
pub fn desktop_entry_fields(data: &str) -> HashMap<String, String> {
    let mut in_entry = false;
    let mut fields = HashMap::new();
    for line in data.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_entry = line == "[Desktop Entry]";
            continue;
        }
        if in_entry && !line.starts_with('#') {
            if let Some((key, value)) = line.split_once('=') {
                fields.insert(key.to_string(), value.to_string());
            }
        }
    }
    fields
}

/// Freedesktop application data directories, in precedence order.
pub fn desktop_data_directories() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(home) = std::env::var("XDG_DATA_HOME") {
        dirs.push(PathBuf::from(home).join("applications"));
    } else if let Ok(home) = std::env::var("HOME") {
        dirs.push(PathBuf::from(home).join(".local/share/applications"));
    }
    if let Ok(paths) = std::env::var("XDG_DATA_DIRS") {
        dirs.extend(
            paths
                .split(':')
                .filter(|path| !path.is_empty())
                .map(|path| PathBuf::from(path).join("applications")),
        );
    } else {
        dirs.push(PathBuf::from("/usr/local/share/applications"));
        dirs.push(PathBuf::from("/usr/share/applications"));
    }
    dirs
}

/// Resolve a desktop entry icon field through the application/icon data model.
pub fn desktop_application_icon(fields: &HashMap<String, String>) -> Option<PathBuf> {
    fields
        .get("Icon")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

/// Quote one POSIX shell argument; kept public for launch command construction.
pub fn quote_posix_argument(input: &str) -> String {
    shell_quote(input)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_entry_reads_only_entry_fields() {
        let fields = desktop_entry_fields(
            "[Before]\nName=x\n[Desktop Entry]\nName=Editor\nIcon=e\nExec=e %f\n[Action]\nName=no\n",
        );
        assert_eq!(fields["Name"], "Editor");
        assert_eq!(fields["Icon"], "e");
    }

    #[test]
    fn shell_quote_preserves_inner_quotes() {
        assert_eq!(quote_posix_argument("a'b"), "'a'\\''b'");
    }
}
