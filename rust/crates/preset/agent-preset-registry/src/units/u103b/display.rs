//! Locale-aware display resolution for roster presets.

/// Dictionary keys carrying one shipped preset's display copy.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum BuiltInPresetCopyKey {
    PresetStandardName,
    PresetStandardDescription,
    PresetPtcName,
    PresetPtcDescription,
    PresetMinimalName,
    PresetMinimalDescription,
    PresetCordisName,
    PresetCordisDescription,
}

impl BuiltInPresetCopyKey {
    /// Stable TypeScript dictionary key spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::PresetStandardName => "presetStandardName",
            Self::PresetStandardDescription => "presetStandardDescription",
            Self::PresetPtcName => "presetPtcName",
            Self::PresetPtcDescription => "presetPtcDescription",
            Self::PresetMinimalName => "presetMinimalName",
            Self::PresetMinimalDescription => "presetMinimalDescription",
            Self::PresetCordisName => "presetCordisName",
            Self::PresetCordisDescription => "presetCordisDescription",
        }
    }
}

/// Roster fields needed to resolve display copy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PresetDisplaySource {
    pub id: String,
    pub name: Option<String>,
    pub description: Option<String>,
}

/// Copy resolved for the active locale.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PresetDisplayText {
    pub name: String,
    pub description: Option<String>,
}

fn built_in_keys(id: &str) -> Option<(BuiltInPresetCopyKey, BuiltInPresetCopyKey)> {
    match id {
        "standard" => Some((
            BuiltInPresetCopyKey::PresetStandardName,
            BuiltInPresetCopyKey::PresetStandardDescription,
        )),
        "ptc" => Some((
            BuiltInPresetCopyKey::PresetPtcName,
            BuiltInPresetCopyKey::PresetPtcDescription,
        )),
        "minimal" => Some((
            BuiltInPresetCopyKey::PresetMinimalName,
            BuiltInPresetCopyKey::PresetMinimalDescription,
        )),
        "cordis" => Some((
            BuiltInPresetCopyKey::PresetCordisName,
            BuiltInPresetCopyKey::PresetCordisDescription,
        )),
        _ => None,
    }
}

/// Whether a roster row is a shipped preset whose copy the dictionaries carry.
/// A declaration publishing its own name owns user-authored copy and is never translated.
pub fn is_built_in_preset(preset: &PresetDisplaySource) -> bool {
    preset.name.is_none() && built_in_keys(&preset.id).is_some()
}

/// Resolve display copy with user-authored metadata passed through unchanged.
pub fn preset_display_text(
    preset: &PresetDisplaySource,
    translate: impl Fn(BuiltInPresetCopyKey) -> String,
) -> PresetDisplayText {
    if is_built_in_preset(preset) {
        if let Some((name, description)) = built_in_keys(&preset.id) {
            return PresetDisplayText {
                name: translate(name),
                description: Some(translate(description)),
            };
        }
    }
    PresetDisplayText {
        name: preset.name.clone().unwrap_or_else(|| preset.id.clone()),
        description: preset.description.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shipped_preset_uses_dictionary() {
        let row = PresetDisplaySource {
            id: "standard".into(),
            name: None,
            description: None,
        };
        let text = preset_display_text(&row, |key| key.as_str().to_owned());
        assert_eq!(text.name, "presetStandardName");
    }

    #[test]
    fn named_shipped_id_is_user_authored() {
        let row = PresetDisplaySource {
            id: "standard".into(),
            name: Some("Mine".into()),
            description: Some("copy".into()),
        };
        let text = preset_display_text(&row, |key| key.as_str().to_owned());
        assert_eq!(text.name, "Mine");
        assert_eq!(text.description.as_deref(), Some("copy"));
    }
}
