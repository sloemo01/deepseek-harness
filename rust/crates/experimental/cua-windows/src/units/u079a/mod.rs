//! Windows provider configuration, capabilities, guidance, and host/WSL launch contracts.
//!
//! Exact port of `packages/experimental/cua-windows`: plugin identity and capabilities
//! ([`self`]), guidance composition ([`guidance`]), helper preparation ([`native_build`]),
//! WSL host interoperation ([`windows_host`]), transport argv and selection
//! ([`transport`]), and the native wire protocol ([`runtime`]). The shared CUA pipeline
//! (`installCua`, `NativeClient`) is owned by the cua crate lane; process spawning is
//! owned by the subprocess lane. Narrow facades for both live beside their consumers.

use dsh_prelude::serde::{Deserialize, Serialize};

pub mod error;
pub mod guidance;
pub mod native_build;
pub mod runtime;
pub mod transport;
pub mod windows_host;

pub use guidance::{PLATFORM_GUIDANCE, guidance};
pub use windows_host::{WindowsHost, windows_host as classify_windows_host};

/// Loader identity of the Windows provider.
pub const PLUGIN_NAME: &str = "cua-windows";

/// Services required by shared CUA execution and managed native preparation.
pub const INJECT: &[&str] = &[
    "computerUse",
    "tools",
    "systemPrompt",
    "subprocess",
    "agents",
];

/// Methods declared to the shared pipeline, in exact oracle order.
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

/// Startup capabilities handed to `installCua`, exactly as `CAPABILITIES` in index.ts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowsStartupCapabilities {
    pub platform: String,
    pub methods: Vec<String>,
    pub app_level_accessibility: bool,
    pub keyboard: Vec<String>,
    pub browser: bool,
    pub coordinate_space: String,
}

impl Default for WindowsStartupCapabilities {
    fn default() -> Self {
        Self {
            platform: "windows".to_string(),
            methods: CAPABILITY_METHODS
                .iter()
                .map(|method| method.to_string())
                .collect(),
            app_level_accessibility: false,
            keyboard: vec!["window".to_string()],
            browser: false,
            coordinate_space: "screenshot-pixels".to_string(),
        }
    }
}

/// One pre-granted application entry; ids are SHA-256 hex digests.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AllowedApp {
    pub id: String,
    pub name: String,
    pub executable_path: String,
}

/// Explicit screenshot target when no model route selects one.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScreenshotTarget {
    pub long_edge: u64,
    pub max_bytes: u64,
}

/// Windows native waiting policy, alongside shared CUA resource limits.
///
/// Defaults mirror the Windows `Config` schema: the shared `CuaConfigFields` defaults
/// overridden by the Windows provider values in index.ts.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WindowsCuaConfig {
    pub require_system_input_approval: bool,
    /// Agent preset name, or `false` in the source schema; `None` models the disabled form.
    pub agent_preset: Option<String>,
    pub allowed_apps: Vec<AllowedApp>,
    pub screenshot_target: Option<ScreenshotTarget>,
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
    /// Shared schema permits fractional intervals up to 1000 ms; Windows defaults to 0.
    pub text_event_interval_ms: f64,
    pub max_request_bytes: u64,
    pub max_response_bytes: u64,
    pub max_clipboard_bytes: u64,
    pub max_app_matches: u64,
    pub drag_duration_ms: u64,
    pub max_click_hold_ms: u64,
    pub drag_steps: u64,
    pub max_elements: u64,
    pub max_depth: u64,
}

impl Default for WindowsCuaConfig {
    fn default() -> Self {
        Self {
            require_system_input_approval: true,
            agent_preset: Some("ptc".to_string()),
            allowed_apps: Vec::new(),
            screenshot_target: None,
            helper_path: None,
            timeout_ms: 60_000,
            connect_timeout_ms: 600_000,
            screenshot_timeout_ms: 60_000,
            ax_timeout_ms: 60_000,
            paste_read_timeout_ms: 60_000,
            grace_ms: 60_000,
            build_timeout_ms: 300_000,
            windows_power_shell_path: "powershell.exe".into(),
            poll_interval_ms: 25,
            text_event_interval_ms: 0.0,
            max_request_bytes: 1024 * 1024,
            max_response_bytes: 32 * 1024 * 1024,
            max_clipboard_bytes: 32 * 1024 * 1024,
            max_app_matches: 20,
            drag_duration_ms: 400,
            max_click_hold_ms: 5000,
            drag_steps: 20,
            max_elements: 2000,
            max_depth: 25,
        }
    }
}

const INT_MAX: u64 = 2_147_483_647;

