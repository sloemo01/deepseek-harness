//! Rust port of `packages/experimental/voice-input-bundle` (unit `u076a`).
//!
//! Experimental voice input composition; the TypeScript runtime rows live in
//! `cordis.patch.yml`. The native port embeds the rows as typed data; the
//! `!!js dshHomePath('speech-to-text', 'sensevoice')` directive is represented
//! as a typed [`ConfigValue::JsDirective`] — the JS compatibility bridge
//! evaluates it at composition time, exactly as the loader's `!!js` handling
//! does for YAML.

/// Verbatim `cordis.patch.yml` of the TypeScript bundle.
pub const PATCH_YAML: &str =
    include_str!("../../../../../../../packages/experimental/voice-input-bundle/cordis.patch.yml");

/// A config value: literal JSON, or a `!!js` directive for the bridge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigValue {
    /// Literal text.
    Text(&'static str),
    /// A `!!js` expression evaluated by the JS compatibility bridge.
    JsDirective(&'static str),
}

/// One inserted plugin row of the composition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VoiceInputEntry {
    /// Stable entry id within the patch.
    pub id: &'static str,
    /// Plugin package name the loader resolves.
    pub name: &'static str,
}

/// The ordered rows: speech-to-text with `defaultProvider: sensevoice-local`,
/// the SenseVoice provider whose `dataRoot` is a `dshHomePath` JS directive,
/// the HTTP API, and the voice-input client module.
pub const COMPOSITION: &[VoiceInputEntry] = &[
    VoiceInputEntry {
        id: "speech-to-text",
        name: "@deepseek-ai/dsh-experimental-speech-to-text",
    },
    VoiceInputEntry {
        id: "speech-to-text-sensevoice",
        name: "@deepseek-ai/dsh-experimental-speech-to-text-sensevoice",
    },
    VoiceInputEntry {
        id: "api-speech-to-text",
        name: "@deepseek-ai/dsh-experimental-api-speech-to-text",
    },
    VoiceInputEntry {
        id: "ui-voice-input",
        name: "@deepseek-ai/dsh-experimental-client-ui-voice-input",
    },
];

/// Authored config of the `speech-to-text` row.
pub fn speech_to_text_config() -> dsh_prelude::serde_json::Value {
    dsh_prelude::serde_json::json!({ "defaultProvider": "sensevoice-local" })
}

/// The `dataRoot` directive of the `speech-to-text-sensevoice` row, verbatim.
pub const DATA_ROOT_DIRECTIVE: ConfigValue =
    ConfigValue::JsDirective("dshHomePath('speech-to-text', 'sensevoice')");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_yaml_covers_every_row() {
        for entry in COMPOSITION {
            assert!(PATCH_YAML.contains(entry.id), "{} in patch", entry.id);
            assert!(PATCH_YAML.contains(entry.name), "{} in patch", entry.name);
        }
        assert!(PATCH_YAML.contains("!!js dshHomePath('speech-to-text', 'sensevoice')"));
        assert!(PATCH_YAML.contains("defaultProvider: sensevoice-local"));
    }
}
