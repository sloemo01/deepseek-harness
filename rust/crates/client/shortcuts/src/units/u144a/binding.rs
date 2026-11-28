//! Physical-key protocol shared by native commands and desktop adapters.

use std::fmt;

use dsh_ui_prelude::serde::{Deserialize, Serialize};

/// Stable command identity owned by the registering feature.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ShortcutCommandId(pub String);

impl fmt::Display for ShortcutCommandId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<&str> for ShortcutCommandId {
    fn from(value: &str) -> Self {
        Self(value.to_owned())
    }
}

/// Operating system of the device receiving input.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ShortcutPlatform {
    Macos,
    Windows,
    Linux,
}

impl ShortcutPlatform {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Macos => "macos",
            Self::Windows => "windows",
            Self::Linux => "linux",
        }
    }

    pub const fn current() -> Self {
        if cfg!(target_os = "macos") {
            Self::Macos
        } else if cfg!(target_os = "windows") {
            Self::Windows
        } else {
            Self::Linux
        }
    }
}

/// Application shell selecting the default bindings.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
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

/// Runtime and operating system selecting one explicit default and preference profile.
pub fn shortcut_profile(runtime: ShortcutRuntime, platform: ShortcutPlatform) -> String {
    format!("{}:{}", runtime.as_str(), platform.as_str())
}

/// Logical primary expands to Meta on macOS and Control elsewhere.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ShortcutModifier {
    Primary,
    Control,
    Alt,
    Shift,
    Meta,
}

/// One or two distinct physical keys held together, plus an exact set of modifiers.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShortcutBinding {
    pub code: String,
    #[serde(rename = "secondCode", skip_serializing_if = "Option::is_none")]
    pub second_code: Option<String>,
    pub modifiers: Vec<ShortcutModifier>,
}

/// Normalized modifier order is also the keycap order.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct NormalizedBinding {
    pub code: String,
    #[serde(rename = "secondCode", skip_serializing_if = "Option::is_none")]
    pub second_code: Option<String>,
    pub modifiers: Vec<PhysicalModifier>,
}

/// Expanded physical modifiers in canonical order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PhysicalModifier {
    Control,
    Alt,
    Shift,
    Meta,
}

impl PhysicalModifier {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Control => "control",
            Self::Alt => "alt",
            Self::Shift => "shift",
            Self::Meta => "meta",
        }
    }
}

const MODIFIER_ORDER: [PhysicalModifier; 4] = [
    PhysicalModifier::Control,
    PhysicalModifier::Alt,
    PhysicalModifier::Shift,
    PhysicalModifier::Meta,
];

/// Display names for non-alphanumeric physical `KeyboardEvent.code` values.
pub fn key_name(code: &str) -> Option<&'static str> {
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

fn supported_code(code: &str) -> bool {
    if key_name(code).is_some() {
        return true;
    }
    if let Some(letter) = code.strip_prefix("Key") {
        return letter.len() == 1 && letter.as_bytes()[0].is_ascii_uppercase();
    }
    if let Some(digit) = code.strip_prefix("Digit") {
        return digit.len() == 1 && digit.as_bytes()[0].is_ascii_digit();
    }
    if let Some(number) = code.strip_prefix('F') {
        return number.parse::<u32>().is_ok_and(|n| (1..=24).contains(&n));
    }
    false
}

fn key_label(code: &str) -> String {
    key_name(code).map(str::to_owned).unwrap_or_else(|| {
        code.strip_prefix("Key")
            .or_else(|| code.strip_prefix("Digit"))
            .unwrap_or(code)
            .to_owned()
    })
}

/// Expand logical modifiers, deduplicate, and validate physical codes.
pub fn normalize_binding(
    binding: &ShortcutBinding,
    platform: ShortcutPlatform,
) -> Result<NormalizedBinding, String> {
    let mut codes = vec![binding.code.clone()];
    if let Some(second) = &binding.second_code {
        codes.push(second.clone());
    }
    codes.sort();
    for code in &codes {
        if !supported_code(code) {
            return Err(format!("Unsupported shortcut code: {code}"));
        }
    }
    if codes.len() == 2 && codes[0] == codes[1] {
        return Err("Shortcut keys must be distinct".to_owned());
    }
    let mut modifiers = Vec::new();
    for modifier in &binding.modifiers {
        let physical = match modifier {
            ShortcutModifier::Primary => {
                if platform == ShortcutPlatform::Macos {
                    PhysicalModifier::Meta
                } else {
                    PhysicalModifier::Control
                }
            }
            ShortcutModifier::Control => PhysicalModifier::Control,
            ShortcutModifier::Alt => PhysicalModifier::Alt,
            ShortcutModifier::Shift => PhysicalModifier::Shift,
            ShortcutModifier::Meta => PhysicalModifier::Meta,
        };
        if !modifiers.contains(&physical) {
            modifiers.push(physical);
        }
    }
    let modifiers = MODIFIER_ORDER
        .into_iter()
        .filter(|candidate| modifiers.contains(candidate))
        .collect();
    Ok(NormalizedBinding {
        code: codes[0].clone(),
        second_code: codes.get(1).cloned(),
        modifiers,
    })
}

/// Produce an exact-match index from a normalized binding.
pub fn binding_key(binding: &NormalizedBinding) -> String {
    let mut codes = vec![binding.code.as_str()];
    if let Some(second) = &binding.second_code {
        codes.push(second.as_str());
    }
    codes.sort_unstable();
    binding
        .modifiers
        .iter()
        .map(|modifier| modifier.as_str().to_owned())
        .chain(codes.into_iter().map(str::to_owned))
        .collect::<Vec<_>>()
        .join("+")
}

