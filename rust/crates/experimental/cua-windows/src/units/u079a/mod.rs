//! Windows provider configuration, capabilities, guidance, and host/WSL launch contracts.

use dsh_prelude::serde::{Deserialize, Serialize};

pub const PLATFORM_GUIDANCE: &str = "Windows: accessibility tree operations are available only at window level. Simulated mouse and keyboard input are available at window level. Supported modifiers: ctrl, alt, shift, win. control is an alias for ctrl. Key and mouse holds use desktop input. Keep the target in front while holding inputs. Release through the same window. After focus changes, an up releases desktop input without restoring focus; the original window may not receive that event.";
pub const CAPABILITY_METHODS: &[&str] = &[
    "getCapabilities",
    "listApps",
    "getApp",
    "activate",
    "show",
    "listWindows",
    "getState",
    "listActions",
    "getActionSchema",
    "performAction",
    "invoke",
    "mouseMove",
    "toggleMouse",
    "click",
    "setValue",
    "selectText",
    "typeText",
    "paste",
    "pressKey",
    "sendKeyEvent",
    "scroll",
    "drag",
    "screenshot",
];

/// Windows native waiting policy, alongside shared CUA resource limits.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowsCuaConfig {
    pub helper_path: Option<String>,
    pub timeout_ms: u64,
    pub connect_timeout_ms: u64,
    pub screenshot_timeout_ms: u64,
    pub ax_timeout_ms: u64,
    pub paste_read_timeout_ms: u64,
    pub grace_ms: u64,
    pub build_timeout_ms: u64,
    pub windows_power_shell_path: String,
    pub poll_interval_ms: u64,
    pub text_event_interval_ms: u64,
    pub max_request_bytes: usize,
    pub max_response_bytes: usize,
    pub max_clipboard_bytes: usize,
}
impl Default for WindowsCuaConfig {
    fn default() -> Self {
        Self {
            helper_path: None,
            timeout_ms: 60_000,
            connect_timeout_ms: 600_000,
            screenshot_timeout_ms: 60_000,
            ax_timeout_ms: 60_000,
            paste_read_timeout_ms: 60_000,
            grace_ms: 60_000,
            build_timeout_ms: 600_000,
            windows_power_shell_path: "powershell.exe".into(),
            poll_interval_ms: 25,
            text_event_interval_ms: 0,
            max_request_bytes: 1024 * 1024,
            max_response_bytes: 16 * 1024 * 1024,
            max_clipboard_bytes: 1024 * 1024,
        }
    }
}
impl WindowsCuaConfig {
    pub fn validate(&self) -> Result<(), String> {
        if let Some(path) = &self.helper_path {
            let absolute = path.starts_with('/')
                || path.starts_with("\\\\")
                || (path.len() > 2 && path.as_bytes()[1] == b':');
            if !absolute {
                return Err("Windows CUA helperPath must be absolute".into());
            }
        }
        if self.windows_power_shell_path.is_empty() {
            return Err("windowsPowerShellPath must not be empty".into());
        }
        for (name, value) in [
            ("timeoutMs", self.timeout_ms),
            ("connectTimeoutMs", self.connect_timeout_ms),
            ("screenshotTimeoutMs", self.screenshot_timeout_ms),
            ("axTimeoutMs", self.ax_timeout_ms),
            ("pasteReadTimeoutMs", self.paste_read_timeout_ms),
            ("graceMs", self.grace_ms),
            ("buildTimeoutMs", self.build_timeout_ms),
            ("pollIntervalMs", self.poll_interval_ms),
        ] {
            if value == 0 || value > i32::MAX as u64 {
                return Err(format!(
                    "{name} must be a positive integer no greater than 2147483647"
                ));
            }
        }
        if self.text_event_interval_ms > i32::MAX as u64 {
            return Err("textEventIntervalMs must be no greater than 2147483647".into());
        }
        if self.max_request_bytes == 0
            || self.max_response_bytes == 0
            || self.max_clipboard_bytes == 0
        {
            return Err("byte limits must be positive".into());
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowsHostKind {
    Native,
    Wsl,
    Unsupported,
}

pub fn windows_host(platform: &str) -> WindowsHostKind {
    match platform {
        "win32" => WindowsHostKind::Native,
        "linux" => WindowsHostKind::Wsl,
        _ => WindowsHostKind::Unsupported,
    }
}

/// Architecture accepted for the Windows helper payload.
pub fn native_host_architecture(platform: &str, arch: &str) -> Result<&'static str, String> {
    match (platform, arch) {
        ("win32", "x64") | ("linux", "x64") => Ok("x64"),
        ("win32", "arm64") | ("linux", "arm64") => Ok("arm64"),
        (platform, arch) => Err(format!("unsupported Windows helper host {platform}/{arch}")),
    }
}

pub fn runtime_transport(host: WindowsHostKind) -> &'static str {
    match host {
        WindowsHostKind::Wsl => "stdio",
        WindowsHostKind::Native => "pipe",
        WindowsHostKind::Unsupported => "unsupported",
    }
}

/// Element ids are UI Automation RuntimeIds formatted as slash-separated integer strings.
pub fn valid_uia_runtime_id(value: &str) -> bool {
    !value.is_empty()
        && value
            .split('/')
            .all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_digit()))
}

/// Actions use case-sensitive Pattern.Action names.
pub fn valid_pattern_action(value: &str) -> bool {
    let Some((pattern, action)) = value.split_once('.') else {
        return false;
    };
    !pattern.is_empty() && !action.is_empty() && !action.contains('.')
}

pub const GET_ACCESSIBILITY_TREE_DETAIL: &str = "Set the node count or depth for one read. Windows accepts maxElements from 1 to 10000 and maxDepth from 1 to 100. Omitted limits use the provider settings; maxDepth=1 includes only the window root. If the tree is truncated, select a narrower window or increase the relevant limit. includeMenus expands menu contents. Element IDs are UI Automation RuntimeIds formatted as slash-separated integer strings, such as \"12/345/6\". Pass the complete string unchanged as elementId. Each element lists all its supported patterns, not action names. Disabled is an observed state, not a prohibition on attempting an operation.";
pub const PERFORM_ACTION_DETAIL: &str = "Use the exact Pattern.Action name. Omit argument or pass null for a parameter-free operation. Pass a single parameter as its direct JSON value; pass multiple parameters as an object using their native names. Enum values use their exact names as strings. Examples: await win.performAction(id, \"Value.SetValue\", \"hello\"); await win.performAction(id, \"Window.SetWindowVisualState\", \"Normal\"); await win.performAction(id, \"Transform.Resize\", { width: 800, height: 600 }).";

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn runtime_ids_are_slash_separated_integers() {
        assert!(valid_uia_runtime_id("12/345/6"));
        assert!(!valid_uia_runtime_id("12//6"));
    }
}
