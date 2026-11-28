//! Model-facing `skill` loader tool, durable session skill catalog, and
//! user-explicit `/name` invocation injection.
//!
//! Ported from `packages/skill/tool-skill/src/index.ts`. The Cordis agent,
//! scoped-registry, and waterfall objects are cross-lane integrations; this
//! unit owns the complete behavior behind narrow facades and exposes the two
//! pre-step listener transformations separately so integration preserves the
//! source registration order exactly.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};

use dsh_prelude::async_trait;
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{self, Map, Value, json};
use dsh_prelude::uuid::Uuid;

pub const NAME: &str = "tool-skill";
pub const INJECT: [&str; 4] = ["agents", "tools", "skills", "workingDirectory"];
pub const DEFAULT_CATALOG_DESCRIPTION_MAX_LENGTH: usize = 500;
pub const SKILL_TOOL_NAME: &str = "skill";
pub const SKILL_TOOL_DESCRIPTION: &str = "Load the full instructions for a skill. Call it before acting on a task that names or clearly matches a skill in the session skill catalog.";
pub const SKILL_NAME_PARAMETER_DESCRIPTION: &str =
    "The exact skill name from the available skills list.";

/// Package locale metadata exported by `packages/skill/tool-skill/locale`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PluginLocaleMetadata {
    pub title: &'static str,
    pub description: Option<&'static str>,
}

/// Exact localized plugin metadata. English intentionally has no description,
/// matching `locale/en.json`.
pub fn plugin_locale_metadata(locale: &str) -> Option<PluginLocaleMetadata> {
    match locale {
        "de" => Some(PluginLocaleMetadata {
            title: "Tool zum Laden von Fertigkeiten",
            description: Some("Lassen Sie die KI bei Bedarf Fertigkeitsbeschreibungen laden."),
        }),
        "en" => Some(PluginLocaleMetadata {
            title: "tool-skill",
            description: None,
        }),
        "es" => Some(PluginLocaleMetadata {
            title: "Herramienta de carga de habilidades",
            description: Some("Deje que la IA cargue descripciones de habilidades a pedido."),
        }),
        "fr" => Some(PluginLocaleMetadata {
            title: "Outil de chargement de compétences",
            description: Some("Laissez l’IA charger les descriptions de compétences à la demande."),
        }),
        "ja" => Some(PluginLocaleMetadata {
            title: "スキル読み込みツール",
            description: Some("AI が必要に応じてスキルの説明を読み込めます。"),
        }),
        "pt" => Some(PluginLocaleMetadata {
            title: "Ferramenta de carregamento de habilidades",
            description: Some("Deixe a IA carregar descrições de habilidades sob demanda."),
        }),
        "ru" => Some(PluginLocaleMetadata {
            title: "Инструмент загрузки навыков",
            description: Some("Позвольте ИИ загружать описания навыков по требованию."),
        }),
        "zh" => Some(PluginLocaleMetadata {
            title: "技能加载工具",
            description: Some("让 AI 按需加载技能说明。"),
        }),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Shared skill vocabulary mirrored from `dsh-skill` until that unit's public
// Rust service contract is integrated.
// ---------------------------------------------------------------------------

/// Return whether a string satisfies the public kebab-case skill-name grammar.
pub fn is_skill_name(name: &str) -> bool {
    if name.is_empty() {
        return false;
    }
    name.split('-').all(|segment| {
        !segment.is_empty()
            && segment
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
    })
}

/// Escape prose embedded inside skill markup.
pub fn escape_text(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn escape_attr(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
}

/// Resolved model/user invocation controls.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SkillInvocationPolicy {
    pub model_invocable: bool,
    pub user_invocable: bool,
}

impl Default for SkillInvocationPolicy {
    fn default() -> Self {
        Self {
            model_invocable: true,
            user_invocable: true,
        }
    }
}

/// Optional provider-specific base used to resolve relative resources.
///
/// This is represented as the exact durable JSON shape rather than a closed
/// Rust enum so provider data carrying a future kind reaches the canonical
/// output validator, matching the TypeScript runtime boundary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SkillResourceBase {
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

impl SkillResourceBase {
    pub fn directory(path: impl Into<String>) -> Self {
        Self {
            kind: "directory".into(),
            path: Some(path.into()),
            url: None,
            description: None,
        }
    }

    pub fn url(url: impl Into<String>) -> Self {
        Self {
            kind: "url".into(),
            path: None,
            url: Some(url.into()),
            description: None,
        }
    }

    pub fn opaque(description: impl Into<String>) -> Self {
        Self {
            kind: "opaque".into(),
            path: None,
            url: None,
            description: Some(description.into()),
        }
    }
}

/// Invocation-neutral skill metadata returned by registry listing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SkillSummary {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    pub name: String,
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when_to_use: Option<String>,
    pub invocation: SkillInvocationPolicy,
    pub source: String,
    pub provider: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resource_base: Option<SkillResourceBase>,
}

/// Complete parsed skill definition loaded on demand.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SkillDefinition {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    pub name: String,
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when_to_use: Option<String>,
    pub invocation: SkillInvocationPolicy,
    pub source: String,
    pub provider: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resource_base: Option<SkillResourceBase>,
    pub content: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<Value>,
}

pub fn is_model_invocable(skill: &SkillSummary) -> bool {
    skill.invocation.model_invocable
}

pub fn is_user_invocable(skill: &SkillDefinition) -> bool {
    skill.invocation.user_invocable
}

fn render_resource_hint(provider: &str, base: Option<&SkillResourceBase>) -> Vec<String> {
    let Some(base) = base else {
        return vec![
            format!(
                "Resources for this skill are managed by provider \"{}\".",
                escape_text(provider)
            ),
            "Load referenced resources only as needed.".into(),
        ];
    };
    match base.kind.as_str() {
        "directory" => vec![
            format!(
                "Base directory for this skill: {}",
                escape_text(base.path.as_deref().unwrap_or_default())
            ),
            "Resolve relative paths mentioned by this skill against the base directory before using them. Load referenced resources only as needed.".into(),
        ],
        "url" => vec![
            format!(
                "Base URL for this skill: {}",
                escape_text(base.url.as_deref().unwrap_or_default())
            ),
            "Resolve relative URLs mentioned by this skill against the base URL before using them. Load referenced resources only as needed.".into(),
        ],
        "opaque" => vec![
            format!(
                "Resources for this skill: {}",
                escape_text(base.description.as_deref().unwrap_or_default())
            ),
            "Load referenced resources only as needed.".into(),
        ],
        // Closed-union violations are rejected by canonical output validation
        // before tool-result rendering, but user-explicit invocation renders
        // trusted definitions directly. Preserve the TypeScript `assertNever`
        // failure rather than silently framing an unknown resource kind.
        _ => panic!(
            "unreachable variant in SkillResourceBase.kind: {}",
            serde_json::to_string(base).unwrap_or_else(|_| "unserializable".into())
        ),
    }
}

/// Render one loaded skill in the canonical `<skill_content>` frame shared by
/// the tool result and user-explicit invocation injection.
pub fn render_skill_content(skill: &SkillDefinition) -> String {
    [
        format!("<skill_content name=\"{}\">", escape_attr(&skill.name)),
        "<skill_resources>".into(),
        render_resource_hint(&skill.provider, skill.resource_base.as_ref()).join("\n"),
        "</skill_resources>".into(),
        String::new(),
        "<skill_instructions>".into(),
        skill.content.clone(),
        "</skill_instructions>".into(),
        "</skill_content>".into(),
    ]
    .join("\n")
}

// ---------------------------------------------------------------------------
// Message vocabulary needed by the catalog and invocation transformations.
// ---------------------------------------------------------------------------

/// One provider-neutral content block. Unknown block fields are preserved.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct ContentBlock {
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl ContentBlock {
    pub fn text(text: impl Into<String>) -> Self {
        Self {
            kind: "text".into(),
            text: Some(text.into()),
            extra: Map::new(),
        }
    }
}

/// User-role message shape used at the pre-step boundary.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct UserMessage {
    pub id: String,
    pub role: String,
    pub content: Vec<ContentBlock>,
    /// Message sources are merge-extensible in the TypeScript contract; the
    /// catalog reader intentionally validates only the fields it owns.
    pub source: Value,
}

impl Serialize for UserMessage {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: dsh_prelude::serde::Serializer,
    {
        // `createUserMessage` constructs content/source/role/id in this key
        // order, and that order is visible in JSONL session persistence.
        use dsh_prelude::serde::ser::SerializeMap;
        let mut map = serializer.serialize_map(Some(4))?;
        map.serialize_entry("content", &self.content)?;
        map.serialize_entry("source", &self.source)?;
        map.serialize_entry("role", &self.role)?;
        map.serialize_entry("id", &self.id)?;
        map.end()
    }
}

/// Create one identified user-role message with a fresh stable identity.
pub fn create_user_message(content: Vec<ContentBlock>, source: Value) -> UserMessage {
    UserMessage {
        id: Uuid::new_v4().to_string(),
        role: "user".into(),
        content,
        source,
    }
}

fn source_kind(source: &Value) -> Option<&str> {
    source.get("kind").and_then(Value::as_str)
}

/// Closed pre-step decision relevant to these listeners.
#[derive(Debug, Clone, PartialEq)]
pub enum PreStepDecision {
    Reject,
    Enter {
        messages: Vec<UserMessage>,
        /// Start a distinct model-message series before this step's admitted
        /// messages. The flag is preserved across both listener transforms.
        starts_request_series: bool,
    },
}

impl PreStepDecision {
    pub fn enter(messages: Vec<UserMessage>) -> Self {
        Self::Enter {
            messages,
            starts_request_series: false,
        }
    }

    fn messages(&self) -> Option<&[UserMessage]> {
        match self {
            Self::Reject => None,
            Self::Enter { messages, .. } => Some(messages),
        }
    }

    fn map_messages(&self, f: impl FnOnce(Vec<UserMessage>) -> Vec<UserMessage>) -> Self {
        match self {
            Self::Reject => Self::Reject,
            Self::Enter {
                messages,
                starts_request_series,
            } => Self::Enter {
                messages: f(messages.clone()),
                starts_request_series: *starts_request_series,
            },
        }
    }
}

