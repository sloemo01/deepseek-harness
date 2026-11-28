//! Product-window preference IPC and native input interception state.
//!
//! GPUI supplies keyboard events differently from Electron, so the platform
//! adaptation is explicit: [`DesktopShortcutIndex`] owns catalog/revision/menu
//! state, while [`DesktopInputInterceptor`] implements the physical-key dispatch
//! state machine against host-supplied frame and focus facts. Persistence uses
//! the same versioned `keybindings.json` format as the Electron shell.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use dsh_client_shortcuts::units::u144a::{
    NormalizedBinding, PhysicalModifier, ShortcutConfigSnapshot, ShortcutConfigStatus,
    ShortcutDefinition, ShortcutDocument, ShortcutEdit, ShortcutPersistence, ShortcutPlatform,
    ShortcutRuntime, ShortcutStorage, binding_key, effective_shortcuts, parse_shortcut_definitions,
    parse_shortcut_edit, present_binding,
};
use dsh_prelude::anyhow::ensure;
use dsh_prelude::async_trait;
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_util_atomic_write::{WriteFileAtomicOptions, write_file_atomic};

/// Private desktop shortcut channel names kept byte-for-byte compatible.
pub mod desktop_ipc {
    pub const SHORTCUTS_INPUT: &str = "dsh-desktop:shortcuts-input";
    pub const SHORTCUTS_CLOSE_WINDOW: &str = "dsh-desktop:shortcuts-close-window";
    pub const SHORTCUTS_GET: &str = "dsh-desktop:shortcuts-get";
    pub const SHORTCUTS_EDIT: &str = "dsh-desktop:shortcuts-edit";
    pub const SHORTCUTS_CHANGED: &str = "dsh-desktop:shortcuts-changed";
    pub const SHORTCUTS_RECORDING: &str = "dsh-desktop:shortcuts-recording";
}

struct DesktopShortcutFileStorage {
    path: PathBuf,
}

#[async_trait]
impl ShortcutStorage for DesktopShortcutFileStorage {
    async fn read(&self) -> Result<Option<String>, String> {
        match dsh_prelude::tokio::fs::read_to_string(&self.path).await {
            Ok(raw) => Ok(Some(raw)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.to_string()),
        }
    }

    async fn write(&self, raw: &str) -> Result<(), String> {
        write_file_atomic(
            &self.path,
            raw,
            WriteFileAtomicOptions {
                mode: 0o600,
                dir_mode: Some(0o700),
            },
        )
        .await
        .map_err(|error| error.to_string())
    }
}

/// Open the device configuration with atomic replacement.
pub fn desktop_keybindings(
    user_data: impl Into<PathBuf>,
    platform: ShortcutPlatform,
    publish: impl Fn(ShortcutConfigSnapshot) + Send + Sync + 'static,
) -> ShortcutPersistence {
    ShortcutPersistence::new(
        Arc::new(DesktopShortcutFileStorage {
            path: user_data.into().join("keybindings.json"),
        }),
        ShortcutRuntime::Desktop,
        platform,
        false,
        publish,
    )
}

fn modifier_text(modifiers: &[PhysicalModifier]) -> String {
    modifiers
        .iter()
        .map(|modifier| modifier.as_str())
        .collect::<Vec<_>>()
        .join("+")
}

/// Convert ARIA presentation to the native menu accelerator spelling.
pub fn menu_accelerator(
    binding: Option<&NormalizedBinding>,
    platform: ShortcutPlatform,
) -> Option<String> {
    let aria = present_binding(binding, platform).aria?;
    let meta = if platform == ShortcutPlatform::Macos {
        "Command+"
    } else {
        "Super+"
    };
    let mut value = aria.replacen("Meta+", meta, 1);
    for (arrow, replacement) in [
        ("ArrowUp", "Up"),
        ("ArrowDown", "Down"),
        ("ArrowLeft", "Left"),
        ("ArrowRight", "Right"),
    ] {
        if value.ends_with(arrow) {
            value.truncate(value.len() - arrow.len());
            value.push_str(replacement);
            break;
        }
    }
    Some(value)
}

