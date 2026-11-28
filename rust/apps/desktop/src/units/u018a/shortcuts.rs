//! Platform-neutral shortcut document validation, normalization, and conflict rules.
//!
//! This is the behavioral substrate needed by the Desktop-owned keybinding persistence
//! seam. It intentionally has no UI or browser dependency.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use dsh_prelude::{
    anyhow::{Result, anyhow, bail},
    serde::{Deserialize, Serialize},
    serde_json::Value,
};

/// Operating system of the device receiving input.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "lowercase", crate = "dsh_prelude::serde")]
pub enum ShortcutDevicePlatform {
    Macos,
    Windows,
    Linux,
}

impl ShortcutDevicePlatform {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Macos => "macos",
            Self::Windows => "windows",
            Self::Linux => "linux",
        }
    }
}

/// Application shell selecting the default bindings.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "lowercase", crate = "dsh_prelude::serde")]
pub enum ShortcutRuntime {
    Desktop,
    Web,
}

impl ShortcutRuntime {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Desktop => "desktop",
            Self::Web => "web",
        }
    }
}

pub fn shortcut_profile(runtime: ShortcutRuntime, platform: ShortcutDevicePlatform) -> String {
    format!("{}:{}", runtime.as_str(), platform.as_str())
}

/// Logical primary expands to Meta on macOS and Control elsewhere.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "lowercase", crate = "dsh_prelude::serde")]
pub enum ShortcutModifier {
    Primary,
    Control,
    Alt,
    Shift,
    Meta,
}

/// One or two distinct physical keys held together, plus an exact set of modifiers.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", crate = "dsh_prelude::serde")]
pub struct ShortcutBinding {
    pub code: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub second_code: Option<String>,
    pub modifiers: Vec<ShortcutModifier>,
}

/// Canonical physical binding after logical-primary expansion and deterministic ordering.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NormalizedBinding {
    pub code: String,
    pub second_code: Option<String>,
    pub modifiers: Vec<ShortcutModifier>,
}

fn supported_code(code: &str) -> bool {
    if code.len() == 4 && code.starts_with("Key") && code.as_bytes()[3].is_ascii_uppercase() {
        return true;
    }
    if code.len() == 6 && code.starts_with("Digit") && code.as_bytes()[5].is_ascii_digit() {
        return true;
    }
    if let Some(number) = code.strip_prefix('F') {
        if !number.is_empty()
            && number.bytes().all(|byte| byte.is_ascii_digit())
            && let Ok(number) = number.parse::<u8>()
            && (1..=24).contains(&number)
        {
            return true;
        }
    }
    matches!(
        code,
        "Slash"
            | "Comma"
            | "Period"
            | "Backslash"
            | "Backquote"
            | "Minus"
            | "Equal"
            | "BracketLeft"
            | "BracketRight"
            | "Semicolon"
            | "Quote"
            | "Enter"
            | "Escape"
            | "Space"
            | "Tab"
            | "Backspace"
            | "Delete"
            | "ArrowUp"
            | "ArrowDown"
            | "ArrowLeft"
            | "ArrowRight"
    )
}

/// Expand logical modifiers, deduplicate, sort chord keys, and validate physical codes.
pub fn normalize_binding(
    binding: &ShortcutBinding,
    platform: ShortcutDevicePlatform,
) -> Result<NormalizedBinding> {
    let mut codes = vec![binding.code.clone()];
    if let Some(second) = &binding.second_code {
        codes.push(second.clone());
    }
    codes.sort();
    for code in &codes {
        if !supported_code(code) {
            bail!("Unsupported shortcut code: {code}");
        }
    }
    if codes.len() == 2 && codes[0] == codes[1] {
        bail!("Shortcut keys must be distinct");
    }
    let primary = if platform == ShortcutDevicePlatform::Macos {
        ShortcutModifier::Meta
    } else {
        ShortcutModifier::Control
    };
    let expanded: BTreeSet<&'static str> = binding
        .modifiers
        .iter()
        .map(|modifier| match modifier {
            ShortcutModifier::Primary => match primary {
                ShortcutModifier::Meta => "meta",
                _ => "control",
            },
            ShortcutModifier::Control => "control",
            ShortcutModifier::Alt => "alt",
            ShortcutModifier::Shift => "shift",
            ShortcutModifier::Meta => "meta",
        })
        .collect();
    let mut modifiers = Vec::new();
    for (name, value) in [
        ("control", ShortcutModifier::Control),
        ("alt", ShortcutModifier::Alt),
        ("shift", ShortcutModifier::Shift),
        ("meta", ShortcutModifier::Meta),
    ] {
        if expanded.contains(name) {
            modifiers.push(value);
        }
    }
    Ok(NormalizedBinding {
        code: codes[0].clone(),
        second_code: codes.get(1).cloned(),
        modifiers,
    })
}