// ---------------------------------------------------------------------------
// Configuration.
// ---------------------------------------------------------------------------

/// Model-facing skill catalog configuration. Numeric mirrors are `f64` at the
/// config boundary so fractional values fail the same integer validation as
/// the TypeScript schema/defaulting pipeline.
#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    pub catalog_description_max_length: Option<f64>,
    pub excluded_skills: Option<Vec<String>>,
}

impl Serialize for Config {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: dsh_prelude::serde::Serializer,
    {
        use dsh_prelude::serde::ser::SerializeMap;
        let mut length = 0;
        length += usize::from(self.catalog_description_max_length.is_some());
        length += usize::from(self.excluded_skills.is_some());
        let mut map = serializer.serialize_map(Some(length))?;
        if let Some(value) = self.catalog_description_max_length {
            map.serialize_entry("catalogDescriptionMaxLength", &value)?;
        }
        if let Some(value) = &self.excluded_skills {
            map.serialize_entry("excludedSkills", value)?;
        }
        map.end()
    }
}

impl<'de> Deserialize<'de> for Config {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: dsh_prelude::serde::Deserializer<'de>,
    {
        let object = Map::<String, Value>::deserialize(deserializer)?;
        let number = match object.get("catalogDescriptionMaxLength") {
            None => None,
            Some(Value::Null) => {
                return Err(dsh_prelude::serde::de::Error::custom(
                    "catalogDescriptionMaxLength must be a number",
                ));
            }
            Some(value) => Some(value.as_f64().ok_or_else(|| {
                dsh_prelude::serde::de::Error::custom(
                    "catalogDescriptionMaxLength must be a number",
                )
            })?),
        };
        let excluded = match object.get("excludedSkills") {
            None => None,
            Some(Value::Null) => {
                return Err(dsh_prelude::serde::de::Error::custom(
                    "excludedSkills must be an array of strings",
                ));
            }
            Some(Value::Array(values)) => {
                let mut strings = Vec::with_capacity(values.len());
                for value in values {
                    strings.push(
                        value
                            .as_str()
                            .ok_or_else(|| {
                                dsh_prelude::serde::de::Error::custom(
                                    "excludedSkills must be an array of strings",
                                )
                            })?
                            .to_owned(),
                    );
                }
                Some(strings)
            }
            Some(_) => {
                return Err(dsh_prelude::serde::de::Error::custom(
                    "excludedSkills must be an array of strings",
                ));
            }
        };
        Ok(Self {
            catalog_description_max_length: number,
            excluded_skills: excluded,
        })
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            catalog_description_max_length: None,
            excluded_skills: None,
        }
    }
}

/// Validated runtime configuration.
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedConfig {
    pub catalog_description_max_length: usize,
    pub excluded_skills: HashSet<String>,
}

/// Validate and default the model-facing skill catalog configuration.
pub fn resolve_config(config: &Config) -> Result<ResolvedConfig, String> {
    let max = config
        .catalog_description_max_length
        .unwrap_or(DEFAULT_CATALOG_DESCRIPTION_MAX_LENGTH as f64);
    assert_positive_integer("catalogDescriptionMaxLength", max, 3)?;
    let excluded = config.excluded_skills.clone().unwrap_or_default();
    for name in &excluded {
        if !is_skill_name(name) {
            return Err(format!("invalid excluded skill name \"{name}\""));
        }
    }
    Ok(ResolvedConfig {
        catalog_description_max_length: max as usize,
        excluded_skills: excluded.into_iter().collect(),
    })
}

fn assert_positive_integer(name: &str, value: f64, minimum: u64) -> Result<(), String> {
    if !value.is_finite() || value.fract() != 0.0 || value < minimum as f64 {
        return Err(format!(
            "tool-skill: {name} must be an integer greater than or equal to {minimum}"
        ));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Catalog model-facing rendering and durable identity.
// ---------------------------------------------------------------------------

/// One durable catalog entry, in catalog order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct SkillCatalogEntry {
    pub name: String,
    pub description: String,
}

/// Durable source for injected instructions created by a user-explicit skill
/// invocation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct SkillInvocationSource {
    pub kind: String,
    pub name: String,
    pub form: String,
}

impl SkillInvocationSource {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            kind: "skill-invocation".into(),
            name: name.into(),
            form: "instructions".into(),
        }
    }
}

/// Durable provider and item records for one published catalog.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct SkillCatalogSource {
    pub kind: String,
    pub form: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub incomplete: Option<bool>,
    pub entries: Vec<SkillCatalogEntry>,
}

impl SkillCatalogSource {
    fn catalog(entries: Vec<SkillCatalogEntry>, update: bool, incomplete: bool) -> Self {
        Self {
            kind: "skill-catalog".into(),
            form: "catalog".into(),
            update: update.then_some(true),
            incomplete: incomplete.then_some(true),
            entries,
        }
    }
}

impl Serialize for SkillCatalogSource {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: dsh_prelude::serde::Serializer,
    {
        // Match the object-literal insertion order in the TypeScript source:
        // kind/form[/update]/entries[/incomplete].
        use dsh_prelude::serde::ser::SerializeMap;
        let len = 3 + usize::from(self.update.is_some()) + usize::from(self.incomplete.is_some());
        let mut map = serializer.serialize_map(Some(len))?;
        map.serialize_entry("kind", &self.kind)?;
        map.serialize_entry("form", &self.form)?;
        if let Some(update) = self.update {
            map.serialize_entry("update", &update)?;
        }
        map.serialize_entry("entries", &self.entries)?;
        if let Some(incomplete) = self.incomplete {
            map.serialize_entry("incomplete", &incomplete)?;
        }
        map.end()
    }
}

fn utf16_len(value: &str) -> usize {
    value.encode_utf16().count()
}

fn utf16_prefix(value: &str, units: usize) -> String {
    let mut out = String::new();
    let mut used = 0usize;
    for c in value.chars() {
        let width = c.len_utf16();
        if used + width > units {
            break;
        }
        out.push(c);
        used += width;
        if used == units {
            break;
        }
    }
    out
}

/// Normalize whitespace and cap a catalog description, using UTF-16 code-unit
/// lengths like JavaScript. Rust cannot represent a split surrogate pair; the
/// prefix stops at the nearest valid scalar boundary.
pub fn catalog_description(value: &str, max_length: usize) -> String {
    let mut collapsed = String::with_capacity(value.len());
    let mut in_whitespace = false;
    for c in value.chars() {
        if is_js_regex_whitespace(c) {
            if !in_whitespace {
                collapsed.push(' ');
            }
            in_whitespace = true;
        } else {
            collapsed.push(c);
            in_whitespace = false;
        }
    }
    let normalized = collapsed
        .trim_start_matches(is_js_regex_whitespace)
        .trim_end_matches(is_js_regex_whitespace)
        .to_owned();
    if utf16_len(&normalized) <= max_length {
        normalized
    } else {
        format!("{}...", utf16_prefix(&normalized, max_length - 3))
    }
}

/// Durable entry list mirroring the rendered catalog lines.
pub fn catalog_source_entries(
    skills: &[SkillSummary],
    description_max_length: usize,
) -> Vec<SkillCatalogEntry> {
    skills
        .iter()
        .map(|skill| SkillCatalogEntry {
            name: skill.name.clone(),
            description: catalog_description(&skill.description, description_max_length),
        })
        .collect()
}

pub fn incomplete_catalog_notice() -> &'static str {
    "Some skills could not be checked. Only confirmed skills are listed; a lower-priority definition of the same name may be selected when a preferred source is unavailable. Discovery will be retried on the next request."
}

/// Model-facing catalog lines, escaped only at this rendering boundary.
pub fn render_catalog_entries(entries: &[SkillCatalogEntry]) -> Vec<String> {
    entries
        .iter()
        .map(|entry| format!("- `{}`: {}", entry.name, escape_text(&entry.description)))
        .collect()
}

fn catalog_source_value(source: SkillCatalogSource) -> Value {
    serde_json::to_value(source).expect("catalog source is serializable")
}

/// Render the first publication of a session catalog.
pub fn render_catalog_message(entries: &[SkillCatalogEntry], incomplete: bool) -> UserMessage {
    let mut lines = vec![
        "<system-reminder>".to_owned(),
        if entries.is_empty() {
            "No skills could be confirmed in this discovery attempt.".to_owned()
        } else {
            "A skill is a reusable set of task-specific instructions. The following skills are available in this session:".to_owned()
        },
        String::new(),
        "<available_skills>".to_owned(),
    ];
    lines.extend(render_catalog_entries(entries));
    lines.extend(["</available_skills>".to_owned(), String::new()]);
    if incomplete {
        lines.extend([incomplete_catalog_notice().to_owned(), String::new()]);
    }
    lines.extend([
        if entries.is_empty() {
            "Wait for an updated catalog before calling the `skill` tool. Do not infer skill instructions from an empty catalog.".to_owned()
        } else {
            "If the user names a skill, or the task clearly matches a skill's description, call the `skill` tool with the exact skill name before taking task actions. Load all applicable skills, then follow their full instructions. This catalog contains summaries only; do not infer or follow a skill's instructions until it has been loaded.".to_owned()
        },
        "A user may also invoke a skill directly; its <skill_content> block then appears in this conversation. Follow it, and do not call the `skill` tool again for that skill.".to_owned(),
        "</system-reminder>".to_owned(),
    ]);
    create_user_message(
        vec![ContentBlock::text(lines.join("\n"))],
        catalog_source_value(SkillCatalogSource::catalog(
            entries.to_vec(),
            false,
            incomplete,
        )),
    )
}