impl WindowsCuaConfig {
    /// Validate platform configuration before locating and launching the helper.
    ///
    /// The TypeScript schema is enforced by schemastery, whose error wording is
    /// library-owned; this port preserves the accepted/rejected domain exactly and uses
    /// close diagnostic wording. `helperPath` absoluteness is additionally enforced in
    /// `apply` with the exact message `Windows CUA helperPath must be absolute`.
    pub fn validate(&self) -> Result<(), String> {
        if let Some(path) = &self.helper_path {
            let absolute = path.starts_with('/')
                || path.starts_with("\\\\")
                || windows_host::win32_is_absolute(path);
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
            if value == 0 || value > INT_MAX {
                return Err(format!(
                    "{name} must be a positive integer no greater than 2147483647"
                ));
            }
        }
        if !(0.0..=1000.0).contains(&self.text_event_interval_ms) {
            return Err("textEventIntervalMs must be between 0 and 1000".into());
        }
        for (name, value) in [
            ("maxRequestBytes", self.max_request_bytes),
            ("maxResponseBytes", self.max_response_bytes),
            ("maxClipboardBytes", self.max_clipboard_bytes),
        ] {
            if !(1024..=INT_MAX).contains(&value) {
                return Err(format!(
                    "{name} must be an integer between 1024 and 2147483647"
                ));
            }
        }
        if self.max_click_hold_ms > INT_MAX {
            return Err("maxClickHoldMs must be no greater than 2147483647".into());
        }
        if !(1..=1000).contains(&self.max_app_matches) {
            return Err("maxAppMatches must be between 1 and 1000".into());
        }
        if !(1..=5000).contains(&self.drag_duration_ms) {
            return Err("dragDurationMs must be between 1 and 5000".into());
        }
        if !(1..=240).contains(&self.drag_steps) {
            return Err("dragSteps must be between 1 and 240".into());
        }
        if !(1..=10000).contains(&self.max_elements) {
            return Err("maxElements must be between 1 and 10000".into());
        }
        if !(1..=100).contains(&self.max_depth) {
            return Err("maxDepth must be between 1 and 100".into());
        }
        if let Some(preset) = &self.agent_preset {
            if preset.is_empty() {
                return Err("agentPreset must not be empty".into());
            }
        }
        for app in &self.allowed_apps {
            if app.id.len() != 64
                || !app
                    .id
                    .chars()
                    .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c))
            {
                return Err("allowedApps ids must be 64 lowercase hex characters".into());
            }
            if app.executable_path.is_empty() {
                return Err("allowedApps executablePath must not be empty".into());
            }
        }
        if let Some(target) = &self.screenshot_target {
            if !(1..=16_384).contains(&target.long_edge) {
                return Err("screenshotTarget longEdge must be between 1 and 16384".into());
            }
            if target.max_bytes < 1024 {
                return Err("screenshotTarget maxBytes must be at least 1024".into());
            }
        }
        Ok(())
    }
}

/// Provider wiring facts passed to `installCua` that are not transport or guidance:
/// Windows tracks held input state and permission parameters carry only the permission.
pub const HELD_INPUT_STATE: bool = true;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capabilities_match_the_oracle() {
        let capabilities = WindowsStartupCapabilities::default();
        assert_eq!(capabilities.platform, "windows");
        assert!(!capabilities.app_level_accessibility);
        assert!(!capabilities.browser);
        assert_eq!(capabilities.keyboard, vec!["window".to_string()]);
        assert_eq!(capabilities.coordinate_space, "screenshot-pixels");
        assert_eq!(capabilities.methods.len(), CAPABILITY_METHODS.len());
        assert_eq!(capabilities.methods[0], "getCapabilities");
        assert_eq!(capabilities.methods.last().unwrap(), "screenshot");
    }

    #[test]
    fn windows_input_defaults_resolve_without_a_compiler_path() {
        let config = WindowsCuaConfig::default();
        assert!(config.validate().is_ok());
        assert_eq!(config.poll_interval_ms, 25);
        assert_eq!(config.text_event_interval_ms, 0.0);
        assert_eq!(config.connect_timeout_ms, 600_000);
        assert_eq!(config.build_timeout_ms, 300_000);
        assert_eq!(config.max_response_bytes, 32 * 1024 * 1024);
    }

    #[test]
    fn rejects_out_of_domain_values() {
        assert!(
            WindowsCuaConfig {
                poll_interval_ms: 0,
                ..Default::default()
            }
            .validate()
            .is_err()
        );
        assert!(
            WindowsCuaConfig {
                max_response_bytes: 2u64.pow(31),
                ..Default::default()
            }
            .validate()
            .is_err()
        );
        assert!(
            WindowsCuaConfig {
                max_response_bytes: 1023,
                ..Default::default()
            }
            .validate()
            .is_err()
        );
        assert!(
            WindowsCuaConfig {
                helper_path: Some("relative.exe".into()),
                ..Default::default()
            }
            .validate()
            .is_err()
        );
        assert!(
            WindowsCuaConfig {
                helper_path: Some("C:\\\\helpers\\\\cua.exe".into()),
                ..Default::default()
            }
            .validate()
            .is_ok()
        );
    }
}