/// Stable exact-match index used for both matching and conflict checks.
pub fn binding_key(binding: &NormalizedBinding) -> String {
    let mut codes = vec![binding.code.as_str()];
    if let Some(second) = &binding.second_code {
        codes.push(second.as_str());
        codes.sort();
    }
    binding
        .modifiers
        .iter()
        .map(|modifier| match modifier {
            ShortcutModifier::Control => "control",
            ShortcutModifier::Alt => "alt",
            ShortcutModifier::Shift => "shift",
            ShortcutModifier::Meta => "meta",
            ShortcutModifier::Primary => unreachable!("primary is expanded"),
        })
        .chain(codes)
        .collect::<Vec<_>>()
        .join("+")
}

/// Validate JSON binding fields before normalization; unknown fields are rejected to
/// prevent lossy rewrites.
pub fn parse_binding(value: &Value) -> Result<Option<ShortcutBinding>> {
    if value.is_null() {
        return Ok(None);
    }
    let object = value
        .as_object()
        .ok_or_else(|| anyhow!("Invalid shortcut binding"))?;
    if object
        .keys()
        .any(|key| key != "code" && key != "secondCode" && key != "modifiers")
    {
        bail!("Invalid shortcut binding");
    }
    let code = object
        .get("code")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("Invalid shortcut binding"))?;
    let modifiers = object
        .get("modifiers")
        .and_then(Value::as_array)
        .ok_or_else(|| anyhow!("Invalid shortcut binding"))?;
    let mut parsed_modifiers = Vec::new();
    for modifier in modifiers {
        parsed_modifiers.push(match modifier.as_str() {
            Some("primary") => ShortcutModifier::Primary,
            Some("control") => ShortcutModifier::Control,
            Some("alt") => ShortcutModifier::Alt,
            Some("shift") => ShortcutModifier::Shift,
            Some("meta") => ShortcutModifier::Meta,
            _ => bail!("Invalid shortcut binding"),
        });
    }
    let second_code = match object.get("secondCode") {
        None => None,
        Some(value) => Some(
            value
                .as_str()
                .ok_or_else(|| anyhow!("Invalid shortcut binding"))?
                .to_owned(),
        ),
    };
    let binding = ShortcutBinding {
        code: code.to_owned(),
        second_code,
        modifiers: parsed_modifiers,
    };
    normalize_binding(&binding, ShortcutDevicePlatform::Windows)?;
    Ok(Some(binding))
}

fn valid_shortcut_command_id(id: &str) -> bool {
    let mut segments = id.split('.');
    let Some(first) = segments.next() else {
        return false;
    };
    fn segment(segment: &str, first_lowercase: bool) -> bool {
        let mut chars = segment.chars();
        let Some(first) = chars.next() else {
            return false;
        };
        let valid_first = if first_lowercase {
            first.is_ascii_lowercase()
        } else {
            first.is_ascii_alphabetic()
        };
        valid_first && chars.all(|character| character.is_ascii_alphanumeric() || character == '-')
    }
    segment(first, true) && id.contains('.') && segments.all(|part| segment(part, false))
}

