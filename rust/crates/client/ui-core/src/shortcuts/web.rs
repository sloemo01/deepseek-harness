//! Physical-key shortcut data and browser reservation rules.

/// Operating system of the device receiving input.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum ShortcutPlatform {
    MacOs,
    Windows,
    Linux,
}

/// Application shell receiving input.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum ShortcutRuntime {
    Desktop,
    Web,
}

/// Logical or expanded physical modifiers.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum ShortcutModifier {
    Primary,
    Control,
    Alt,
    Shift,
    Meta,
}

/// Declared binding before logical-primary expansion.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ShortcutBinding {
    pub code: String,
    pub second_code: Option<String>,
    pub modifiers: Vec<ShortcutModifier>,
}

/// Canonical exact-match binding.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NormalizedBinding {
    pub code: String,
    pub second_code: Option<String>,
    pub modifiers: Vec<ShortcutModifier>,
}

/// Rejection reason for one candidate binding.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum BindingIssue {
    Reserved,
    UnsupportedBrowser,
    ModifierRequired,
    UnsupportedKey,
}

fn supported_code(code: &str) -> bool {
    if code.len() == 4 && code.starts_with("Key") {
        return code.as_bytes()[3].is_ascii_uppercase();
    }
    if code.len() == 6 && code.starts_with("Digit") {
        return code.as_bytes()[5].is_ascii_digit();
    }
    if let Some(number) = code.strip_prefix('F') {
        if let Ok(number) = number.parse::<u8>() {
            return (1..=24).contains(&number);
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

/// Expand logical modifiers, deduplicate them in canonical order, sort chord
/// keys, and validate physical codes.
pub fn normalize_binding(
    binding: &ShortcutBinding,
    platform: ShortcutPlatform,
) -> Result<NormalizedBinding, BindingIssue> {
    if !supported_code(&binding.code)
        || binding
            .second_code
            .as_deref()
            .is_some_and(|code| !supported_code(code))
    {
        return Err(BindingIssue::UnsupportedKey);
    }
    if binding.second_code.as_deref() == Some(binding.code.as_str()) {
        return Err(BindingIssue::UnsupportedKey);
    }
    let mut modifiers = binding
        .modifiers
        .iter()
        .map(|modifier| match modifier {
            ShortcutModifier::Primary if platform == ShortcutPlatform::MacOs => {
                ShortcutModifier::Meta
            }
            ShortcutModifier::Primary => ShortcutModifier::Control,
            modifier => *modifier,
        })
        .collect::<Vec<_>>();
    modifiers.sort_unstable();
    modifiers.dedup();
    let (code, second_code) = if let Some(second) = binding.second_code.clone() {
        if second < binding.code {
            (second, Some(binding.code.clone()))
        } else {
            (binding.code.clone(), Some(second))
        }
    } else {
        (binding.code.clone(), None)
    };
    Ok(NormalizedBinding {
        code,
        second_code,
        modifiers,
    })
}

/// Exact-match index used for matching and conflict checks.
pub fn binding_key(binding: &NormalizedBinding) -> String {
    let mut parts = binding
        .modifiers
        .iter()
        .map(|modifier| match modifier {
            ShortcutModifier::Control => "control",
            ShortcutModifier::Alt => "alt",
            ShortcutModifier::Shift => "shift",
            ShortcutModifier::Meta => "meta",
            ShortcutModifier::Primary => "primary",
        })
        .map(str::to_owned)
        .collect::<Vec<_>>();
    parts.push(binding.code.clone());
    if let Some(second) = &binding.second_code {
        parts.push(second.clone());
    }
    parts.join("+")
}

fn normalized_is(
    binding: &NormalizedBinding,
    platform: ShortcutPlatform,
    code: &str,
    modifiers: &[ShortcutModifier],
) -> bool {
    let candidate = ShortcutBinding {
        code: code.to_owned(),
        second_code: None,
        modifiers: modifiers.to_vec(),
    };
    normalize_binding(&candidate, platform)
        .is_ok_and(|candidate| binding_key(&candidate) == binding_key(binding))
}

/// Check combinations browsers can deliver to applications on this platform.
pub fn is_web_binding_allowed(binding: &NormalizedBinding, platform: ShortcutPlatform) -> bool {
    if binding.second_code.is_some() {
        return false;
    }
    if matches!(
        platform,
        ShortcutPlatform::Windows | ShortcutPlatform::MacOs
    ) {
        if binding.modifiers.len() >= 3 {
            return true;
        }
        let primary = if platform == ShortcutPlatform::MacOs {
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
    normalized_is(binding, platform, "Slash", &[ShortcutModifier::Primary])
        || normalized_is(
            binding,
            platform,
            "Comma",
            &[ShortcutModifier::Primary, ShortcutModifier::Shift],
        )
        || normalized_is(
            binding,
            platform,
            "Period",
            &[ShortcutModifier::Primary, ShortcutModifier::Shift],
        )
}

/// Check system, editor, and browser reservations using expanded physical modifiers.
pub fn binding_issue(
    binding: &NormalizedBinding,
    runtime: ShortcutRuntime,
    platform: ShortcutPlatform,
) -> Option<BindingIssue> {
    if runtime == ShortcutRuntime::Desktop
        && matches!(
            platform,
            ShortcutPlatform::Windows | ShortcutPlatform::MacOs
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
        ShortcutPlatform::Windows | ShortcutPlatform::MacOs
    ) && binding.modifiers.len() >= 3
    {
        return None;
    }
    if runtime == ShortcutRuntime::Web
        && matches!(
            platform,
            ShortcutPlatform::Windows | ShortcutPlatform::MacOs
        )
        && is_web_binding_allowed(binding, platform)
    {
        return None;
    }
    let primary = binding
        .modifiers
        .contains(&if platform == ShortcutPlatform::MacOs {
            ShortcutModifier::Meta
        } else {
            ShortcutModifier::Control
        });
    let reserved_key = matches!(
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
    ) || (binding.code == "Enter"
        && !binding.modifiers.contains(&ShortcutModifier::Alt))
        || (primary
            && matches!(
                binding.code.as_str(),
                "KeyC" | "KeyV" | "KeyX" | "KeyZ" | "KeyY" | "KeyQ" | "KeyH"
            ))
        || (primary
            && binding.code == "KeyA"
            && !binding.modifiers.contains(&ShortcutModifier::Shift))
        || (platform != ShortcutPlatform::MacOs
            && (binding.modifiers.contains(&ShortcutModifier::Meta)
                || (binding.modifiers.contains(&ShortcutModifier::Alt)
                    && matches!(binding.code.as_str(), "F4" | "F2"))))
        || (platform == ShortcutPlatform::MacOs
            && binding.modifiers.contains(&ShortcutModifier::Control)
            && binding.modifiers.contains(&ShortcutModifier::Meta))
        || (platform == ShortcutPlatform::MacOs
            && binding.modifiers.contains(&ShortcutModifier::Alt)
            && !primary);
    if reserved_key {
        return Some(BindingIssue::Reserved);
    }
    if runtime == ShortcutRuntime::Web && !is_web_binding_allowed(binding, platform) {
        return Some(BindingIssue::UnsupportedBrowser);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn normalized(
        code: &str,
        modifiers: &[ShortcutModifier],
        platform: ShortcutPlatform,
    ) -> NormalizedBinding {
        normalize_binding(
            &ShortcutBinding {
                code: code.to_owned(),
                second_code: None,
                modifiers: modifiers.to_vec(),
            },
            platform,
        )
        .unwrap()
    }

    #[test]
    fn primary_expands_by_platform() {
        let binding = normalized(
            "Slash",
            &[ShortcutModifier::Primary],
            ShortcutPlatform::MacOs,
        );
        assert_eq!(binding.modifiers, vec![ShortcutModifier::Meta]);
    }

    #[test]
    fn browser_rejects_unmodified_and_edit_keys() {
        let unmodified = normalized("KeyK", &[], ShortcutPlatform::MacOs);
        assert_eq!(
            binding_issue(&unmodified, ShortcutRuntime::Web, ShortcutPlatform::MacOs),
            Some(BindingIssue::ModifierRequired)
        );
        let copy = normalized(
            "KeyC",
            &[ShortcutModifier::Primary],
            ShortcutPlatform::MacOs,
        );
        assert_eq!(
            binding_issue(&copy, ShortcutRuntime::Web, ShortcutPlatform::MacOs),
            Some(BindingIssue::Reserved)
        );
    }
}
