//! Command contributions and immutable catalog values.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::shortcuts::binding::{NormalizedBinding, ShortcutBinding, ShortcutCommandId};
use crate::shortcuts::configuration::BindingIssue;

/// Local input owner resolved before an application command.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ShortcutRegion {
    Page,
    Editable,
    Terminal,
}

/// Input delivery source.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ShortcutSource {
    Keyboard,
    Menu,
    Iframe,
    Webview,
}

/// Synchronous native input context. `target` is an opaque native element identity/debug label;
/// hit-testing and editable classification happen before dispatch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShortcutContext {
    pub source: Option<ShortcutSource>,
    pub region: ShortcutRegion,
    pub modal: Option<String>,
    pub target: Option<String>,
}

/// A resolved action captures its target; failures remain the owner's responsibility.
pub enum ShortcutResolution {
    Handled(Box<dyn FnOnce() + Send + Sync>),
    Blocked { reason: String },
    Pass,
}

impl ShortcutResolution {
    pub fn handled(run: impl FnOnce() + Send + Sync + 'static) -> Self {
        Self::Handled(Box::new(run))
    }
}

/// One command's labels, defaults, input ownership, and target resolver.
pub struct ShortcutCommand {
    pub id: ShortcutCommandId,
    pub label: Arc<dyn Fn() -> String + Send + Sync>,
    pub aliases: Vec<String>,
    pub defaults: std::collections::BTreeMap<String, ShortcutBinding>,
    pub regions: Vec<ShortcutRegion>,
    /// Allowed modal identifiers for Web/Linux keyboard input and explicit menu actions;
    /// Windows/macOS Desktop keyboard bindings take priority.
    pub modals: Vec<String>,
    pub resolve: Arc<dyn Fn(&ShortcutContext) -> ShortcutResolution + Send + Sync>,
}

impl Clone for ShortcutCommand {
    fn clone(&self) -> Self {
        Self {
            id: self.id.clone(),
            label: Arc::clone(&self.label),
            aliases: self.aliases.clone(),
            defaults: self.defaults.clone(),
            regions: self.regions.clone(),
            modals: self.modals.clone(),
            resolve: Arc::clone(&self.resolve),
        }
    }
}

/// JSON-compatible catalog row, shared by reference, tooltips, and controls.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ShortcutCatalogEntry {
    pub id: ShortcutCommandId,
    pub label: String,
    pub aliases: Vec<String>,
    pub keys: Vec<String>,
    pub aria: Option<String>,
    pub binding: Option<NormalizedBinding>,
    pub modified: bool,
    pub conflicts: Vec<ShortcutCommandId>,
    pub issue: Option<BindingIssue>,
}

/// Keyboard adapter input, with composition and local consumption already resolved.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShortcutGesture {
    pub code: String,
    /// Second physical key currently held with code; matching ignores pair order.
    #[serde(rename = "secondCode", skip_serializing_if = "Option::is_none")]
    pub second_code: Option<String>,
    pub control: bool,
    pub alt: bool,
    pub shift: bool,
    pub meta: bool,
    pub repeat: bool,
    pub composing: bool,
    #[serde(rename = "defaultPrevented")]
    pub default_prevented: bool,
}

/// Local fixed input delivered after controls, or a sequence-invalidating interaction.
pub enum ShortcutFixedInput {
    Keydown {
        gesture: ShortcutGesture,
        context: ShortcutContext,
        consume: Box<dyn FnMut() + Send + Sync>,
    },
    Reset,
}

/// Read-only input action contributed while its owning feature is mounted.
pub struct ShortcutFixedCommand {
    pub id: ShortcutCommandId,
    pub label: Arc<dyn Fn() -> String + Send + Sync>,
    pub keys: Vec<String>,
    /// Physical combinations reserved by this action, including individual sequence steps.
    pub bindings: Vec<ShortcutBinding>,
    pub group: ShortcutFixedGroup,
}

impl Clone for ShortcutFixedCommand {
    fn clone(&self) -> Self {
        Self {
            id: self.id.clone(),
            label: Arc::clone(&self.label),
            keys: self.keys.clone(),
            bindings: self.bindings.clone(),
            group: self.group,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ShortcutFixedGroup {
    Application,
    Input,
    Menus,
    Approval,
}

/// Localized fixed-action row; its key sequence is not an editable binding.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ShortcutFixedCatalogEntry {
    pub id: ShortcutCommandId,
    pub label: String,
    pub keys: Vec<String>,
    pub bindings: Vec<NormalizedBinding>,
    pub group: ShortcutFixedGroup,
}

/// Dispatch consumption is independent of later business-operation success.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ShortcutDispatch {
    Handled {
        command_id: ShortcutCommandId,
    },
    Blocked {
        command_id: ShortcutCommandId,
        reason: String,
    },
    Pass,
}