/// Validate one untrusted preference edit at the Desktop IPC boundary.
pub fn parse_shortcut_edit(value: &Value) -> Result<ShortcutEdit> {
    let object = value
        .as_object()
        .ok_or_else(|| anyhow!("Invalid shortcut edit"))?;
    if object.len() == 1 && object.get("type").and_then(Value::as_str) == Some("reset-all") {
        return Ok(ShortcutEdit::ResetAll);
    }
    let id = object
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| valid_shortcut_command_id(id))
        .ok_or_else(|| anyhow!("Invalid shortcut command"))?;
    match (object.get("type").and_then(Value::as_str), object.len()) {
        (Some("reset"), 2) if object.contains_key("id") => {
            Ok(ShortcutEdit::Reset { id: id.to_owned() })
        }
        (Some("set"), 3) if object.contains_key("id") && object.contains_key("binding") => {
            Ok(ShortcutEdit::Set {
                id: id.to_owned(),
                binding: parse_binding(&object["binding"])?,
            })
        }
        _ => bail!("Invalid shortcut edit"),
    }
}

/// Validate the trusted product's serializable command catalog at IPC ingress.
/// Duplicate IDs, unknown fields, malformed fixed reservations, reserved combinations,
/// and overlapping defaults are rejected before any registration becomes active.
pub fn parse_shortcut_definitions(value: &Value) -> Result<Vec<ShortcutDefinition>> {
    let entries = value
        .as_array()
        .ok_or_else(|| anyhow!("Invalid shortcut catalog"))?;
    let mut ids = HashSet::new();
    let mut definitions = Vec::with_capacity(entries.len());
    for entry in entries {
        let object = entry
            .as_object()
            .ok_or_else(|| anyhow!("Invalid shortcut definition"))?;
        if object
            .keys()
            .any(|key| key != "id" && key != "defaults" && key != "fixed")
        {
            bail!("Invalid shortcut definition");
        }
        let id = object
            .get("id")
            .and_then(Value::as_str)
            .filter(|id| valid_shortcut_command_id(id))
            .ok_or_else(|| anyhow!("Invalid shortcut definition"))?;
        if !ids.insert(id.to_owned()) {
            bail!("Invalid shortcut definition");
        }
        let defaults_object = object
            .get("defaults")
            .and_then(Value::as_object)
            .ok_or_else(|| anyhow!("Invalid shortcut definition"))?;
        let mut defaults = BTreeMap::new();
        for (profile, candidate) in defaults_object {
            if !matches!(
                profile.as_str(),
                "desktop:macos"
                    | "desktop:windows"
                    | "desktop:linux"
                    | "web:macos"
                    | "web:windows"
                    | "web:linux"
            ) {
                bail!("Invalid shortcut profile");
            }
            let Some(binding) = parse_binding(candidate)? else {
                bail!("Invalid shortcut default");
            };
            defaults.insert(profile.clone(), binding);
        }
        let fixed = if object.contains_key("fixed") {
            let values = object["fixed"]
                .as_array()
                .filter(|values| !values.is_empty())
                .ok_or_else(|| anyhow!("Invalid fixed shortcut definition"))?;
            if !defaults.is_empty() {
                bail!("Invalid fixed shortcut definition");
            }
            let mut bindings = Vec::with_capacity(values.len());
            for value in values {
                let Some(binding) = parse_binding(value)? else {
                    bail!("Invalid fixed shortcut binding");
                };
                bindings.push(binding);
            }
            Some(bindings)
        } else {
            None
        };
        definitions.push(ShortcutDefinition {
            id: id.to_owned(),
            defaults,
            fixed,
        });
    }
    for runtime in [ShortcutRuntime::Desktop, ShortcutRuntime::Web] {
        for platform in [
            ShortcutDevicePlatform::Macos,
            ShortcutDevicePlatform::Windows,
            ShortcutDevicePlatform::Linux,
        ] {
            let mut bindings: Vec<NormalizedBinding> = Vec::new();
            let profile = shortcut_profile(runtime, platform);
            for entry in &definitions {
                let Some(binding) = entry.defaults.get(&profile) else {
                    continue;
                };
                let normalized = normalize_binding(binding, platform)?;
                if bindings
                    .iter()
                    .any(|other| overlapping_bindings(other, &normalized))
                    || binding_issue(&normalized, runtime, platform).is_some()
                {
                    bail!("Conflicting or reserved shortcut default");
                }
                bindings.push(normalized);
            }
        }
    }
    Ok(definitions)
}