/// Native menu construction values independent of a toolkit handle.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DesktopMenuItem {
    pub id: Option<String>,
    pub label: String,
    pub enabled: bool,
    pub accelerator: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DesktopFileMenu {
    pub label: String,
    pub close_page: DesktopMenuItem,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase", crate = "dsh_prelude::serde")]
pub enum DesktopShortcutInputKind {
    Keyboard,
    Menu,
    Iframe,
    Webview,
}

/// Trusted input envelope sent to the product document.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", crate = "dsh_prelude::serde")]
pub struct DesktopShortcutInput {
    pub kind: DesktopShortcutInputKind,
    pub revision: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frame_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub second_code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repeat: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub control: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub alt: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shift: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub meta: Option<bool>,
}

#[derive(Clone, Debug, Default)]
struct ShortcutIndexState {
    definitions: Vec<ShortcutDefinition>,
    keys: HashSet<String>,
    revision: Option<String>,
    close_binding: Option<NormalizedBinding>,
    settings_binding: Option<NormalizedBinding>,
    settings_enabled: bool,
    recording: bool,
}

/// Catalog, revision, menu accelerator, and recording state.
pub struct DesktopShortcutIndex {
    platform: ShortcutPlatform,
    state: Mutex<ShortcutIndexState>,
    menu_changed: Mutex<bool>,
}

impl DesktopShortcutIndex {
    pub fn new(platform: ShortcutPlatform) -> Self {
        Self {
            platform,
            state: Mutex::new(ShortcutIndexState::default()),
            menu_changed: Mutex::new(false),
        }
    }

    /// Apply one accepted persistence publication exactly as the Electron shell does.
    pub fn publish(&self, snapshot: &ShortcutConfigSnapshot) {
        let mut state = self.state.lock().expect("shortcut index poisoned");
        let was_close_enabled = state.revision.is_some();
        let was_settings_enabled = state.settings_enabled;
        let previous_close = menu_accelerator(state.close_binding.as_ref(), self.platform);
        let previous_settings = menu_accelerator(state.settings_binding.as_ref(), self.platform);
        state.revision =
            if state.definitions.is_empty() || snapshot.status == ShortcutConfigStatus::Loading {
                None
            } else {
                Some(snapshot.revision.clone())
            };
        state.settings_enabled = state.revision.is_some()
            && state
                .definitions
                .iter()
                .any(|entry| entry.id.0 == "settings.open");
        let rows = if snapshot.status == ShortcutConfigStatus::Loading {
            Vec::new()
        } else {
            effective_shortcuts(
                &state.definitions,
                &snapshot.document,
                ShortcutRuntime::Desktop,
                self.platform,
            )
        };
        state.keys = rows
            .iter()
            .filter(|row| row.binding.is_some() && row.issue.is_none() && row.conflicts.is_empty())
            .filter_map(|row| row.binding.as_ref().map(binding_key))
            .collect();
        let active = |id: &str| {
            rows.iter()
                .find(|row| row.id.0 == id)
                .filter(|row| row.issue.is_none() && row.conflicts.is_empty())
                .and_then(|row| row.binding.clone())
        };
        state.close_binding = active("page.close");
        state.settings_binding = active("settings.open");
        let changed = was_close_enabled != state.revision.is_some()
            || was_settings_enabled != state.settings_enabled
            || previous_close != menu_accelerator(state.close_binding.as_ref(), self.platform)
            || previous_settings
                != menu_accelerator(state.settings_binding.as_ref(), self.platform);
        if changed {
            *self
                .menu_changed
                .lock()
                .expect("shortcut menu flag poisoned") = true;
        }
    }

    pub fn take_menu_changed(&self) -> bool {
        std::mem::replace(
            &mut *self
                .menu_changed
                .lock()
                .expect("shortcut menu flag poisoned"),
            false,
        )
    }

    pub fn set_definitions(&self, definitions: Vec<ShortcutDefinition>) {
        self.state
            .lock()
            .expect("shortcut index poisoned")
            .definitions = definitions;
    }

    pub fn parse_definitions(input: &serde_json::Value) -> Result<Vec<ShortcutDefinition>, String> {
        parse_shortcut_definitions(input)
    }

    pub fn parse_edit(input: &serde_json::Value) -> Result<ShortcutEdit, String> {
        parse_shortcut_edit(input)
    }

    pub fn set_recording(&self, active: bool) {
        self.state
            .lock()
            .expect("shortcut index poisoned")
            .recording = active;
    }

    pub fn recording(&self) -> bool {
        self.state
            .lock()
            .expect("shortcut index poisoned")
            .recording
    }

    pub fn revision(&self) -> Option<String> {
        self.state
            .lock()
            .expect("shortcut index poisoned")
            .revision
            .clone()
    }

    pub fn keys(&self) -> HashSet<String> {
        self.state
            .lock()
            .expect("shortcut index poisoned")
            .keys
            .clone()
    }

    pub fn close_binding(&self) -> Option<NormalizedBinding> {
        self.state
            .lock()
            .expect("shortcut index poisoned")
            .close_binding
            .clone()
    }

    pub fn settings_binding(&self) -> Option<NormalizedBinding> {
        self.state
            .lock()
            .expect("shortcut index poisoned")
            .settings_binding
            .clone()
    }

    pub fn settings_enabled(&self) -> bool {
        self.state
            .lock()
            .expect("shortcut index poisoned")
            .settings_enabled
    }

    pub fn file_menu(&self, file_menu: &str, close_page: &str) -> DesktopFileMenu {
        let revision_enabled = self.revision().is_some();
        DesktopFileMenu {
            label: file_menu.to_owned(),
            close_page: DesktopMenuItem {
                id: Some("dsh-page-close".to_owned()),
                label: close_page.to_owned(),
                enabled: revision_enabled,
                accelerator: menu_accelerator(self.close_binding().as_ref(), self.platform),
            },
        }
    }

    pub fn settings_menu_item(&self, label: &str, available: bool) -> DesktopMenuItem {
        DesktopMenuItem {
            id: Some("dsh-settings-open".to_owned()),
            label: label.to_owned(),
            enabled: available && self.settings_enabled(),
            accelerator: menu_accelerator(self.settings_binding().as_ref(), self.platform),
        }
    }

    /// Validate menu invocation preconditions and produce the trusted menu input.
    pub fn menu_input(
        &self,
        command_id: &str,
        focused: bool,
        enabled: bool,
        overlay_blocked: bool,
    ) -> Option<DesktopShortcutInput> {
        let state = self.state.lock().expect("shortcut index poisoned");
        if !focused || !enabled || overlay_blocked || state.recording {
            return None;
        }
        let revision = state.revision.clone()?;
        let valid = match command_id {
            "page.close" => true,
            "settings.open" => state.settings_enabled,
            _ => false,
        };
        valid.then_some(DesktopShortcutInput {
            kind: DesktopShortcutInputKind::Menu,
            revision,
            command_id: Some(command_id.to_owned()),
            frame_name: None,
            code: None,
            second_code: None,
            repeat: None,
            control: None,
            alt: None,
            shift: None,
            meta: None,
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DesktopInputType {
    KeyDown,
    KeyUp,
}

/// Native adapter input mirroring Electron's `Input` fields used by the oracle.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DesktopPhysicalInput {
    pub kind: DesktopInputType,
    pub key: String,
    pub code: String,
    pub control: bool,
    pub alt: bool,
    pub shift: bool,
    pub meta: bool,
    pub is_auto_repeat: bool,
    pub is_composing: bool,
    pub alt_graph: bool,
    pub default_prevented: bool,
}

/// Host-supplied frame facts. Names are the same frame names exposed to the product.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DesktopInputFrame {
    pub id: u64,
    pub name: String,
    pub parent: Option<Box<DesktopInputFrame>>,
    pub is_main: bool,
}

/// Current window/input facts supplied synchronously by the native owner.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DesktopInputEnvironment {
    pub window_active: bool,
    pub window_focused: bool,
    pub window_enabled: bool,
    pub guest_focused: bool,
    pub overlay_revision: u64,
    pub overlay_blocked: bool,
    pub editing_input: bool,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct DesktopInputDecision {
    pub prevent_default: bool,
    pub ignore_menu_shortcuts: bool,
    pub reset: bool,
    pub emit: Option<DesktopShortcutInput>,
}

/// Per-contents input state. Chords and consumed keyups remain scoped to one
/// focused frame and one shortcut revision.
pub struct DesktopInputInterceptor {
    index: Arc<DesktopShortcutIndex>,
    platform: ShortcutPlatform,
    guest_name: Option<String>,
    dead_key: bool,
    held: HashSet<String>,
    consumed: HashMap<String, &'static str>,
    input_frame: Option<u64>,
    input_revision: Option<String>,
    overlay_revision: u64,
}

impl DesktopInputInterceptor {
    pub fn new(
        index: Arc<DesktopShortcutIndex>,
        platform: ShortcutPlatform,
        guest_name: Option<String>,
    ) -> Self {
        Self {
            index,
            platform,
            guest_name,
            dead_key: false,
            held: HashSet::new(),
            consumed: HashMap::new(),
            input_frame: None,
            input_revision: None,
            overlay_revision: 0,
        }
    }

    pub fn reset(&mut self) {
        self.dead_key = false;
        self.held.clear();
        self.consumed.clear();
        self.input_frame = None;
        self.input_revision = None;
    }

    fn modifiers(input: &DesktopPhysicalInput) -> Vec<PhysicalModifier> {
        let mut output = Vec::new();
        if input.control {
            output.push(PhysicalModifier::Control);
        }
        if input.alt {
            output.push(PhysicalModifier::Alt);
        }
        if input.shift {
            output.push(PhysicalModifier::Shift);
        }
        if input.meta {
            output.push(PhysicalModifier::Meta);
        }
        output
    }

    fn matches_menu_key(
        binding: Option<&NormalizedBinding>,
        input: &DesktopPhysicalInput,
        modifiers: &[PhysicalModifier],
        platform: ShortcutPlatform,
    ) -> bool {
        let Some(binding) = binding else {
            return false;
        };
        if binding.second_code.is_some()
            || modifier_text(modifiers) != modifier_text(&binding.modifiers)
        {
            return false;
        }
        if let Some(letter) = binding.code.strip_prefix("Key") {
            return input.key.eq_ignore_ascii_case(letter);
        }
        if let Some(digit) = binding.code.strip_prefix("Digit") {
            return input.key == digit;
        }
        let accelerator_key = menu_accelerator(Some(binding), platform)
            .and_then(|accelerator| accelerator.split('+').last().map(str::to_owned));
        if let Some(accelerator_key) = accelerator_key {
            if accelerator_key.chars().count() == 1 {
                return input.key.eq_ignore_ascii_case(&accelerator_key);
            }
        }
        input.code == binding.code
    }

    /// Process one physical input before local application controls see it.
    pub fn before_input(
        &mut self,
        input: &DesktopPhysicalInput,
        frame: Option<&DesktopInputFrame>,
        environment: DesktopInputEnvironment,
    ) -> DesktopInputDecision {
        let mut decision = DesktopInputDecision::default();
        if environment.overlay_revision != self.overlay_revision {
            self.reset();
            self.overlay_revision = environment.overlay_revision;
            decision.reset = true;
        }
        if environment.overlay_blocked {
            decision.prevent_default = true;
            return decision;
        }
        if input.default_prevented {
            self.reset();
            decision.reset = true;
            return decision;
        }
        if environment.editing_input {
            self.held.clear();
            self.consumed.clear();
            decision.ignore_menu_shortcuts = true;
            return decision;
        }
        let revision = self.index.revision();
        if !environment.window_active
            || !environment.window_focused
            || !environment.window_enabled
            || revision.is_none()
            || (self.guest_name.is_some() && !environment.guest_focused)
        {
            self.held.clear();
            self.consumed.clear();
            return decision;
        }
        let revision = revision.expect("checked");
        let modifiers = Self::modifiers(input);
        let mut binding = NormalizedBinding {
            code: input.code.clone(),
            second_code: None,
            modifiers: modifiers.clone(),
        };
        let key = binding_key(&binding);
        let keys = self.index.keys();
        let key_match = keys.contains(&key);
        let menu_match = Self::matches_menu_key(
            self.index.close_binding().as_ref(),
            input,
            &modifiers,
            self.platform,
        ) || Self::matches_menu_key(
            self.index.settings_binding().as_ref(),
            input,
            &modifiers,
            self.platform,
        );
        decision.ignore_menu_shortcuts = self.index.recording() || key_match || menu_match;
        let composing =
            input.is_composing || input.key == "Dead" || self.dead_key || input.alt_graph;
        if input.kind == DesktopInputType::KeyDown {
            self.dead_key = input.key == "Dead";
        }
        if self.index.recording() || composing || frame.is_none() {
            self.held.clear();
            self.consumed.clear();
            return decision;
        }
        let frame = frame.expect("checked");
        let scoped = matches!(
            self.platform,
            ShortcutPlatform::Windows | ShortcutPlatform::Macos
        );
        let mut priority = false;
        if scoped {
            if self.input_frame != Some(frame.id)
                || self.input_revision.as_deref() != Some(revision.as_str())
            {
                self.held.clear();
                self.input_frame = Some(frame.id);
                self.input_revision = Some(revision.clone());
            }
            let modifier_key = matches!(
                input.code.as_str(),
                "ControlLeft"
                    | "ControlRight"
                    | "AltLeft"
                    | "AltRight"
                    | "ShiftLeft"
                    | "ShiftRight"
                    | "MetaLeft"
                    | "MetaRight"
            );
            if input.kind == DesktopInputType::KeyUp {
                if self.consumed.get(&input.code) == Some(&"press") {
                    decision.prevent_default = true;
                }
                self.consumed.remove(&input.code);
                self.held.remove(&input.code);
                if modifier_key {
                    self.held.clear();
                }
                return decision;
            }
            if !input.is_auto_repeat {
                self.consumed.remove(&input.code);
            }
            if modifier_key {
                self.held.clear();
                return decision;
            }
            if input.is_auto_repeat && self.consumed.contains_key(&input.code) && !key_match {
                decision.prevent_default = true;
                return decision;
            }
            if input.is_auto_repeat && !self.held.contains(&input.code) && !key_match {
                return decision;
            }
            self.held.insert(input.code.clone());
            let mut codes = vec![input.code.clone()];
            codes.extend(
                self.held
                    .iter()
                    .filter(|code| **code != input.code)
                    .cloned(),
            );
            codes.sort();
            priority = keys.contains(&key);
            if codes.len() == 2 {
                let pair = NormalizedBinding {
                    code: codes[0].clone(),
                    second_code: Some(codes[1].clone()),
                    modifiers: modifiers.clone(),
                };
                if keys.contains(&binding_key(&pair)) {
                    binding = pair;
                    priority = true;
                }
            }
        }
        let main = self.guest_name.is_none() && frame.is_main;
        if !priority && (main || !key_match) {
            return decision;
        }
        decision.prevent_default = true;
        if input.kind != DesktopInputType::KeyDown {
            return decision;
        }
        if scoped {
            if !input.is_auto_repeat {
                if let Some(second) = &binding.second_code {
                    self.consumed.insert(binding.code.clone(), "repeat");
                    self.consumed.insert(second.clone(), "repeat");
                }
                self.consumed.insert(input.code.clone(), "press");
            }
            // Electron can omit both keyups after interception; completed presses
            // cannot seed another chord.
            self.held.clear();
        }
        let mut embedding = frame;
        while self.guest_name.is_none()
            && !main
            && embedding
                .parent
                .as_ref()
                .is_some_and(|parent| !parent.is_main)
        {
            embedding = embedding.parent.as_deref().expect("checked");
        }
        let frame_name = if let Some(guest) = &self.guest_name {
            guest.clone()
        } else if main {
            String::new()
        } else {
            embedding.name.clone()
        };
        decision.emit = Some(DesktopShortcutInput {
            kind: if self.guest_name.is_some() {
                DesktopShortcutInputKind::Webview
            } else if main {
                DesktopShortcutInputKind::Keyboard
            } else {
                DesktopShortcutInputKind::Iframe
            },
            revision,
            command_id: None,
            frame_name: Some(frame_name),
            code: Some(binding.code),
            second_code: binding.second_code,
            repeat: Some(input.is_auto_repeat),
            control: Some(input.control),
            alt: Some(input.alt),
            shift: Some(input.shift),
            meta: Some(input.meta),
        });
        decision
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_client_shortcuts::units::u144a::ShortcutBinding;

    fn input(code: &str, kind: DesktopInputType) -> DesktopPhysicalInput {
        DesktopPhysicalInput {
            kind,
            key: code.strip_prefix("Key").unwrap_or(code).to_lowercase(),
            code: code.to_owned(),
            control: true,
            alt: false,
            shift: false,
            meta: false,
            is_auto_repeat: false,
            is_composing: false,
            alt_graph: false,
            default_prevented: false,
        }
    }

    #[test]
    fn accelerator_uses_native_meta_and_arrow_names() {
        let binding = NormalizedBinding {
            code: "ArrowUp".into(),
            second_code: None,
            modifiers: vec![PhysicalModifier::Meta],
        };
        assert_eq!(
            menu_accelerator(Some(&binding), ShortcutPlatform::Macos),
            Some("Command+Up".into())
        );
    }

    #[test]
    fn scoped_keydown_is_prevented_and_emits_main_keyboard_input() {
        let platform = ShortcutPlatform::Macos;
        let index = Arc::new(DesktopShortcutIndex::new(platform));
        let binding = ShortcutBinding {
            code: "KeyW".into(),
            second_code: None,
            modifiers: vec![dsh_client_shortcuts::units::u144a::ShortcutModifier::Control],
        };
        let definition = ShortcutDefinition {
            id: "page.close".into(),
            defaults: [("desktop:macos".to_owned(), binding)]
                .into_iter()
                .collect(),
            fixed: None,
        };
        index.set_definitions(vec![definition]);
        let snapshot = ShortcutConfigSnapshot {
            revision: "r1".into(),
            sequence: 1,
            document: ShortcutDocument::default(),
            status: ShortcutConfigStatus::Ready,
            error: None,
            using_defaults: true,
        };
        index.publish(&snapshot);
        let mut interceptor = DesktopInputInterceptor::new(index, platform, None);
        let frame = DesktopInputFrame {
            id: 1,
            name: String::new(),
            parent: None,
            is_main: true,
        };
        let decision = interceptor.before_input(
            &input("KeyW", DesktopInputType::KeyDown),
            Some(&frame),
            DesktopInputEnvironment {
                window_active: true,
                window_focused: true,
                window_enabled: true,
                guest_focused: false,
                overlay_revision: 0,
                overlay_blocked: false,
                editing_input: false,
            },
        );
        assert!(decision.prevent_default);
        assert_eq!(
            decision.emit.as_ref().map(|emit| emit.kind),
            Some(DesktopShortcutInputKind::Keyboard)
        );
    }
}