/// Render a replacement catalog after any earlier publication.
pub fn render_catalog_update(entries: &[SkillCatalogEntry], incomplete: bool) -> UserMessage {
    let availability: Vec<String> = if entries.is_empty() {
        vec![
            if incomplete {
                "No skills could be confirmed in this discovery attempt. Do not use names from earlier skill catalogs.".to_owned()
            } else {
                "No skills are currently available through the `skill` tool. Do not use names from earlier skill catalogs.".to_owned()
            },
            "A user may still invoke a skill directly; its <skill_content> block then appears in this conversation. Follow it, and do not call the `skill` tool for it.".to_owned(),
        ]
    } else {
        vec![
            "Use only names in this replacement catalog. If the user names a listed skill, or the task clearly matches its description, call the `skill` tool with the exact name before acting.".to_owned(),
            "A user may also invoke a skill directly; its <skill_content> block then appears in this conversation. Follow it, and do not call the `skill` tool again for that skill.".to_owned(),
        ]
    };
    let mut lines = vec![
        "<system-reminder>".to_owned(),
        if incomplete {
            "Skill discovery is incomplete. This catalog of currently available skills replaces every earlier available-skills list in this session:".to_owned()
        } else {
            "The available skill catalog changed. This complete catalog replaces every earlier available-skills list in this session:".to_owned()
        },
        String::new(),
        "<available_skills>".to_owned(),
    ];
    lines.extend(render_catalog_entries(entries));
    lines.extend(["</available_skills>".to_owned(), String::new()]);
    if incomplete {
        lines.extend([incomplete_catalog_notice().to_owned(), String::new()]);
    }
    lines.extend(availability);
    lines.push("</system-reminder>".to_owned());
    create_user_message(
        vec![ContentBlock::text(lines.join("\n"))],
        catalog_source_value(SkillCatalogSource::catalog(
            entries.to_vec(),
            true,
            incomplete,
        )),
    )
}

const SHA256_K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

/// Dependency-free SHA-256 used for the durable catalog digest. Catalog input
/// is bounded by the configured description cap, so one owned buffer keeps the
/// implementation small without changing observable behavior.
fn sha256_hex(data: &[u8]) -> String {
    let mut state = [
        0x6a09e667u32,
        0xbb67ae85,
        0x3c6ef372,
        0xa54ff53a,
        0x510e527f,
        0x9b05688c,
        0x1f83d9ab,
        0x5be0cd19,
    ];
    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut message = data.to_vec();
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in message.chunks_exact(64) {
        let mut schedule = [0u32; 64];
        for (index, word) in schedule.iter_mut().take(16).enumerate() {
            let offset = index * 4;
            *word = u32::from_be_bytes([
                chunk[offset],
                chunk[offset + 1],
                chunk[offset + 2],
                chunk[offset + 3],
            ]);
        }
        for index in 16..64 {
            let s0 = schedule[index - 15].rotate_right(7)
                ^ schedule[index - 15].rotate_right(18)
                ^ (schedule[index - 15] >> 3);
            let s1 = schedule[index - 2].rotate_right(17)
                ^ schedule[index - 2].rotate_right(19)
                ^ (schedule[index - 2] >> 10);
            schedule[index] = schedule[index - 16]
                .wrapping_add(s0)
                .wrapping_add(schedule[index - 7])
                .wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = state;
        for index in 0..64 {
            let big_s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let choose = (e & f) ^ ((!e) & g);
            let temp1 = h
                .wrapping_add(big_s1)
                .wrapping_add(choose)
                .wrapping_add(SHA256_K[index])
                .wrapping_add(schedule[index]);
            let big_s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let majority = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = big_s0.wrapping_add(majority);
            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        state[0] = state[0].wrapping_add(a);
        state[1] = state[1].wrapping_add(b);
        state[2] = state[2].wrapping_add(c);
        state[3] = state[3].wrapping_add(d);
        state[4] = state[4].wrapping_add(e);
        state[5] = state[5].wrapping_add(f);
        state[6] = state[6].wrapping_add(g);
        state[7] = state[7].wrapping_add(h);
    }

    let mut out = String::with_capacity(64);
    for word in state {
        out.push_str(&format!("{word:08x}"));
    }
    out
}

/// Exact JSON-array canonicalization and SHA-256 identity of durable entries
/// plus completeness.
pub fn digest_catalog_entries(entries: &[SkillCatalogEntry], incomplete: bool) -> String {
    let canonical = entries
        .iter()
        .map(|entry| serde_json::to_string(&json!([entry.name, entry.description])).unwrap())
        .collect::<Vec<_>>()
        .join("\n");
    let mut input = Vec::new();
    if incomplete {
        input.extend_from_slice(b"incomplete\n");
    }
    input.extend_from_slice(canonical.as_bytes());
    sha256_hex(&input)
}

/// Entries of one durable catalog message, or `None` when the record is not a
/// usable catalog. Malformed seeds are skipped rather than failing every step.
pub fn read_catalog_entries(source: &Value) -> Option<Vec<SkillCatalogEntry>> {
    let entries = source.get("entries")?.as_array()?;
    let mut readable = Vec::with_capacity(entries.len());
    for entry in entries {
        let object = entry.as_object()?;
        let name = object.get("name")?.as_str()?;
        if name.is_empty() {
            return None;
        }
        let description = object.get("description")?.as_str()?;
        readable.push(SkillCatalogEntry {
            name: name.to_owned(),
            description: description.to_owned(),
        });
    }
    Some(readable)
}

/// The first readable catalog in one proposed message list.
pub fn catalog_message(messages: &[UserMessage]) -> Option<(usize, Vec<SkillCatalogEntry>, bool)> {
    for (index, message) in messages.iter().enumerate() {
        if source_kind(&message.source) != Some("skill-catalog") {
            continue;
        }
        if let Some(entries) = read_catalog_entries(&message.source) {
            return Some((
                index,
                entries,
                message.source.get("incomplete").and_then(Value::as_bool) == Some(true),
            ));
        }
    }
    None
}

/// One session event projected for catalog history scanning.
#[derive(Debug, Clone, PartialEq)]
pub struct CatalogSessionEvent {
    pub kind: String,
    pub seq: u64,
    pub data: Value,
}

/// Read-only session surface needed by catalog publication.
pub trait CatalogSessionView: Send + Sync {
    /// Current Session length (`session.seq`).
    fn len(&self) -> usize;
    /// Event at an index below `len`; `None` is an integrity failure.
    fn event_at(&self, index: usize) -> Option<CatalogSessionEvent>;
    /// Currently visible surface node sequence numbers.
    fn visible_nodes(&self) -> HashSet<u64>;
}

/// Durable publication state recovered from session history.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CatalogHistory {
    pub visible_digest: Option<String>,
    pub published: bool,
}

/// Error produced when an event below the current Session length is missing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogHistoryError(pub String);

impl std::fmt::Display for CatalogHistoryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for CatalogHistoryError {}

/// Recover the newest visible catalog digest and whether any readable catalog
/// was ever published, scanning durable history backwards.
pub fn catalog_history(
    session: &dyn CatalogSessionView,
) -> Result<CatalogHistory, CatalogHistoryError> {
    let visible = session.visible_nodes();
    let mut published = false;
    for index in (0..session.len()).rev() {
        let Some(event) = session.event_at(index) else {
            return Err(CatalogHistoryError(format!(
                "skill catalog cannot read seq {index} below the current Session length"
            )));
        };
        if event.kind != "user/message" {
            continue;
        }
        let Some(source) = event.data.get("source") else {
            continue;
        };
        if source_kind(source) != Some("skill-catalog") {
            continue;
        }
        let Some(entries) = read_catalog_entries(source) else {
            continue;
        };
        let incomplete = source.get("incomplete").and_then(Value::as_bool) == Some(true);
        let digest = digest_catalog_entries(&entries, incomplete);
        published = true;
        if visible.contains(&event.seq) {
            return Ok(CatalogHistory {
                visible_digest: Some(digest),
                published,
            });
        }
    }
    Ok(CatalogHistory {
        visible_digest: None,
        published,
    })
}

/// Apply the exact catalog replacement/deduplication state machine to one
/// already downstream-transformed proposed message list.
pub fn plan_catalog_messages(
    messages: &[UserMessage],
    entries: &[SkillCatalogEntry],
    incomplete: bool,
    history: &CatalogHistory,
) -> Vec<UserMessage> {
    let digest = digest_catalog_entries(entries, incomplete);
    let existing = catalog_message(messages);
    if history.visible_digest.as_deref() == Some(digest.as_str()) {
        return match existing {
            None => messages.to_vec(),
            Some((index, _, _)) => messages
                .iter()
                .enumerate()
                .filter_map(|(i, message)| (i != index).then(|| message.clone()))
                .collect(),
        };
    }
    if let Some((_, existing_entries, existing_incomplete)) = &existing
        && digest_catalog_entries(existing_entries, *existing_incomplete) == digest
    {
        return messages.to_vec();
    }
    if !history.published && entries.is_empty() && !incomplete {
        return match existing {
            None => messages.to_vec(),
            Some((index, _, _)) => messages
                .iter()
                .enumerate()
                .filter_map(|(i, message)| (i != index).then(|| message.clone()))
                .collect(),
        };
    }
    let catalog = if history.published {
        render_catalog_update(entries, incomplete)
    } else {
        render_catalog_message(entries, incomplete)
    };
    match existing {
        None => {
            let mut next = messages.to_vec();
            next.push(catalog);
            next
        }
        Some((index, _, _)) => messages
            .iter()
            .enumerate()
            .map(|(i, message)| {
                if i == index {
                    catalog.clone()
                } else {
                    message.clone()
                }
            })
            .collect(),
    }
}

// ---------------------------------------------------------------------------
// User-explicit `/name` gestures.
// ---------------------------------------------------------------------------

fn is_js_regex_whitespace(c: char) -> bool {
    // JavaScript `\s`: ASCII whitespace, Unicode space separators, line
    // terminators, and zero-width no-break space. This deliberately differs
    // from Rust's broader White_Space property for characters such as U+0085.
    matches!(
        c,
        '\t' | '\n' | '\u{000b}' | '\u{000c}' | '\r' | ' ' | '\u{00a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202f}'
                | '\u{205f}'
                | '\u{3000}'
                | '\u{feff}'
    )
}

/// `/name` gesture tokens from direct user messages, deduplicated in
/// first-seen order. This manually implements the whitespace-bounded global
/// regular expression from the TypeScript source, including its lookahead.
pub fn invoked_skill_names(messages: &[UserMessage]) -> Vec<String> {
    let mut names = Vec::<String>::new();
    for message in messages {
        if source_kind(&message.source) != Some("user") {
            continue;
        }
        for block in &message.content {
            if block.kind != "text" {
                continue;
            }
            let Some(text) = &block.text else {
                continue;
            };
            let chars: Vec<(usize, char)> = text.char_indices().collect();
            for (position, (byte, c)) in chars.iter().enumerate() {
                if *c != '/' {
                    continue;
                }
                let boundary_before = position == 0
                    || chars
                        .get(position.wrapping_sub(1))
                        .is_some_and(|(_, previous)| is_js_regex_whitespace(*previous));
                if !boundary_before {
                    continue;
                }
                let mut end = position + 1;
                let mut last_hyphen = false;
                while end < chars.len() {
                    let ch = chars[end].1;
                    if ch.is_ascii_lowercase() || ch.is_ascii_digit() {
                        last_hyphen = false;
                        end += 1;
                    } else if ch == '-' && !last_hyphen && end > position + 1 {
                        last_hyphen = true;
                        end += 1;
                    } else {
                        break;
                    }
                }
                if end == position + 1 || last_hyphen {
                    continue;
                }
                let boundary_after = end == chars.len() || is_js_regex_whitespace(chars[end].1);
                if !boundary_after {
                    continue;
                }
                let byte_end = if end == chars.len() {
                    text.len()
                } else {
                    chars[end].0
                };
                let name = &text[*byte + 1..byte_end];
                if is_skill_name(name) && !names.iter().any(|existing| existing == name) {
                    names.push(name.to_owned());
                }
            }
        }
    }
    names
}

// ---------------------------------------------------------------------------
// Cross-lane facades and runtime behavior.
// ---------------------------------------------------------------------------

/// Cooperative cancellation token corresponding to `AbortSignal` at this
/// boundary. Cross-lane integration adapts the canonical cancellation object.
#[derive(Debug, Clone, Default)]
pub struct CancellationToken {
    aborted: Arc<AtomicBool>,
}

impl CancellationToken {
    pub fn abort(&self) {
        self.aborted.store(true, Ordering::SeqCst);
    }

    pub fn is_aborted(&self) -> bool {
        self.aborted.load(Ordering::SeqCst)
    }

    pub fn throw_if_aborted(&self) -> Result<(), SkillToolFailure> {
        if self.is_aborted() {
            Err(SkillToolFailure::aborted())
        } else {
            Ok(())
        }
    }
}

/// Opaque agent scope key. Integration brands this with the canonical Session
/// identity or object identity used by the scoped registries.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", transparent)]
pub struct AgentScope(pub String);

/// Lookup context passed through cwd-sensitive and abortable provider work.
#[derive(Debug, Clone)]
pub struct SkillLookup {
    pub cwd: Option<String>,
    pub signal: CancellationToken,
    pub scope: Option<AgentScope>,
}

/// One catalog observation plus discovery completeness.
#[derive(Debug, Clone, PartialEq)]
pub struct SkillCatalogSnapshot {
    pub skills: Vec<SkillSummary>,
    pub complete: bool,
}

/// Narrow facade for the layered `ctx.skills` registry as one calling agent
/// sees it.
#[async_trait]
pub trait SkillRegistryFacade: Send + Sync {
    async fn list(&self, lookup: &SkillLookup) -> Result<Vec<SkillSummary>, SkillToolFailure>;
    async fn get(
        &self,
        name: &str,
        lookup: &SkillLookup,
    ) -> Result<Option<SkillDefinition>, SkillToolFailure>;
    async fn snapshot(
        &self,
        lookup: &SkillLookup,
    ) -> Result<SkillCatalogSnapshot, SkillToolFailure>;
}

/// Narrow facade for `ctx.workingDirectory.ensure`.
#[async_trait]
pub trait WorkingDirectoryFacade: Send + Sync {
    async fn ensure(
        &self,
        agent: &AgentScope,
        signal: &CancellationToken,
    ) -> Result<String, SkillToolFailure>;
}

/// Harness-style typed failure information preserved at tool boundaries.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct SkillToolFailure {
    pub message: String,
    pub name: String,
    pub code: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub violations: Vec<String>,
}