/// Overrides are platform-local; absent commands inherit defaults and null explicitly unbinds.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", crate = "dsh_prelude::serde")]
pub struct ShortcutDocument {
    pub schema_version: u8,
    pub profiles: BTreeMap<String, BTreeMap<String, Option<ShortcutBinding>>>,
}

impl Default for ShortcutDocument {
    fn default() -> Self {
        Self {
            schema_version: 1,
            profiles: BTreeMap::new(),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ShortcutDocumentParse {
    Accepted(ShortcutDocument),
    Invalid,
    Future,
}

fn valid_command_id(id: &str) -> bool {
    let mut parts = id.split('.');
    let first = parts.next().unwrap_or("");
    if first.is_empty()
        || !first.as_bytes()[0].is_ascii_lowercase()
        || !first
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    {
        return false;
    }
    let mut count = 1;
    for part in parts {
        count += 1;
        if part.is_empty()
            || !part.as_bytes()[0].is_ascii_alphabetic()
            || !part
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        {
            return false;
        }
    }
    count >= 2
}

fn valid_profile(profile: &str) -> bool {
    matches!(
        profile,
        "desktop:macos"
            | "desktop:windows"
            | "desktop:linux"
            | "web:macos"
            | "web:windows"
            | "web:linux"
    )
}

/// Decode the complete document while preserving dormant command overrides.
pub fn parse_shortcut_document(raw: Option<&str>) -> ShortcutDocumentParse {
    let Some(raw) = raw else {
        return ShortcutDocumentParse::Accepted(ShortcutDocument::default());
    };
    let Ok(value) = dsh_prelude::serde_json::from_str::<Value>(raw) else {
        return ShortcutDocumentParse::Invalid;
    };
    let Some(object) = value.as_object() else {
        return ShortcutDocumentParse::Invalid;
    };
    let version = object.get("schemaVersion").and_then(Value::as_u64);
    if version.is_some_and(|version| version > 2) {
        return ShortcutDocumentParse::Future;
    }
    if !matches!(version, Some(1 | 2))
        || object
            .keys()
            .any(|key| key != "schemaVersion" && key != "profiles")
    {
        return ShortcutDocumentParse::Invalid;
    }
    let Some(profiles_value) = object.get("profiles").and_then(Value::as_object) else {
        return ShortcutDocumentParse::Invalid;
    };
    let mut profiles = BTreeMap::new();
    for (profile, overrides_value) in profiles_value {
        if !valid_profile(profile) {
            return ShortcutDocumentParse::Invalid;
        }
        let Some(overrides_value) = overrides_value.as_object() else {
            return ShortcutDocumentParse::Invalid;
        };
        let mut overrides = BTreeMap::new();
        for (id, binding) in overrides_value {
            if !valid_command_id(id) {
                return ShortcutDocumentParse::Invalid;
            }
            let Ok(parsed) = parse_binding(binding) else {
                return ShortcutDocumentParse::Invalid;
            };
            if version == Some(1)
                && parsed
                    .as_ref()
                    .is_some_and(|binding| binding.second_code.is_some())
            {
                return ShortcutDocumentParse::Invalid;
            }
            overrides.insert(id.clone(), parsed);
        }
        profiles.insert(profile.clone(), overrides);
    }
    ShortcutDocumentParse::Accepted(ShortcutDocument {
        schema_version: version.expect("validated version") as u8,
        profiles,
    })
}

/// Validation failures select localized copy in the UI.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case", crate = "dsh_prelude::serde")]
pub enum BindingIssue {
    Reserved,
    UnsupportedBrowser,
    ModifierRequired,
    UnsupportedKey,
}

fn has_modifier(binding: &NormalizedBinding, modifier: ShortcutModifier) -> bool {
    binding.modifiers.contains(&modifier)
}

fn shortcut_key_name(code: &str) -> Option<&'static str> {
    Some(match code {
        "Slash" => "/",
        "Comma" => ",",
        "Period" => ".",
        "Backslash" => "\\",
        "Backquote" => "`",
        "Minus" => "-",
        "Equal" => "=",
        "BracketLeft" => "[",
        "BracketRight" => "]",
        "Semicolon" => ";",
        "Quote" => "'",
        "Enter" => "Enter",
        "Escape" => "Esc",
        "Space" => "Space",
        "Tab" => "Tab",
        "Backspace" => "Backspace",
        "Delete" => "Delete",
        "ArrowUp" => "↑",
        "ArrowDown" => "↓",
        "ArrowLeft" => "←",
        "ArrowRight" => "→",
        _ => return None,
    })
}

fn shortcut_code_label(code: &str) -> String {
    shortcut_key_name(code)
        .map(str::to_owned)
        .unwrap_or_else(|| {
            code.strip_prefix("Key")
                .or_else(|| code.strip_prefix("Digit"))
                .unwrap_or(code)
                .to_owned()
        })
}

/// Visible keycaps and ARIA text for one normalized binding. Windows separates
/// modifiers with literal plus signs; two-key chords omit ARIA because the platform
/// attribute supports only one non-modifier key.
pub fn present_binding(
    binding: Option<&NormalizedBinding>,
    platform: ShortcutDevicePlatform,
) -> (Vec<String>, Option<String>) {
    let Some(binding) = binding else {
        return (Vec::new(), None);
    };
    let key = shortcut_code_label(&binding.code);
    let mut visible = Vec::new();
    let mut aria_parts = Vec::new();
    for modifier in &binding.modifiers {
        let (macos, other, aria) = match modifier {
            ShortcutModifier::Control => ("⌃", "Ctrl", "Control"),
            ShortcutModifier::Alt => ("⌥", "Alt", "Alt"),
            ShortcutModifier::Shift => ("⇧", "Shift", "Shift"),
            ShortcutModifier::Meta => ("⌘", "Meta", "Meta"),
            ShortcutModifier::Primary => unreachable!("normalized bindings expand primary"),
        };
        visible.push(if platform == ShortcutDevicePlatform::Macos {
            macos.to_owned()
        } else {
            other.to_owned()
        });
        aria_parts.push(aria.to_owned());
    }
    visible.push(key.clone());
    if platform == ShortcutDevicePlatform::Windows {
        visible = visible
            .into_iter()
            .enumerate()
            .flat_map(|(index, label)| {
                if index == 0 {
                    vec![label]
                } else {
                    vec!["+".to_owned(), label]
                }
            })
            .collect();
    }
    if let Some(second) = &binding.second_code {
        visible.push(shortcut_code_label(second));
    }
    let aria = if binding.second_code.is_some() {
        None
    } else {
        let aria_key = if binding.code == "Space" || binding.code == "Escape" {
            binding.code.clone()
        } else if binding.code.starts_with("Arrow") {
            binding.code.clone()
        } else {
            key
        };
        aria_parts.push(aria_key);
        Some(aria_parts.join("+"))
    };
    (visible, aria)
}

/// Check Web combinations admitted by the oracle.
pub fn is_web_binding_allowed(
    binding: &NormalizedBinding,
    platform: ShortcutDevicePlatform,
) -> bool {
    if binding.second_code.is_some() {
        return false;
    }
    if platform == ShortcutDevicePlatform::Windows || platform == ShortcutDevicePlatform::Macos {
        if binding.modifiers.len() >= 3 {
            return true;
        }
        let primary = if platform == ShortcutDevicePlatform::Macos {
            ShortcutModifier::Meta
        } else {
            ShortcutModifier::Control
        };
        if binding.modifiers.len() == 1
            && ((matches!(binding.code.as_str(), "Comma" | "Backslash")
                && binding.modifiers[0] == primary)
                || (binding.code == "Backquote"
                    && binding.modifiers[0] == ShortcutModifier::Control))
        {
            return true;
        }
        if binding.modifiers.len() == 2
            && binding.modifiers.contains(&primary)
            && (binding.modifiers.contains(&ShortcutModifier::Alt)
                || binding.modifiers.contains(&ShortcutModifier::Shift))
        {
            return true;
        }
    }
    let candidates = [
        ("Slash", vec![ShortcutModifier::Primary]),
        (
            "Comma",
            vec![ShortcutModifier::Primary, ShortcutModifier::Shift],
        ),
        (
            "Period",
            vec![ShortcutModifier::Primary, ShortcutModifier::Shift],
        ),
    ];
    candidates.iter().any(|(code, modifiers)| {
        let candidate = ShortcutBinding {
            code: (*code).into(),
            second_code: None,
            modifiers: modifiers.clone(),
        };
        normalize_binding(&candidate, platform)
            .map(|normalized| binding_key(&normalized) == binding_key(binding))
            .unwrap_or(false)
    })
}

/// Check system, editor, and browser reservations using expanded physical modifiers.
pub fn binding_issue(
    binding: &NormalizedBinding,
    runtime: ShortcutRuntime,
    platform: ShortcutDevicePlatform,
) -> Option<BindingIssue> {
    if runtime == ShortcutRuntime::Desktop
        && matches!(
            platform,
            ShortcutDevicePlatform::Windows | ShortcutDevicePlatform::Macos
        )
    {
        return None;
    }
    if binding.second_code.is_some() {
        return Some(BindingIssue::UnsupportedKey);
    }
    if binding.modifiers.is_empty()
        || binding
            .modifiers
            .iter()
            .all(|modifier| *modifier == ShortcutModifier::Shift)
    {
        return Some(BindingIssue::ModifierRequired);
    }
    if matches!(
        platform,
        ShortcutDevicePlatform::Windows | ShortcutDevicePlatform::Macos
    ) && binding.modifiers.len() >= 3
    {
        return None;
    }
    if runtime == ShortcutRuntime::Web
        && matches!(
            platform,
            ShortcutDevicePlatform::Windows | ShortcutDevicePlatform::Macos
        )
        && is_web_binding_allowed(binding, platform)
    {
        return None;
    }
    let primary_modifier = if platform == ShortcutDevicePlatform::Macos {
        ShortcutModifier::Meta
    } else {
        ShortcutModifier::Control
    };
    let primary = has_modifier(binding, primary_modifier);
    let reserved = matches!(
        binding.code.as_str(),
        "Escape"
            | "Tab"
            | "Space"
            | "Backspace"
            | "Delete"
            | "ArrowUp"
            | "ArrowDown"
            | "ArrowLeft"
            | "ArrowRight"
    ) || (binding.code == "Enter" && !has_modifier(binding, ShortcutModifier::Alt))
        || (primary
            && matches!(
                binding.code.as_str(),
                "KeyC" | "KeyV" | "KeyX" | "KeyZ" | "KeyY" | "KeyQ" | "KeyH"
            ))
        || (primary && binding.code == "KeyA" && !has_modifier(binding, ShortcutModifier::Shift))
        || (platform != ShortcutDevicePlatform::Macos
            && (has_modifier(binding, ShortcutModifier::Meta)
                || (has_modifier(binding, ShortcutModifier::Alt)
                    && matches!(binding.code.as_str(), "F4" | "F2"))))
        || (platform == ShortcutDevicePlatform::Macos
            && has_modifier(binding, ShortcutModifier::Control)
            && has_modifier(binding, ShortcutModifier::Meta))
        || (platform == ShortcutDevicePlatform::Macos
            && has_modifier(binding, ShortcutModifier::Alt)
            && !primary);
    if reserved {
        return Some(BindingIssue::Reserved);
    }
    if runtime == ShortcutRuntime::Web && !is_web_binding_allowed(binding, platform) {
        return Some(BindingIssue::UnsupportedBrowser);
    }
    None
}

/// Serializable command definitions accepted from the trusted product frame.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ShortcutDefinition {
    pub id: String,
    pub defaults: BTreeMap<String, ShortcutBinding>,
    pub fixed: Option<Vec<ShortcutBinding>>,
}

/// A conflicting row keeps its requested binding visible but cannot execute it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EffectiveShortcut {
    pub id: String,
    pub binding: Option<NormalizedBinding>,
    pub modified: bool,
    pub conflicts: Vec<String>,
    pub issue: Option<BindingIssue>,
}

