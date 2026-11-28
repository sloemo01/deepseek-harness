//! Display resolution for roster presets (`dsh-agent-preset-registry/display`):
//! shipped presets resolve through dictionary keys, user-authored metadata is
//! never translated.

use super::locale::PresetCopy;

/// `(id, name key, description key)` for the shipped presets.
const BUILT_IN_PRESET_KEYS: [(&str, &str, &str); 4] = [
    (
        "standard",
        "presetStandardName",
        "presetStandardDescription",
    ),
    ("ptc", "presetPtcName", "presetPtcDescription"),
    ("minimal", "presetMinimalName", "presetMinimalDescription"),
    ("cordis", "presetCordisName", "presetCordisDescription"),
];

/// Display copy resolved for the active locale.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PresetDisplayText {
    /// Localized built-in name or the preset's own fallback name.
    pub name: String,
    /// Localized built-in description or the preset's own description.
    pub description: Option<String>,
}

fn built_in_keys(id: &str, name: Option<&str>) -> Option<(&'static str, &'static str)> {
    if name.is_some() {
        return None;
    }
    BUILT_IN_PRESET_KEYS
        .iter()
        .find(|(known, _, _)| *known == id)
        .map(|(_, n, d)| (*n, *d))
}

/// Whether a row is a shipped preset whose copy the dictionaries carry: a
/// shipped id that publishes no `name`.
pub fn is_built_in_preset(id: &str, name: Option<&str>) -> bool {
    built_in_keys(id, name).is_some()
}

/// Resolve preset display copy without translating user-authored metadata.
pub fn preset_display_text(
    id: &str,
    name: Option<&str>,
    description: Option<&str>,
    t: &dyn PresetCopy,
) -> PresetDisplayText {
    if let Some((name_key, description_key)) = built_in_keys(id, name) {
        return PresetDisplayText {
            name: t.t(name_key),
            description: Some(t.t(description_key)),
        };
    }
    PresetDisplayText {
        name: name.unwrap_or(id).to_owned(),
        description: description.map(str::to_owned),
    }
}