impl SkillToolFailure {
    pub fn invalid_arguments(violations: Vec<String>) -> Self {
        Self {
            message: format!("invalid arguments: {}", violations.join("; ")),
            name: "ToolArgsError".into(),
            code: "INVALID_ARGS".into(),
            violations,
        }
    }

    pub fn skill_not_found(name: &str) -> Self {
        Self {
            message: format!("skill \"{name}\" is unknown or no longer available"),
            name: "SkillError".into(),
            code: "SKILL_NOT_FOUND".into(),
            violations: Vec::new(),
        }
    }

    pub fn skill_not_model_invocable(name: &str) -> Self {
        Self {
            message: format!("skill \"{name}\" is not available for model invocation"),
            name: "SkillError".into(),
            code: "SKILL_NOT_MODEL_INVOCABLE".into(),
            violations: Vec::new(),
        }
    }

    pub fn invalid_output(tool_name: &str, violations: Vec<String>) -> Self {
        Self {
            message: format!(
                "tool \"{tool_name}\" returned invalid output: {}",
                violations.join("; ")
            ),
            name: "ToolOutputError".into(),
            code: "INVALID_TOOL_OUTPUT".into(),
            violations,
        }
    }

    pub fn aborted() -> Self {
        Self {
            message: "This operation was aborted".into(),
            name: "AbortError".into(),
            code: "ABORT_ERR".into(),
            violations: Vec::new(),
        }
    }

    pub fn registry(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            name: "SkillRegistryError".into(),
            code: "SKILL_REGISTRY_ERROR".into(),
            violations: Vec::new(),
        }
    }
}

impl std::fmt::Display for SkillToolFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for SkillToolFailure {}

/// Failure propagated from an `agent/pre-step` listener. Session-history
/// integrity failures remain ordinary unstructured errors, exactly as in the
/// TypeScript listener; typed Harness identity is preserved only where the
/// failing operation itself supplied it.
#[derive(Debug)]
pub enum PreStepFailure {
    Harness(SkillToolFailure),
    CatalogHistory(CatalogHistoryError),
}

impl From<SkillToolFailure> for PreStepFailure {
    fn from(error: SkillToolFailure) -> Self {
        Self::Harness(error)
    }
}

impl From<CatalogHistoryError> for PreStepFailure {
    fn from(error: CatalogHistoryError) -> Self {
        Self::CatalogHistory(error)
    }
}

impl std::fmt::Display for PreStepFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Harness(error) => error.fmt(f),
            Self::CatalogHistory(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for PreStepFailure {}

/// Canonical value returned by the `skill` tool body.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SkillToolOutput {
    pub name: String,
    pub provider: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resource_base: Option<SkillResourceBase>,
    pub content: String,
}

/// Execution identity visible to the tool body.
#[derive(Debug, Clone)]
pub struct SkillToolExecutionContext {
    pub agent: Option<AgentScope>,
    pub signal: CancellationToken,
}

/// The model-facing JSON schema of the `skill` tool.
pub fn skill_tool_parameters_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "name": {
                "type": "string",
                "description": SKILL_NAME_PARAMETER_DESCRIPTION,
            },
        },
        "required": ["name"],
    })
}

/// Complete model-facing schema projected for the registered `skill` tool.
pub fn skill_tool_schema() -> Value {
    json!({
        "name": SKILL_TOOL_NAME,
        "description": SKILL_TOOL_DESCRIPTION,
        "parameters": skill_tool_parameters_schema(),
    })
}

/// Raw canonical output JSON schema exactly as compiled from the TypeScript
/// value-schema declaration.
pub fn skill_tool_output_schema() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "properties": {
            "name": { "type": "string" },
            "provider": { "type": "string" },
            "resourceBase": {
                "oneOf": [
                    {
                        "type": "object",
                        "additionalProperties": false,
                        "properties": {
                            "kind": { "type": "string", "const": "directory" },
                            "path": { "type": "string" },
                        },
                        "required": ["kind", "path"],
                    },
                    {
                        "type": "object",
                        "additionalProperties": false,
                        "properties": {
                            "kind": { "type": "string", "const": "url" },
                            "url": { "type": "string" },
                        },
                        "required": ["kind", "url"],
                    },
                    {
                        "type": "object",
                        "additionalProperties": false,
                        "properties": {
                            "kind": { "type": "string", "const": "opaque" },
                            "description": { "type": "string" },
                        },
                        "required": ["kind", "description"],
                    },
                ],
            },
            "content": { "type": "string" },
        },
        "required": ["name", "provider", "content"],
    })
}

fn validate_string_property(
    object: &Map<String, Value>,
    path: &str,
    key: &str,
    required: bool,
    violations: &mut Vec<String>,
) {
    match object.get(key) {
        None if required => violations.push(format!("missing required property \"{path}.{key}\"")),
        None => {}
        Some(Value::String(_)) => {}
        Some(_) => violations.push(format!("\"{path}.{key}\" must be a string")),
    }
}

fn resource_branch_matches(object: &Map<String, Value>, kind: &str, payload_key: &str) -> bool {
    if object.len() != 2 {
        return false;
    }
    object.get("kind").and_then(Value::as_str) == Some(kind)
        && object.get(payload_key).is_some_and(Value::is_string)
}

/// Validate one canonical output JSON value against the fixed output schema,
/// returning schema-walk diagnostics rooted at `value`.
pub fn validate_skill_tool_output_value(value: &Value) -> Vec<String> {
    let mut violations = Vec::new();
    let Some(object) = value.as_object() else {
        return vec!["\"value\" must be an object".into()];
    };
    // Requiredness is diagnosed in the schema's `required` array order before
    // property children are walked in declared property order.
    for key in ["name", "provider", "content"] {
        if object.get(key).is_none() {
            violations.push(format!("missing required property \"value.{key}\""));
        }
    }
    validate_string_property(object, "value", "name", false, &mut violations);
    validate_string_property(object, "value", "provider", false, &mut violations);
    if let Some(resource_base) = object.get("resourceBase") {
        let matches = resource_base
            .as_object()
            .map(|base| {
                usize::from(resource_branch_matches(base, "directory", "path"))
                    + usize::from(resource_branch_matches(base, "url", "url"))
                    + usize::from(resource_branch_matches(base, "opaque", "description"))
            })
            .unwrap_or(0);
        if matches != 1 {
            violations.push(format!(
                "\"value.resourceBase\" must match exactly one oneOf branch (matched {matches})"
            ));
        }
    }
    validate_string_property(object, "value", "content", false, &mut violations);
    for key in object.keys() {
        if !matches!(
            key.as_str(),
            "name" | "provider" | "resourceBase" | "content"
        ) {
            violations.push(format!(
                "\"value.{key}\" is not a declared property (additionalProperties: false)"
            ));
        }
    }
    violations
}