/// Detect identical combinations or a single key contained in a two-key chord.
pub fn overlapping_bindings(left: &NormalizedBinding, right: &NormalizedBinding) -> bool {
    if left.modifiers != right.modifiers {
        return false;
    }
    if left.second_code.is_some() && right.second_code.is_some() {
        return binding_key(left) == binding_key(right);
    }
    [&left.code, left.second_code.as_ref().unwrap_or(&left.code)]
        .into_iter()
        .any(|code| {
            code == &right.code
                || right
                    .second_code
                    .as_ref()
                    .is_some_and(|second| code == second)
        })
}

/// Resolve overrides and conflicts independently of registration order.
pub fn effective_shortcuts(
    definitions: &[ShortcutDefinition],
    document: &ShortcutDocument,
    runtime: ShortcutRuntime,
    platform: ShortcutDevicePlatform,
) -> Vec<EffectiveShortcut> {
    let profile = shortcut_profile(runtime, platform);
    let empty = BTreeMap::new();
    let overrides = document.profiles.get(&profile).unwrap_or(&empty);
    let fixed: Vec<(String, NormalizedBinding)> = definitions
        .iter()
        .flat_map(|row| {
            row.fixed
                .iter()
                .flat_map(|bindings| bindings.iter())
                .filter_map(|binding| {
                    normalize_binding(binding, platform)
                        .ok()
                        .map(|binding| (row.id.clone(), binding))
                })
                .collect::<Vec<_>>()
        })
        .collect();
    let mut rows = Vec::new();
    for definition in definitions.iter().filter(|row| row.fixed.is_none()) {
        let modified = overrides.contains_key(&definition.id);
        let candidate = if modified {
            overrides.get(&definition.id).cloned().flatten()
        } else {
            definition.defaults.get(&profile).cloned()
        };
        let binding = candidate
            .as_ref()
            .map(|binding| normalize_binding(binding, platform))
            .transpose()
            .ok()
            .flatten();
        rows.push(EffectiveShortcut {
            id: definition.id.clone(),
            issue: binding
                .as_ref()
                .and_then(|binding| binding_issue(binding, runtime, platform)),
            binding,
            modified,
            conflicts: Vec::new(),
        });
    }
    let base = rows.clone();
    for row in &mut rows {
        let Some(binding) = &row.binding else {
            continue;
        };
        let mut conflicts = BTreeSet::new();
        for other in &base {
            if other.id != row.id
                && other.binding.is_some()
                && other.issue.is_none()
                && overlapping_bindings(other.binding.as_ref().expect("checked"), binding)
                && (!row.modified || other.modified)
            {
                conflicts.insert(other.id.clone());
            }
        }
        for (id, fixed_binding) in &fixed {
            if overlapping_bindings(fixed_binding, binding) {
                conflicts.insert(id.clone());
            }
        }
        row.conflicts = conflicts.into_iter().collect();
    }
    rows
}