/// Visible keycap presentation and optional one-key ARIA shortcut text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PresentedBinding {
    pub keys: Vec<String>,
    pub aria: Option<String>,
}

/// Format keycaps and ARIA; Windows separates modifiers with plus signs,
/// while chord keys remain adjacent.
pub fn present_binding(
    binding: Option<&NormalizedBinding>,
    platform: ShortcutPlatform,
) -> PresentedBinding {
    let Some(binding) = binding else {
        return PresentedBinding {
            keys: Vec::new(),
            aria: None,
        };
    };
    let key = key_label(&binding.code);
    let mut keys: Vec<String> = binding
        .modifiers
        .iter()
        .map(|modifier| match (platform, modifier) {
            (ShortcutPlatform::Macos, PhysicalModifier::Control) => "⌃",
            (ShortcutPlatform::Macos, PhysicalModifier::Alt) => "⌥",
            (ShortcutPlatform::Macos, PhysicalModifier::Shift) => "⇧",
            (ShortcutPlatform::Macos, PhysicalModifier::Meta) => "⌘",
            (_, PhysicalModifier::Control) => "Ctrl",
            (_, PhysicalModifier::Alt) => "Alt",
            (_, PhysicalModifier::Shift) => "Shift",
            (_, PhysicalModifier::Meta) => "Meta",
        })
        .map(str::to_owned)
        .collect();
    keys.push(key.clone());
    if platform == ShortcutPlatform::Windows {
        let mut separated = Vec::new();
        for (index, label) in keys.into_iter().enumerate() {
            if index > 0 {
                separated.push("+".to_owned());
            }
            separated.push(label);
        }
        keys = separated;
    }
    if let Some(second) = &binding.second_code {
        keys.push(key_label(second));
    }
    let aria = if binding.second_code.is_some() {
        None
    } else {
        let aria_key = if binding.code == "Space" {
            "Space".to_owned()
        } else if binding.code == "Escape" {
            "Escape".to_owned()
        } else if binding.code.starts_with("Arrow") {
            binding.code.clone()
        } else {
            key
        };
        Some(
            binding
                .modifiers
                .iter()
                .map(|modifier| match modifier {
                    PhysicalModifier::Control => "Control",
                    PhysicalModifier::Alt => "Alt",
                    PhysicalModifier::Shift => "Shift",
                    PhysicalModifier::Meta => "Meta",
                })
                .chain([aria_key.as_str()])
                .collect::<Vec<_>>()
                .join("+"),
        )
    };
    PresentedBinding { keys, aria }
}

/// Check Web combinations. Windows and macOS also admit any three or four modifiers;
/// Linux retains the limited set.
pub fn is_web_binding_allowed(binding: &NormalizedBinding, platform: ShortcutPlatform) -> bool {
    if binding.second_code.is_some() {
        return false;
    }
    if matches!(
        platform,
        ShortcutPlatform::Windows | ShortcutPlatform::Macos
    ) {
        if binding.modifiers.len() >= 3 {
            return true;
        }
        let primary = if platform == ShortcutPlatform::Macos {
            PhysicalModifier::Meta
        } else {
            PhysicalModifier::Control
        };
        if binding.modifiers.len() == 1
            && ((["Comma", "Backslash"].contains(&binding.code.as_str())
                && binding.modifiers[0] == primary)
                || (binding.code == "Backquote"
                    && binding.modifiers[0] == PhysicalModifier::Control))
        {
            return true;
        }
        if binding.modifiers.len() == 2
            && binding.modifiers.contains(&primary)
            && (binding.modifiers.contains(&PhysicalModifier::Alt)
                || binding.modifiers.contains(&PhysicalModifier::Shift))
        {
            return true;
        }
    }
    [
        ShortcutBinding {
            code: "Slash".into(),
            second_code: None,
            modifiers: vec![ShortcutModifier::Primary],
        },
        ShortcutBinding {
            code: "Comma".into(),
            second_code: None,
            modifiers: vec![ShortcutModifier::Primary, ShortcutModifier::Shift],
        },
        ShortcutBinding {
            code: "Period".into(),
            second_code: None,
            modifiers: vec![ShortcutModifier::Primary, ShortcutModifier::Shift],
        },
    ]
    .iter()
    .filter_map(|candidate| normalize_binding(candidate, platform).ok())
    .any(|candidate| binding_key(binding) == binding_key(&candidate))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalization_sorts_chords_and_expands_primary() {
        let binding = ShortcutBinding {
            code: "KeyB".into(),
            second_code: Some("KeyA".into()),
            modifiers: vec![ShortcutModifier::Primary, ShortcutModifier::Shift],
        };
        let normalized = normalize_binding(&binding, ShortcutPlatform::Macos).unwrap();
        assert_eq!(normalized.code, "KeyA");
        assert_eq!(normalized.second_code.as_deref(), Some("KeyB"));
        assert_eq!(
            normalized.modifiers,
            [PhysicalModifier::Shift, PhysicalModifier::Meta]
        );
    }

    #[test]
    fn windows_presentation_uses_plus_separators() {
        let normalized = NormalizedBinding {
            code: "Slash".into(),
            second_code: None,
            modifiers: vec![PhysicalModifier::Control, PhysicalModifier::Shift],
        };
        assert_eq!(
            present_binding(Some(&normalized), ShortcutPlatform::Windows).keys,
            ["Ctrl", "+", "Shift", "+", "/"]
        );
    }
}