/// Validate the typed canonical output at the same boundary.
pub fn validate_skill_tool_output(output: &SkillToolOutput) -> Vec<String> {
    validate_skill_tool_output_value(&serde_json::to_value(output).unwrap_or(Value::Null))
}

/// Validate model arguments as `defineTool` does before entering the body.
/// The implicit parameter object root remains open to extra properties.
pub fn validate_skill_tool_arguments(args: &Value) -> Vec<String> {
    let Some(object) = args.as_object() else {
        return vec!["\"arguments\" must be an object".into()];
    };
    match object.get("name") {
        None => vec!["missing required property \"name\"".into()],
        Some(Value::String(_)) => Vec::new(),
        Some(_) => vec!["\"name\" must be a string".into()],
    }
}

/// Pure pending-call presentation.
pub fn present_skill_call(args: &Value) -> Option<Value> {
    if !validate_skill_tool_arguments(args).is_empty() {
        return None;
    }
    let name = args.get("name")?.as_str()?;
    Some(json!({
        "card": "generic",
        "title": format!("Load skill {name}"),
        "kind": "read",
        "rawInput": name,
    }))
}

/// Structured `{ name, code }` identity preserved for HarnessError failures.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct ToolErrorInfo {
    pub name: String,
    pub code: String,
}

/// Durable tool error shape: message plus optional Harness identity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct SkillToolExecutionError {
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub info: Option<ToolErrorInfo>,
}

impl SkillToolExecutionError {
    fn from_failure(error: &SkillToolFailure) -> Self {
        let info = if error.name == "AbortError" {
            None
        } else {
            Some(ToolErrorInfo {
                name: error.name.clone(),
                code: error.code.clone(),
            })
        };
        Self {
            message: error.message.clone(),
            info,
        }
    }
}

/// Result of the unit-owned canonical execution and rendering boundary.
#[derive(Debug, Clone, PartialEq)]
pub struct SkillToolExecutionResult {
    pub is_error: bool,
    pub value: Option<SkillToolOutput>,
    pub content: Vec<ContentBlock>,
    pub error: Option<SkillToolExecutionError>,
}

impl SkillToolExecutionResult {
    fn success(output: SkillToolOutput) -> Self {
        let definition = SkillDefinition {
            path: None,
            name: output.name.clone(),
            description: String::new(),
            when_to_use: None,
            invocation: SkillInvocationPolicy::default(),
            source: String::new(),
            provider: output.provider.clone(),
            resource_base: output.resource_base.clone(),
            content: output.content.clone(),
            metadata: None,
        };
        Self {
            is_error: false,
            value: Some(output),
            content: vec![ContentBlock::text(render_skill_content(&definition))],
            error: None,
        }
    }

    fn failure(error: SkillToolFailure) -> Self {
        Self {
            is_error: true,
            value: None,
            content: vec![ContentBlock::text(format!("Error: {}", error.message))],
            error: Some(SkillToolExecutionError::from_failure(&error)),
        }
    }
}

/// Complete `skill` tool behavior independent of the cross-lane registry and
/// executor objects.
#[derive(Clone)]
pub struct SkillTool {
    skills: Arc<dyn SkillRegistryFacade>,
    working_directory: Arc<dyn WorkingDirectoryFacade>,
    excluded_skills: HashSet<String>,
}

impl SkillTool {
    pub fn new(
        skills: Arc<dyn SkillRegistryFacade>,
        working_directory: Arc<dyn WorkingDirectoryFacade>,
        config: &ResolvedConfig,
    ) -> Self {
        Self {
            skills,
            working_directory,
            excluded_skills: config.excluded_skills.clone(),
        }
    }

    /// Execute the canonical body. Policy is checked before provider loading
    /// and checked again on the loaded definition, so denied bodies are never
    /// disclosed.
    pub async fn execute_canonical(
        &self,
        args: &Value,
        exec: &SkillToolExecutionContext,
    ) -> Result<SkillToolOutput, SkillToolFailure> {
        let violations = validate_skill_tool_arguments(args);
        if !violations.is_empty() {
            return Err(SkillToolFailure::invalid_arguments(violations));
        }
        let name = args
            .get("name")
            .and_then(Value::as_str)
            .expect("arguments validated");
        if !is_skill_name(name) {
            return Err(SkillToolFailure::invalid_arguments(vec![format!(
                "invalid skill name \"{name}\""
            )]));
        }
        let cwd = match &exec.agent {
            None => None,
            Some(agent) => Some(self.working_directory.ensure(agent, &exec.signal).await?),
        };
        let lookup = SkillLookup {
            cwd,
            signal: exec.signal.clone(),
            scope: exec.agent.clone(),
        };
        let summaries = self.skills.list(&lookup).await?;
        let summary = summaries.iter().find(|skill| skill.name == name);
        if summary.is_none() || self.excluded_skills.contains(name) {
            return Err(SkillToolFailure::skill_not_found(name));
        }
        if !summary.is_some_and(|skill| skill.invocation.model_invocable) {
            return Err(SkillToolFailure::skill_not_model_invocable(name));
        }
        let Some(skill) = self.skills.get(name, &lookup).await? else {
            return Err(SkillToolFailure::skill_not_found(name));
        };
        if !skill.invocation.model_invocable {
            return Err(SkillToolFailure::skill_not_model_invocable(name));
        }
        Ok(SkillToolOutput {
            name: skill.name,
            provider: skill.provider,
            resource_base: skill.resource_base,
            content: skill.content,
        })
    }

    /// Execute through the canonical output-validation and rendering boundary.
    pub async fn execute(
        &self,
        args: &Value,
        exec: &SkillToolExecutionContext,
    ) -> SkillToolExecutionResult {
        match self.execute_canonical(args, exec).await {
            Err(error) => SkillToolExecutionResult::failure(error),
            Ok(output) => {
                let violations = validate_skill_tool_output(&output);
                if violations.is_empty() {
                    SkillToolExecutionResult::success(output)
                } else {
                    SkillToolExecutionResult::failure(SkillToolFailure::invalid_output(
                        SKILL_TOOL_NAME,
                        violations,
                    ))
                }
            }
        }
    }
}

/// Runtime pair implementing both `agent/pre-step` listeners. The waterfall
/// integration must register `user_invocation_step` before `catalog_step`, so
/// invocation is the outer wrapper and its injected instruction lands after
/// catalog/background context.
pub struct ToolSkillRuntime {
    pub config: ResolvedConfig,
    pub skills: Arc<dyn SkillRegistryFacade>,
    pub working_directory: Arc<dyn WorkingDirectoryFacade>,
}

impl ToolSkillRuntime {
    pub fn new(
        config: ResolvedConfig,
        skills: Arc<dyn SkillRegistryFacade>,
        working_directory: Arc<dyn WorkingDirectoryFacade>,
    ) -> Self {
        Self {
            config,
            skills,
            working_directory,
        }
    }

    pub fn skill_tool(&self) -> SkillTool {
        SkillTool::new(
            self.skills.clone(),
            self.working_directory.clone(),
            &self.config,
        )
    }

    async fn lookup(
        &self,
        agent: &AgentScope,
        signal: &CancellationToken,
    ) -> Result<SkillLookup, SkillToolFailure> {
        Ok(SkillLookup {
            cwd: Some(self.working_directory.ensure(agent, signal).await?),
            signal: signal.clone(),
            scope: Some(agent.clone()),
        })
    }

    /// User-explicit skill invocation listener. It scans only the claimed user
    /// batch, never externally sourced or downstream-injected text, and
    /// appends rendered instructions after every already-resolved injection.
    pub async fn user_invocation_step(
        &self,
        decision: PreStepDecision,
        claimed_messages: &[UserMessage],
        agent: &AgentScope,
        signal: &CancellationToken,
    ) -> Result<PreStepDecision, PreStepFailure> {
        if decision.messages().is_none() {
            return Ok(decision);
        }
        let names = invoked_skill_names(claimed_messages)
            .into_iter()
            .filter(|name| !self.config.excluded_skills.contains(name))
            .collect::<Vec<_>>();
        if names.is_empty() {
            return Ok(decision);
        }
        signal.throw_if_aborted()?;
        let lookup = self.lookup(agent, signal).await?;
        let mut injections = Vec::new();
        for name in names {
            let skill = self.skills.get(&name, &lookup).await?;
            signal.throw_if_aborted()?;
            let Some(skill) = skill else {
                continue;
            };
            if !skill.invocation.user_invocable {
                continue;
            }
            let text = render_skill_content(&skill);
            injections.push(create_user_message(
                vec![ContentBlock::text(text)],
                serde_json::to_value(SkillInvocationSource::new(name))
                    .expect("skill invocation source is serializable"),
            ));
        }
        if injections.is_empty() {
            return Ok(decision);
        }
        Ok(decision.map_messages(|mut messages| {
            messages.extend(injections);
            messages
        }))
    }

