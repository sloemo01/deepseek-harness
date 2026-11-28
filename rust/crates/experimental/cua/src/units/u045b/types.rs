use std::collections::BTreeMap;

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;

/// Helper-issued application selection; public app objects hold only this opaque handle.
pub type CuaAppHandle = String;
/// Helper-issued accessibility observation identity.
pub type CuaSnapshotId = String;
/// Opaque element reference valid for at least the lifetime of one snapshot.
pub type CuaElementId = String;
/// Native-provider digest of platform application metadata.
pub type CuaApplicationId = String;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CuaMouseButton {
    Left,
    Right,
    Middle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CuaInputDirection {
    Down,
    Up,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CuaModifier {
    Command,
    Control,
    Ctrl,
    Option,
    Alt,
    Shift,
    Win,
    Fn,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CuaPlatform {
    Darwin,
    Windows,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CuaBounds {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// Observed window metadata; identifiers are valid only while the window exists.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CuaWindowInfo {
    pub window_id: String,
    pub title: Option<String>,
    pub bounds: CuaBounds,
    pub focused: Option<bool>,
    pub minimized: Option<bool>,
    pub space: Option<i64>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CuaCapabilities {
    pub platform: CuaPlatform,
    pub methods: Vec<String>,
    pub app_level_accessibility: bool,
    pub keyboard: bool,
    pub browser: bool,
    pub coordinate_space: String,
    pub system_input: Option<bool>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

/// Installed or running application discovery record.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CuaAppInfo {
    pub id: String,
    pub display_name: String,
    pub is_running: bool,
    pub pid: Option<u32>,
    pub path: Option<String>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

/// Reports whether the provider successfully executed the requested operation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CuaActionResult {
    pub dispatched: bool,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

/// Hover dispatch and the effect observed by the provider.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CuaHoverResult {
    pub dispatched: bool,
    pub moved: Option<bool>,
    pub route: Option<String>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

/// Stored screenshot returned to a program for explicit inspection.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CuaProgramImage {
    pub attachment_id: String,
    pub path: String,
    pub width: u32,
    pub height: u32,
}

/// Full observation read options.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CuaAxOptions {
    pub include_menus: Option<bool>,
    pub details: Option<bool>,
    pub max_elements: Option<u32>,
    pub max_depth: Option<u32>,
}

/// Identity shown to the human before application access is granted.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CuaApplicationGrant {
    /// Lower-case hexadecimal SHA-256 digest admitted from the helper or configuration.
    pub id: CuaApplicationId,
    pub name: String,
    pub executable_path: Option<String>,
}

/// macOS privileges used by the native provider.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CuaSystemPermission {
    Accessibility,
    ScreenRecording,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CuaPermissionProcess {
    pub pid: Option<u32>,
    pub path: Option<String>,
    pub name: Option<String>,
}

/// Native access observations tagged with the provider's CUA platform.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "platform", rename_all = "lowercase")]
pub enum CuaSystemPermissionState {
    Darwin {
        accessibility: bool,
        screen_recording: bool,
        helper: CuaPermissionProcess,
        parent: CuaPermissionProcess,
        launch_application: Option<CuaLaunchApplication>,
    },
    Windows {
        session_locked: Option<bool>,
        capture_available: bool,
        elevated: bool,
        helper: CuaPermissionProcess,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CuaLaunchApplication {
    pub name: String,
    pub path: String,
    pub icon: Option<String>,
}

/// Saved grants and refused applications, independent of native permission checks and icons.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CuaApplicationState {
    pub allowed_apps: Vec<CuaApplicationGrant>,
    pub blocked_apps: Vec<CuaApplicationGrant>,
    pub persistent_available: bool,
}

/// Fixed request-image target for screenshots when no model route selects one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CuaScreenshotTargetConfig {
    pub long_edge: u32,
    pub max_bytes: usize,
}

/// Shared configuration fields extended by native platform providers.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CuaConfig {
    pub require_system_input_approval: bool,
    pub agent_preset: AgentPreset,
    pub screenshot_target: Option<CuaScreenshotTargetConfig>,
    pub allowed_apps: Vec<CuaApplicationGrant>,
    pub helper_path: Option<String>,
    pub build_timeout_ms: u32,
    pub timeout_ms: u32,
    pub connect_timeout_ms: u32,
    pub screenshot_timeout_ms: u32,
    pub ax_timeout_ms: u32,
    pub max_app_matches: u32,
    pub max_clipboard_bytes: usize,
    pub paste_read_timeout_ms: u32,
    pub max_request_bytes: usize,
    pub drag_duration_ms: u32,
    pub max_click_hold_ms: u32,
    pub drag_steps: u32,
    pub max_response_bytes: usize,
    pub text_event_interval_ms: f64,
    pub grace_ms: u32,
    pub max_elements: u32,
    pub max_depth: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum AgentPreset {
    Named(String),
    Disabled(bool),
}

impl Default for CuaConfig {
    fn default() -> Self {
        Self {
            require_system_input_approval: true,
            agent_preset: AgentPreset::Named("ptc".into()),
            screenshot_target: None,
            allowed_apps: Vec::new(),
            helper_path: None,
            build_timeout_ms: 300_000,
            timeout_ms: 30_000,
            connect_timeout_ms: 5_000,
            screenshot_timeout_ms: 5_000,
            ax_timeout_ms: 3_000,
            max_app_matches: 20,
            max_clipboard_bytes: 32 * 1024 * 1024,
            paste_read_timeout_ms: 1_000,
            max_request_bytes: 1024 * 1024,
            drag_duration_ms: 400,
            max_click_hold_ms: 5_000,
            drag_steps: 20,
            max_response_bytes: 32 * 1024 * 1024,
            text_event_interval_ms: 0.25,
            grace_ms: 3_000,
            max_elements: 2_000,
            max_depth: 25,
        }
    }
}

impl CuaConfig {
    /// The schemastery bounds that are externally visible through cordis.yml.
    pub fn validate(&self) -> Result<(), String> {
        fn range(name: &str, value: u32, min: u32, max: u32) -> Result<(), String> {
            if (min..=max).contains(&value) {
                Ok(())
            } else {
                Err(format!("{name} must be between {min} and {max}"))
            }
        }
        range("buildTimeoutMs", self.build_timeout_ms, 1, i32::MAX as u32)?;
        range("timeoutMs", self.timeout_ms, 1, i32::MAX as u32)?;
        range(
            "connectTimeoutMs",
            self.connect_timeout_ms,
            1,
            i32::MAX as u32,
        )?;
        range(
            "screenshotTimeoutMs",
            self.screenshot_timeout_ms,
            1,
            i32::MAX as u32,
        )?;
        range("axTimeoutMs", self.ax_timeout_ms, 1, i32::MAX as u32)?;
        range("maxAppMatches", self.max_app_matches, 1, 1000)?;
        range(
            "pasteReadTimeoutMs",
            self.paste_read_timeout_ms,
            1,
            i32::MAX as u32,
        )?;
        range("dragDurationMs", self.drag_duration_ms, 1, 5000)?;
        range("dragSteps", self.drag_steps, 1, 240)?;
        range("graceMs", self.grace_ms, 1, i32::MAX as u32)?;
        range("maxElements", self.max_elements, 1, 10000)?;
        range("maxDepth", self.max_depth, 1, 100)?;
        if self.max_clipboard_bytes < 1024 {
            return Err("maxClipboardBytes must be at least 1024".into());
        }
        if self.max_request_bytes < 1024 {
            return Err("maxRequestBytes must be at least 1024".into());
        }
        if self.max_response_bytes < 1024 {
            return Err("maxResponseBytes must be at least 1024".into());
        }
        if !(0.0..=1000.0).contains(&self.text_event_interval_ms) {
            return Err("textEventIntervalMs must be between 0 and 1000".into());
        }
        for app in &self.allowed_apps {
            validate_application_id(&app.id)?;
        }
        if let Some(target) = self.screenshot_target {
            range("screenshotTarget.longEdge", target.long_edge, 1, 16_384)?;
            if target.max_bytes < 1024 {
                return Err("screenshotTarget.maxBytes must be at least 1024".into());
            }
        }
        Ok(())
    }
}

pub fn validate_application_id(id: &str) -> Result<(), String> {
    if id.len() == 64
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        Ok(())
    } else {
        Err("Application id must be a lower-case 64 digit hexadecimal digest".into())
    }
}