/// One revision-checked preference edit, limited to the current runtime and platform.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ShortcutEdit {
    Set {
        id: String,
        binding: Option<ShortcutBinding>,
    },
    Reset {
        id: String,
    },
    ResetAll,
}

/// Apply an edit without modifying other profiles or dormant overrides.
pub fn edit_shortcut_document(
    document: &ShortcutDocument,
    edit: &ShortcutEdit,
    runtime: ShortcutRuntime,
    platform: ShortcutDevicePlatform,
) -> ShortcutDocument {
    let schema_version = if runtime == ShortcutRuntime::Desktop
        && matches!(
            platform,
            ShortcutDevicePlatform::Macos | ShortcutDevicePlatform::Windows
        ) {
        2
    } else {
        document.schema_version
    };
    let profile = shortcut_profile(runtime, platform);
    let mut overrides = document.profiles.get(&profile).cloned().unwrap_or_default();
    match edit {
        ShortcutEdit::Set { id, binding } => {
            overrides.insert(id.clone(), binding.clone());
        }
        ShortcutEdit::Reset { id } => {
            overrides.remove(id);
        }
        ShortcutEdit::ResetAll => overrides.clear(),
    }
    let mut profiles = document.profiles.clone();
    profiles.insert(profile, overrides);
    ShortcutDocument {
        schema_version,
        profiles,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    fn binding(code: &str, modifiers: &[ShortcutModifier]) -> ShortcutBinding {
        ShortcutBinding {
            code: code.into(),
            second_code: None,
            modifiers: modifiers.to_vec(),
        }
    }

    #[test]
    fn catalog_validation_rejects_overlap_and_malformed_fixed_reservations() {
        let overlapping = json!([
            {"id":"test.one","defaults":{"desktop:windows":{"code":"KeyA","modifiers":["primary"]}}},
            {"id":"test.two","defaults":{"desktop:windows":{"code":"KeyA","secondCode":"KeyB","modifiers":["control"]}}}
        ]);
        assert!(parse_shortcut_definitions(&overlapping).is_err());
        for fixed in [
            json!([]),
            json!(null),
            json!([null]),
            json!([{"code":"MetaLeft","modifiers":[]}]),
            json!([{"code":"Escape","modifiers":[],"extra":true}]),
        ] {
            let catalog = json!([{"id":"test.one","defaults":{},"fixed":fixed}]);
            assert!(parse_shortcut_definitions(&catalog).is_err());
        }
        let valid =
            json!([{"id":"menu.dismiss","defaults":{},"fixed":[{"code":"Escape","modifiers":[]}]}]);
        assert_eq!(parse_shortcut_definitions(&valid).unwrap().len(), 1);
        assert_eq!(
            parse_shortcut_edit(&json!({"type":"reset-all"})).unwrap(),
            ShortcutEdit::ResetAll
        );
        assert!(parse_shortcut_edit(&json!({"type":"reset","id":"bad"})).is_err());
    }

    #[test]
    fn presentation_matches_keycap_and_aria_rules() {
        let chord = normalize_binding(
            &ShortcutBinding {
                code: "KeyB".into(),
                second_code: Some("KeyA".into()),
                modifiers: Vec::new(),
            },
            ShortcutDevicePlatform::Macos,
        )
        .unwrap();
        assert_eq!(binding_key(&chord), "KeyA+KeyB");
        assert_eq!(
            present_binding(Some(&chord), ShortcutDevicePlatform::Macos),
            (vec!["A".to_owned(), "B".to_owned()], None)
        );
        let single = normalize_binding(
            &ShortcutBinding {
                code: "Space".into(),
                second_code: None,
                modifiers: vec![ShortcutModifier::Control, ShortcutModifier::Shift],
            },
            ShortcutDevicePlatform::Windows,
        )
        .unwrap();
        assert_eq!(
            present_binding(Some(&single), ShortcutDevicePlatform::Windows),
            (
                vec![
                    "Ctrl".to_owned(),
                    "+".to_owned(),
                    "Shift".to_owned(),
                    "+".to_owned(),
                    "Space".to_owned()
                ],
                Some("Control+Shift+Space".to_owned())
            )
        );
    }

    #[test]
    fn missing_documents_default_and_future_versions_are_classified() {
        assert_eq!(
            parse_shortcut_document(None),
            ShortcutDocumentParse::Accepted(ShortcutDocument::default())
        );
        assert_eq!(
            parse_shortcut_document(Some("{\"schemaVersion\":7,\"profiles\":{}}")),
            ShortcutDocumentParse::Future
        );
    }

    #[test]
    fn desktop_windows_edit_upgrades_schema_and_records_null_override() {
        let edit = ShortcutEdit::Set {
            id: "test.toggle".into(),
            binding: None,
        };
        let document = edit_shortcut_document(
            &ShortcutDocument::default(),
            &edit,
            ShortcutRuntime::Desktop,
            ShortcutDevicePlatform::Windows,
        );
        assert_eq!(document.schema_version, 2);
        assert_eq!(document.profiles["desktop:windows"]["test.toggle"], None);
    }

    #[test]
    fn normalization_expands_primary_and_sorts_modifiers() {
        let normalized = normalize_binding(
            &binding(
                "KeyB",
                &[ShortcutModifier::Primary, ShortcutModifier::Shift],
            ),
            ShortcutDevicePlatform::Windows,
        )
        .unwrap();
        assert_eq!(
            normalized.modifiers,
            vec![ShortcutModifier::Control, ShortcutModifier::Shift]
        );
    }
}