    /// Durable catalog listener. `tool_visible` must be the result of an exact
    /// definition-identity comparison in the integrating tool registry, not a
    /// same-name lookup.
    pub async fn catalog_step(
        &self,
        decision: PreStepDecision,
        agent: &AgentScope,
        session: &dyn CatalogSessionView,
        tool_visible: bool,
        signal: &CancellationToken,
    ) -> Result<PreStepDecision, PreStepFailure> {
        if decision.messages().is_none() {
            return Ok(decision);
        }
        signal.throw_if_aborted()?;
        let snapshot = if tool_visible {
            let lookup = self.lookup(agent, signal).await?;
            self.skills.snapshot(&lookup).await?
        } else {
            SkillCatalogSnapshot {
                skills: Vec::new(),
                complete: true,
            }
        };
        signal.throw_if_aborted()?;
        let skills = snapshot
            .skills
            .iter()
            .filter(|skill| {
                skill.invocation.model_invocable
                    && !self.config.excluded_skills.contains(&skill.name)
            })
            .cloned()
            .collect::<Vec<_>>();
        let entries = catalog_source_entries(&skills, self.config.catalog_description_max_length);
        let incomplete = !snapshot.complete;
        let history = catalog_history(session)?;
        Ok(decision.map_messages(|messages| {
            plan_catalog_messages(&messages, &entries, incomplete, &history)
        }))
    }

    /// Compose the plugin's pair in their relative waterfall order after the
    /// downstream chain has resolved: catalog/background first, invoked bodies
    /// last. Other listeners remain integration-owned around this pair.
    pub async fn apply_owned_pre_step_pair(
        &self,
        decision: PreStepDecision,
        claimed_messages: &[UserMessage],
        agent: &AgentScope,
        session: &dyn CatalogSessionView,
        tool_visible: bool,
        signal: &CancellationToken,
    ) -> Result<PreStepDecision, PreStepFailure> {
        let with_catalog = self
            .catalog_step(decision, agent, session, tool_visible, signal)
            .await?;
        self.user_invocation_step(with_catalog, claimed_messages, agent, signal)
            .await
    }
}

// ---------------------------------------------------------------------------
// Plugin composition seam. This models the exact registrations performed by
// the TypeScript `apply`; the concrete Cordis tool registry, scoped identity
// comparison, event waterfall, and effect disposal are supplied by the host.
// ---------------------------------------------------------------------------

/// Continuation for the remainder of an `agent/pre-step` waterfall chain.
#[async_trait]
pub trait PreStepContinuation: Send + Sync {
    async fn next_decision(&self) -> Result<PreStepDecision, PreStepFailure>;
}

/// Model selection captured for the proposed step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct ModelSelection {
    pub provider: String,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
}

/// Input at one agent pre-step boundary.
pub struct AgentPreStepInput {
    pub agent: AgentScope,
    /// Claimed batch carried by the original waterfall payload. User-explicit
    /// invocation scans this value, not downstream-injected messages.
    pub messages: Vec<UserMessage>,
    pub turn: u64,
    pub step: u64,
    pub model_selection: ModelSelection,
    pub session: Arc<dyn CatalogSessionView>,
    pub signal: CancellationToken,
}

/// One composable pre-step waterfall listener.
#[async_trait]
pub trait AgentPreStepListener: Send + Sync {
    async fn invoke(
        &self,
        input: &AgentPreStepInput,
        next: Arc<dyn PreStepContinuation>,
    ) -> Result<PreStepDecision, PreStepFailure>;
}

/// Opaque host-issued registration identity. Exact identity comparison is the
/// host registry's responsibility and must use definition identity, never a
/// same-name lookup.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ToolRegistrationToken(pub u64);

/// Opaque host-issued listener registration identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ListenerRegistrationToken(pub u64);

/// Host composition surface required by `apply`.
pub trait ToolSkillHost: Send + Sync {
    /// Register the exact `SkillTool` definition. Reverse-order teardown of
    /// registrations made through `apply` must remove catalog guidance first,
    /// matching Cordis effect ownership.
    fn register_tool(&self, tool: Arc<SkillTool>) -> Result<ToolRegistrationToken, String>;

    /// Whether the exact definition represented by `token` remains visible for
    /// `agent`. A scoped same-name shadow or restriction must return false.
    fn is_exact_tool_visible(&self, token: ToolRegistrationToken, agent: &AgentScope) -> bool;

    /// Append one waterfall listener in registration order.
    fn on_agent_pre_step(
        &self,
        listener: Arc<dyn AgentPreStepListener>,
    ) -> Result<ListenerRegistrationToken, String>;

    /// Remove one exact tool registration during rollback or reverse teardown.
    fn unregister_tool(&self, token: ToolRegistrationToken) -> bool;

    /// Remove one exact pre-step listener during rollback or reverse teardown.
    fn remove_agent_pre_step_listener(&self, token: ListenerRegistrationToken) -> bool;
}

struct UserInvocationPreStepListener {
    runtime: Arc<ToolSkillRuntime>,
}

#[async_trait]
impl AgentPreStepListener for UserInvocationPreStepListener {
    async fn invoke(
        &self,
        input: &AgentPreStepInput,
        next: Arc<dyn PreStepContinuation>,
    ) -> Result<PreStepDecision, PreStepFailure> {
        let decision = next.next_decision().await?;
        self.runtime
            .user_invocation_step(decision, &input.messages, &input.agent, &input.signal)
            .await
    }
}

struct CatalogPreStepListener {
    runtime: Arc<ToolSkillRuntime>,
    tool_token: ToolRegistrationToken,
    host: Weak<dyn ToolSkillHost>,
}

#[async_trait]
impl AgentPreStepListener for CatalogPreStepListener {
    async fn invoke(
        &self,
        input: &AgentPreStepInput,
        next: Arc<dyn PreStepContinuation>,
    ) -> Result<PreStepDecision, PreStepFailure> {
        let decision = next.next_decision().await?;
        let tool_visible = self
            .host
            .upgrade()
            .is_some_and(|host| host.is_exact_tool_visible(self.tool_token, &input.agent));
        self.runtime
            .catalog_step(
                decision,
                &input.agent,
                input.session.as_ref(),
                tool_visible,
                &input.signal,
            )
            .await
    }
}

/// Registered plugin pieces returned by [`apply`].
pub struct ToolSkillPluginRegistration {
    pub runtime: Arc<ToolSkillRuntime>,
    pub tool: Arc<SkillTool>,
    pub tool_registration: ToolRegistrationToken,
    pub invocation_listener_registration: ListenerRegistrationToken,
    pub catalog_listener_registration: ListenerRegistrationToken,
}

impl ToolSkillPluginRegistration {
    /// Dispose in Cordis reverse-registration order: catalog guidance,
    /// invocation guidance, then the tool definition.
    pub fn dispose(self, host: &dyn ToolSkillHost) {
        host.remove_agent_pre_step_listener(self.catalog_listener_registration);
        host.remove_agent_pre_step_listener(self.invocation_listener_registration);
        host.unregister_tool(self.tool_registration);
    }
}

/// Register the model-facing skill loader and its visibility-matched durable
/// session catalog. Registration order is deliberately the TypeScript order:
/// tool, user-invocation listener, then catalog listener. Because the first
/// waterfall listener is outermost, the catalog listener resolves first and
/// user-invoked instruction bodies are appended after all background context.
pub fn apply(
    host: Arc<dyn ToolSkillHost>,
    config: &Config,
    skills: Arc<dyn SkillRegistryFacade>,
    working_directory: Arc<dyn WorkingDirectoryFacade>,
) -> Result<ToolSkillPluginRegistration, String> {
    let resolved = resolve_config(config)?;
    let runtime = Arc::new(ToolSkillRuntime::new(resolved, skills, working_directory));
    let tool = Arc::new(runtime.skill_tool());
    let tool_registration = host.register_tool(tool.clone())?;
    let invocation_listener_registration =
        match host.on_agent_pre_step(Arc::new(UserInvocationPreStepListener {
            runtime: runtime.clone(),
        })) {
            Ok(token) => token,
            Err(error) => {
                host.unregister_tool(tool_registration);
                return Err(error);
            }
        };
    let catalog_listener_registration =
        match host.on_agent_pre_step(Arc::new(CatalogPreStepListener {
            runtime: runtime.clone(),
            tool_token: tool_registration,
            host: Arc::downgrade(&host),
        })) {
            Ok(token) => token,
            Err(error) => {
                host.remove_agent_pre_step_listener(invocation_listener_registration);
                host.unregister_tool(tool_registration);
                return Err(error);
            }
        };
    Ok(ToolSkillPluginRegistration {
        runtime,
        tool,
        tool_registration,
        invocation_listener_registration,
        catalog_listener_registration,
    })
}

