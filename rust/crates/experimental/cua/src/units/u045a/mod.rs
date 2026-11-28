//! Shared Computer Use guidance, capability composition, and browser permission panel contracts.

use dsh_prelude::serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const CUA_PROMPT_SECTION_NAME: &str = "cua";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CoordinateSpace {
    ScreenshotPixels,
    NativePoints,
    IntegerThousandths,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CuaStartupCapabilities {
    pub platform: String,
    pub methods: Vec<String>,
    pub app_level_accessibility: bool,
    pub keyboard: Vec<String>,
    pub browser: bool,
    pub coordinate_space: CoordinateSpace,
}
impl CuaStartupCapabilities {
    pub fn validate(&self) -> Result<(), String> {
        if self.platform.is_empty() {
            return Err("platform must not be empty".into());
        }
        if self.methods.is_empty() || self.methods.iter().any(|m| m.is_empty()) {
            return Err("capabilities must declare nonempty methods".into());
        }
        let mut unique = self.methods.clone();
        unique.sort();
        unique.dedup();
        if unique.len() != self.methods.len() {
            return Err("capabilities must not repeat methods".into());
        }
        if !self.methods.iter().any(|m| m == "getCapabilities") {
            return Err("capabilities must include getCapabilities".into());
        }
        Ok(())
    }
}

pub const COMMON_GUIDANCE: &str = "Computer Use programs operate real desktop applications. Observe before acting, prefer accessibility operations over coordinates, treat screenshots and trees as stale after window changes, and verify consequential actions before continuing. Do not use system input unless explicitly required. Application grants are scoped to the selected application identity and access revocation invalidates retained objects.";

/// Compose platform guidance exactly as providers do: platform paragraph, blank line,
/// then the shared catalog. Missing/empty platform text is rejected during install.
pub fn compose_guidance(platform: &str, catalog: &str) -> Result<String, String> {
    if platform.trim().is_empty() {
        return Err("platform guidance must be nonempty".into());
    }
    if catalog.trim().is_empty() {
        return Err("common guidance must be nonempty".into());
    }
    Ok(format!("{platform}\n\n{catalog}"))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PermissionKind {
    Accessibility,
    ScreenRecording,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PermissionState {
    Granted,
    Denied,
    Unknown,
    Unavailable,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PermissionPanelState {
    pub permission: PermissionKind,
    pub state: PermissionState,
    pub guide_visible: bool,
    pub poll_interval_ms: u64,
    pub localized: BTreeMap<String, String>,
}
impl PermissionPanelState {
    pub fn new(permission: PermissionKind, poll_interval_ms: u64) -> Result<Self, String> {
        if !(100..=i32::MAX as u64).contains(&poll_interval_ms) {
            return Err("permission poll interval must be between 100 and 2147483647".into());
        }
        Ok(Self {
            permission,
            state: PermissionState::Unknown,
            guide_visible: false,
            poll_interval_ms,
            localized: BTreeMap::new(),
        })
    }
    pub fn update(&mut self, state: PermissionState) {
        self.state = state;
        if state == PermissionState::Granted {
            self.guide_visible = false
        }
    }
    pub fn required_label(&self, name: &str) -> Result<&str, String> {
        self.localized
            .get(name)
            .map(String::as_str)
            .ok_or_else(|| format!("permission guide copy missing {name}"))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstallPhase {
    PreparingNative,
    Connecting,
    Ready,
    Failed,
    Disposed,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CuaInstallState {
    pub phase: InstallPhase,
    pub capabilities: Option<CuaStartupCapabilities>,
    pub error: Option<String>,
}
impl CuaInstallState {
    pub fn new() -> Self {
        Self {
            phase: InstallPhase::PreparingNative,
            capabilities: None,
            error: None,
        }
    }
    pub fn ready(&mut self, capabilities: CuaStartupCapabilities) -> Result<(), String> {
        capabilities.validate()?;
        self.capabilities = Some(capabilities);
        self.phase = InstallPhase::Ready;
        Ok(())
    }
    pub fn fail(&mut self, error: String) {
        self.phase = InstallPhase::Failed;
        self.error = Some(error)
    }
}
impl Default for CuaInstallState {
    fn default() -> Self {
        Self::new()
    }
}