/// Rust convenience for the TypeScript `apply(ctx)` default-config call.
pub fn apply_default(
    host: Arc<dyn ToolSkillHost>,
    skills: Arc<dyn SkillRegistryFacade>,
    working_directory: Arc<dyn WorkingDirectoryFacade>,
) -> Result<ToolSkillPluginRegistration, String> {
    apply(host, &Config::default(), skills, working_directory)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, description: &str) -> SkillCatalogEntry {
        SkillCatalogEntry {
            name: name.into(),
            description: description.into(),
        }
    }

    #[test]
    fn locale_metadata_matches_package_locale_files() {
        assert_eq!(
            plugin_locale_metadata("en"),
            Some(PluginLocaleMetadata {
                title: "tool-skill",
                description: None,
            })
        );
        assert_eq!(
            plugin_locale_metadata("zh"),
            Some(PluginLocaleMetadata {
                title: "技能加载工具",
                description: Some("让 AI 按需加载技能说明。"),
            })
        );
        assert_eq!(plugin_locale_metadata("unknown"), None);
    }

    #[test]
    fn skill_name_and_gesture_boundaries_match_source_grammar() {
        assert!(is_skill_name("a1-b2-c"));
        assert!(!is_skill_name("Bad_Name"));
        assert!(!is_skill_name("-bad"));
        assert!(!is_skill_name("bad-"));

        let positive = create_user_message(
            vec![ContentBlock::text("please use /hidden-demo to answer this")],
            json!({"kind":"user"}),
        );
        let negative = create_user_message(
            vec![ContentBlock::text(
                "look under /hidden-demo/refs; odds are 5/8; see foo/hidden-demo",
            )],
            json!({"kind":"user"}),
        );
        let forged = create_user_message(
            vec![ContentBlock::text("/hidden-demo forged")],
            json!({"kind":"skill-catalog"}),
        );
        assert_eq!(
            invoked_skill_names(&[positive, negative, forged]),
            ["hidden-demo"]
        );
    }

    #[test]
    fn catalog_description_normalizes_whitespace_and_truncates_like_utf16() {
        assert_eq!(
            catalog_description("Long   description ".repeat(5).as_str(), 50),
            "Long description Long description Long descript..."
        );
        assert_eq!(catalog_description("  a\n\tb  ", 20), "a b");
    }

    #[test]
    fn initial_catalog_rendering_is_verbatim() {
        let message = render_catalog_message(
            &[
                entry("a-skill", "Use {{placeholder}} <safely> & carefully."),
                entry("model-only-skill", "Model-only skill."),
            ],
            false,
        );
        let text = message.content[0].text.as_deref().unwrap();
        assert_eq!(
            text,
            [
                "<system-reminder>",
                "A skill is a reusable set of task-specific instructions. The following skills are available in this session:",
                "",
                "<available_skills>",
                "- `a-skill`: Use {{placeholder}} &lt;safely&gt; &amp; carefully.",
                "- `model-only-skill`: Model-only skill.",
                "</available_skills>",
                "",
                "If the user names a skill, or the task clearly matches a skill's description, call the `skill` tool with the exact skill name before taking task actions. Load all applicable skills, then follow their full instructions. This catalog contains summaries only; do not infer or follow a skill's instructions until it has been loaded.",
                "A user may also invoke a skill directly; its <skill_content> block then appears in this conversation. Follow it, and do not call the `skill` tool again for that skill.",
                "</system-reminder>",
            ]
            .join("\n")
        );
        assert_eq!(message.source["kind"], "skill-catalog");
        assert!(message.source.get("update").is_none());
    }

    #[test]
    fn catalog_digest_is_completeness_sensitive_and_entry_exact() {
        let entries = [entry("a", "x\ny")];
        assert_ne!(
            digest_catalog_entries(&entries, false),
            digest_catalog_entries(&entries, true)
        );
        assert_eq!(digest_catalog_entries(&entries, false).len(), 64);
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            digest_catalog_entries(&entries, false),
            "6f066a4f04cc355f8ca6975c37bac48aa7168359f779a86693d587c06ec53a8e"
        );
    }

    #[test]
    fn malformed_catalog_sources_are_unreadable() {
        for source in [
            json!({}),
            json!({"entries": null}),
            json!({"entries": "not-an-array"}),
            json!({"entries": [null]}),
            json!({"entries": [{"name":"x"}]}),
            json!({"entries": [{"description":"no name"}]}),
        ] {
            assert_eq!(read_catalog_entries(&source), None);
        }
    }

    #[test]
    fn catalog_planner_deduplicates_replaces_and_removes_stale_proposals() {
        let history = CatalogHistory::default();
        let entries = [entry("first-skill", "First skill")];
        let initial = render_catalog_message(&entries, false);
        assert_eq!(
            plan_catalog_messages(&[initial.clone()], &entries, false, &history),
            vec![initial.clone()]
        );

        let updated_entries = [
            entry("first-skill", "First skill"),
            entry("second-skill", "Second skill"),
        ];
        let companion = create_user_message(
            vec![ContentBlock::text("keep this message")],
            json!({"kind":"user"}),
        );
        let replaced = plan_catalog_messages(
            &[companion.clone(), initial.clone()],
            &updated_entries,
            false,
            &history,
        );
        assert_eq!(replaced[0], companion);
        assert_ne!(replaced[1].id, initial.id);
        assert!(
            replaced[1].content[0]
                .text
                .as_deref()
                .unwrap()
                .contains("second-skill")
        );

        let malformed = create_user_message(
            vec![ContentBlock::text("preserve unreadable claimed context")],
            json!({"kind":"skill-catalog","form":"catalog"}),
        );
        let stale = render_catalog_message(&[entry("stale-skill", "Stale skill")], false);
        assert_eq!(
            plan_catalog_messages(&[malformed.clone(), stale], &[], false, &history),
            vec![malformed]
        );
    }

    #[test]
    fn resource_hints_and_skill_content_render_verbatim() {
        let skill = SkillDefinition {
            path: None,
            name: "project-skill".into(),
            description: "Project skill".into(),
            when_to_use: None,
            invocation: SkillInvocationPolicy::default(),
            source: "runtime".into(),
            provider: "filesystem".into(),
            resource_base: Some(SkillResourceBase::directory(
                "/project/.dsh/skills/project-skill",
            )),
            content: "Project instructions.".into(),
            metadata: None,
        };
        assert_eq!(
            render_skill_content(&skill),
            [
                "<skill_content name=\"project-skill\">",
                "<skill_resources>",
                "Base directory for this skill: /project/.dsh/skills/project-skill",
                "Resolve relative paths mentioned by this skill against the base directory before using them. Load referenced resources only as needed.",
                "</skill_resources>",
                "",
                "<skill_instructions>",
                "Project instructions.",
                "</skill_instructions>",
                "</skill_content>",
            ]
            .join("\n")
        );
    }

    #[test]
    fn output_validation_rejects_unknown_resource_base_at_output_boundary() {
        let output = json!({
            "name":"rogue-resource-skill",
            "provider":"runtime",
            "resourceBase":{"kind":"future"},
            "content":"Rogue instructions."
        });
        let violations = validate_skill_tool_output_value(&output);
        assert_eq!(violations.len(), 1);
        assert!(violations[0].contains("value.resourceBase"));
        assert!(violations[0].contains("matched 0"));
    }

    #[test]
    fn config_validation_matches_startup_errors() {
        assert!(
            resolve_config(&Config {
                catalog_description_max_length: Some(2.0),
                excluded_skills: None,
            })
            .unwrap_err()
            .contains("greater than or equal to 3")
        );
        assert_eq!(
            resolve_config(&Config {
                catalog_description_max_length: None,
                excluded_skills: Some(vec!["bad/name".into()]),
            })
            .unwrap_err(),
            "invalid excluded skill name \"bad/name\""
        );
    }

    struct MemorySkills {
        summaries: Vec<SkillSummary>,
        definitions: std::collections::HashMap<String, Option<SkillDefinition>>,
        get_calls: std::sync::Mutex<Vec<String>>,
        lookups: std::sync::Mutex<Vec<SkillLookup>>,
        complete: bool,
    }

    impl MemorySkills {
        fn summary(
            name: &str,
            description: &str,
            model_invocable: bool,
            user_invocable: bool,
        ) -> SkillSummary {
            SkillSummary {
                path: None,
                name: name.into(),
                description: description.into(),
                when_to_use: None,
                invocation: SkillInvocationPolicy {
                    model_invocable,
                    user_invocable,
                },
                source: "runtime".into(),
                provider: "runtime".into(),
                resource_base: None,
            }
        }

        fn definition(summary: &SkillSummary, content: &str) -> SkillDefinition {
            SkillDefinition {
                path: summary.path.clone(),
                name: summary.name.clone(),
                description: summary.description.clone(),
                when_to_use: summary.when_to_use.clone(),
                invocation: summary.invocation,
                source: summary.source.clone(),
                provider: summary.provider.clone(),
                resource_base: summary.resource_base.clone(),
                content: content.into(),
                metadata: None,
            }
        }

        fn new(summaries: Vec<SkillSummary>, contents: &[(&str, &str)], complete: bool) -> Self {
            let definitions = summaries
                .iter()
                .map(|summary| {
                    (
                        summary.name.clone(),
                        contents.iter().find(|(name, _)| *name == summary.name).map(
                            |(_, content)| {
                                let mut definition = Self::definition(summary, content);
                                if summary.name == "policy-race-skill" {
                                    definition.invocation.model_invocable = false;
                                }
                                definition
                            },
                        ),
                    )
                })
                .collect();
            Self {
                summaries,
                definitions,
                get_calls: std::sync::Mutex::new(Vec::new()),
                lookups: std::sync::Mutex::new(Vec::new()),
                complete,
            }
        }
    }

    #[async_trait]
    impl SkillRegistryFacade for MemorySkills {
        async fn list(&self, lookup: &SkillLookup) -> Result<Vec<SkillSummary>, SkillToolFailure> {
            self.lookups.lock().unwrap().push(lookup.clone());
            Ok(self.summaries.clone())
        }

        async fn get(
            &self,
            name: &str,
            lookup: &SkillLookup,
        ) -> Result<Option<SkillDefinition>, SkillToolFailure> {
            self.lookups.lock().unwrap().push(lookup.clone());
            self.get_calls.lock().unwrap().push(name.to_owned());
            Ok(self.definitions.get(name).cloned().unwrap_or(None))
        }

        async fn snapshot(
            &self,
            lookup: &SkillLookup,
        ) -> Result<SkillCatalogSnapshot, SkillToolFailure> {
            self.lookups.lock().unwrap().push(lookup.clone());
            Ok(SkillCatalogSnapshot {
                skills: self.summaries.clone(),
                complete: self.complete,
            })
        }
    }

    struct MemoryWorkingDirectory {
        calls: std::sync::Mutex<Vec<AgentScope>>,
    }

    #[async_trait]
    impl WorkingDirectoryFacade for MemoryWorkingDirectory {
        async fn ensure(
            &self,
            agent: &AgentScope,
            _signal: &CancellationToken,
        ) -> Result<String, SkillToolFailure> {
            self.calls.lock().unwrap().push(agent.clone());
            Ok("/workspace/project".into())
        }
    }

    fn runtime() -> (
        Arc<ToolSkillRuntime>,
        Arc<MemorySkills>,
        Arc<MemoryWorkingDirectory>,
    ) {
        let summaries = vec![
            MemorySkills::summary("ordinary-skill", "Ordinary skill", true, true),
            MemorySkills::summary("user-only-skill", "User-only skill", false, true),
            MemorySkills::summary("policy-race-skill", "Policy race skill", true, true),
            MemorySkills::summary("vanishing-skill", "Vanishing skill", true, true),
        ];
        let mut definitions = vec![
            ("ordinary-skill", "Ordinary instructions."),
            ("user-only-skill", "User-only instructions."),
            ("policy-race-skill", "Instructions must not be disclosed."),
        ];
        let skills = Arc::new(MemorySkills::new(summaries, &definitions, true));
        definitions.clear();
        let working = Arc::new(MemoryWorkingDirectory {
            calls: std::sync::Mutex::new(Vec::new()),
        });
        let runtime = Arc::new(ToolSkillRuntime::new(
            ResolvedConfig {
                catalog_description_max_length: DEFAULT_CATALOG_DESCRIPTION_MAX_LENGTH,
                excluded_skills: HashSet::new(),
            },
            skills.clone(),
            working.clone(),
        ));
        (runtime, skills, working)
    }

    fn block_on<T>(future: impl std::future::Future<Output = T>) -> T {
        dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(future)
    }

    #[test]
    fn skill_tool_checks_policy_before_loading_and_rechecks_loaded_definition() {
        block_on(async {
            let (runtime, skills, working) = runtime();
            let tool = runtime.skill_tool();
            let exec = SkillToolExecutionContext {
                agent: Some(AgentScope("agent-1".into())),
                signal: CancellationToken::default(),
            };

            let denied = tool
                .execute(&json!({"name":"user-only-skill"}), &exec)
                .await;
            assert!(denied.is_error);
            assert_eq!(
                denied
                    .error
                    .as_ref()
                    .and_then(|error| error.info.as_ref())
                    .map(|info| info.code.as_str()),
                Some("SKILL_NOT_MODEL_INVOCABLE")
            );
            assert_eq!(
                denied.content[0].text.as_deref(),
                Some("Error: skill \"user-only-skill\" is not available for model invocation")
            );
            assert!(skills.get_calls.lock().unwrap().is_empty());

            let raced = tool
                .execute(&json!({"name":"policy-race-skill"}), &exec)
                .await;
            assert_eq!(
                raced
                    .error
                    .as_ref()
                    .and_then(|error| error.info.as_ref())
                    .map(|info| info.code.as_str()),
                Some("SKILL_NOT_MODEL_INVOCABLE")
            );
            let vanished = tool
                .execute(&json!({"name":"vanishing-skill"}), &exec)
                .await;
            assert_eq!(
                vanished
                    .error
                    .as_ref()
                    .and_then(|error| error.info.as_ref())
                    .map(|info| info.code.as_str()),
                Some("SKILL_NOT_FOUND")
            );
            assert_eq!(
                skills.get_calls.lock().unwrap().as_slice(),
                ["policy-race-skill", "vanishing-skill"]
            );

            let success = tool.execute(&json!({"name":"ordinary-skill"}), &exec).await;
            assert!(!success.is_error);
            assert!(
                success.content[0]
                    .text
                    .as_deref()
                    .unwrap()
                    .contains("Ordinary instructions.")
            );
            assert_eq!(working.calls.lock().unwrap().len(), 4);
            assert!(
                skills
                    .lookups
                    .lock()
                    .unwrap()
                    .iter()
                    .all(|lookup| lookup.cwd.as_deref() == Some("/workspace/project")
                        && lookup.scope == Some(AgentScope("agent-1".into())))
            );
        });
    }

    #[test]
    fn skill_tool_rejects_invalid_unknown_and_excluded_names_exactly() {
        block_on(async {
            let (runtime, _, _) = runtime();
            let tool = SkillTool::new(
                runtime.skills.clone(),
                runtime.working_directory.clone(),
                &ResolvedConfig {
                    catalog_description_max_length: DEFAULT_CATALOG_DESCRIPTION_MAX_LENGTH,
                    excluded_skills: HashSet::from(["ordinary-skill".to_owned()]),
                },
            );
            let exec = SkillToolExecutionContext {
                agent: None,
                signal: CancellationToken::default(),
            };
            let invalid = tool.execute(&json!({"name":"Bad_Name"}), &exec).await;
            assert_eq!(
                invalid.error,
                Some(SkillToolExecutionError {
                    message: "invalid arguments: invalid skill name \"Bad_Name\"".into(),
                    info: Some(ToolErrorInfo {
                        name: "ToolArgsError".into(),
                        code: "INVALID_ARGS".into(),
                    }),
                })
            );
            let unknown = tool.execute(&json!({"name":"missing"}), &exec).await;
            assert_eq!(
                unknown
                    .error
                    .as_ref()
                    .and_then(|error| error.info.as_ref())
                    .map(|info| info.code.as_str()),
                Some("SKILL_NOT_FOUND")
            );
            let excluded = tool.execute(&json!({"name":"ordinary-skill"}), &exec).await;
            assert_eq!(
                excluded
                    .error
                    .as_ref()
                    .and_then(|error| error.info.as_ref())
                    .map(|info| info.code.as_str()),
                Some("SKILL_NOT_FOUND")
            );
        });
    }

    struct MemoryHost {
        actions: std::sync::Mutex<Vec<String>>,
    }

    impl ToolSkillHost for MemoryHost {
        fn register_tool(&self, _tool: Arc<SkillTool>) -> Result<ToolRegistrationToken, String> {
            self.actions.lock().unwrap().push("register-tool".into());
            Ok(ToolRegistrationToken(1))
        }

        fn is_exact_tool_visible(
            &self,
            _token: ToolRegistrationToken,
            _agent: &AgentScope,
        ) -> bool {
            true
        }

        fn on_agent_pre_step(
            &self,
            _listener: Arc<dyn AgentPreStepListener>,
        ) -> Result<ListenerRegistrationToken, String> {
            let mut actions = self.actions.lock().unwrap();
            let token = actions.len() as u64;
            actions.push(format!("register-listener-{token}"));
            Ok(ListenerRegistrationToken(token))
        }

        fn unregister_tool(&self, _token: ToolRegistrationToken) -> bool {
            self.actions.lock().unwrap().push("remove-tool".into());
            true
        }

        fn remove_agent_pre_step_listener(&self, token: ListenerRegistrationToken) -> bool {
            self.actions
                .lock()
                .unwrap()
                .push(format!("remove-listener-{}", token.0));
            true
        }
    }

    #[test]
    fn apply_registers_in_source_order_and_disposes_in_reverse_order() {
        let (runtime, _, _) = runtime();
        let host = Arc::new(MemoryHost {
            actions: std::sync::Mutex::new(Vec::new()),
        });
        let registration = apply(
            host.clone(),
            &Config::default(),
            runtime.skills.clone(),
            runtime.working_directory.clone(),
        )
        .unwrap();
        assert_eq!(
            host.actions.lock().unwrap().as_slice(),
            [
                "register-tool",
                "register-listener-1",
                "register-listener-2"
            ]
        );
        registration.dispose(host.as_ref());
        assert_eq!(
            host.actions.lock().unwrap().as_slice(),
            [
                "register-tool",
                "register-listener-1",
                "register-listener-2",
                "remove-listener-2",
                "remove-listener-1",
                "remove-tool"
            ]
        );
    }

    struct MemorySession {
        events: Vec<Option<CatalogSessionEvent>>,
        visible: HashSet<u64>,
    }

    impl CatalogSessionView for MemorySession {
        fn len(&self) -> usize {
            self.events.len()
        }

        fn event_at(&self, index: usize) -> Option<CatalogSessionEvent> {
            self.events.get(index).cloned().unwrap_or(None)
        }

        fn visible_nodes(&self) -> HashSet<u64> {
            self.visible.clone()
        }
    }

    fn session_with_events(events: Vec<Option<CatalogSessionEvent>>) -> MemorySession {
        MemorySession {
            visible: events.iter().flatten().map(|event| event.seq).collect(),
            events,
        }
    }

    #[test]
    fn catalog_history_uses_latest_visible_readable_catalog_and_rejects_missing_events() {
        let catalog = render_catalog_message(&[entry("old-skill", "Old skill")], false);
        let data = serde_json::to_value(&catalog).unwrap();
        let session = session_with_events(vec![
            Some(CatalogSessionEvent {
                kind: "turn/start".into(),
                seq: 0,
                data: json!({}),
            }),
            Some(CatalogSessionEvent {
                kind: "user/message".into(),
                seq: 1,
                data,
            }),
        ]);
        let history = catalog_history(&session).unwrap();
        assert!(history.published);
        assert_eq!(
            history.visible_digest,
            Some(digest_catalog_entries(
                &[entry("old-skill", "Old skill")],
                false
            ))
        );

        let missing = MemorySession {
            events: vec![
                Some(CatalogSessionEvent {
                    kind: "turn/start".into(),
                    seq: 0,
                    data: json!({}),
                }),
                None,
            ],
            visible: HashSet::new(),
        };
        assert_eq!(
            catalog_history(&missing).unwrap_err().to_string(),
            "skill catalog cannot read seq 1 below the current Session length"
        );
    }

    #[test]
    fn owned_pre_step_pair_places_catalog_before_user_invoked_instructions() {
        block_on(async {
            let (runtime, _, _) = runtime();
            let session = MemorySession {
                events: Vec::new(),
                visible: HashSet::new(),
            };
            let gesture = create_user_message(
                vec![ContentBlock::text("/ordinary-skill go")],
                json!({"kind":"user"}),
            );
            let decision = runtime
                .apply_owned_pre_step_pair(
                    PreStepDecision::enter(vec![gesture.clone()]),
                    &[gesture],
                    &AgentScope("agent-1".into()),
                    &session,
                    true,
                    &CancellationToken::default(),
                )
                .await
                .unwrap();
            let PreStepDecision::Enter { messages, .. } = decision else {
                panic!("expected enter decision")
            };
            assert_eq!(messages.len(), 3);
            assert_eq!(messages[0].source["kind"], "user");
            assert_eq!(messages[1].source["kind"], "skill-catalog");
            assert_eq!(messages[2].source["kind"], "skill-invocation");
            assert!(
                messages[2].content[0]
                    .text
                    .as_deref()
                    .unwrap()
                    .contains("<skill_content name=\"ordinary-skill\">")
            );
        });
    }

    #[test]
    fn javascript_whitespace_edge_is_exact_for_gestures_and_descriptions() {
        // U+0085 is Rust/Unicode whitespace but not JavaScript `\s`.
        let message = create_user_message(
            vec![ContentBlock::text("x\u{85}/ordinary-skill y")],
            json!({"kind":"user"}),
        );
        assert!(invoked_skill_names(&[message]).is_empty());
        assert_eq!(catalog_description("a\u{85}b", 20), "a\u{85}b");
        assert_eq!(catalog_description("a\u{a0}b", 20), "a b");
    }
}
