//! A listed catalog: version gating, this build's model knowledge, and deployment overrides.
//!
//! Rust migration of `packages/llm/llm-deepseek/src/listed-catalog.ts`.
//! Override validation runs the same checks as `config.rs` catalog resolution
//! because the oracle re-enters `resolveAdapterOptions` for each merged entry.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use dsh_llm_llm::units::u085a::{LlmError, LlmModelBadge, ModelModality, ToolUpdate};

use super::listing::{ClientRequirement, ListedBadge, ListedCapabilities, ListingEntry};
use super::request_pricing::MAX_IMAGE_BYTES;
use super::types::{DeepSeekCatalogModel, ImagePixelBudget};

/// Field overrides for one model; unset fields and empty lists inherit the underlying entry.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ModelOverride {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context_window: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_modalities: Option<Vec<ModelModality>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image_pixel_budget: Option<ImagePixelBudget>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image_target_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub system_prompt_update: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_update: Option<ToolUpdate>,
}

/// Why this build refuses one listed model before network I/O.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CatalogRefusal {
    UpgradeRequired { required_version: String },
    Unsupported,
}

/// Inputs of one catalog resolution.
pub struct ListedCatalogInput<'a> {
    /// Entries of the last successful listing, or `None` before one succeeds.
    pub listing: Option<&'a [ListingEntry]>,
    /// Validated models this build supports, carrying its client-side knowledge.
    pub supported: &'a [DeepSeekCatalogModel],
    /// Overrides by model id, holding only the fields each one declares.
    pub overrides: &'a HashMap<String, ModelOverride>,
    /// Route output cap that a listed output capability bounds.
    pub route_max_tokens: u64,
    /// This build's semantic version.
    pub client_version: &'a str,
}

/// One resolved listed catalog.
#[derive(Clone, Debug, Default)]
pub struct ListedCatalog {
    /// Selectable models in listing order, or this build's models when no listing succeeded.
    pub offered: Vec<DeepSeekCatalogModel>,
    /// Entries request resolution consults: offered models, then supported models the listing does not offer.
    pub resolution: Vec<DeepSeekCatalogModel>,
    /// Listed models refused before network I/O, by id.
    pub refusals: HashMap<String, CatalogRefusal>,
    /// Listed badges of offered models, by id.
    pub badges: HashMap<String, LlmModelBadge>,
    /// Listing entries hidden because their declarations are unreadable or unusable,
    /// and offered models whose badge is dropped.
    pub problems: Vec<String>,
    /// Configuration diagnostics for `modelOverrides`.
    pub override_errors: Vec<String>,
}

/// Replace fields of an entry; a text-only result drops the image limits it inherited.
fn layered(model: &DeepSeekCatalogModel, layer: &ModelOverride) -> DeepSeekCatalogModel {
    let mut merged = model.clone();
    if let Some(name) = &layer.name {
        merged.name = Some(name.clone());
    }
    if let Some(description) = &layer.description {
        merged.description = Some(description.clone());
    }
    if let Some(context_window) = layer.context_window {
        merged.context_window = Some(context_window);
    }
    if let Some(max_tokens) = layer.max_tokens {
        merged.max_tokens = Some(max_tokens);
    }
    if let Some(input_modalities) = &layer.input_modalities {
        if !input_modalities.is_empty() {
            merged.input_modalities = Some(input_modalities.clone());
        }
    }
    if let Some(image_pixel_budget) = layer.image_pixel_budget {
        merged.image_pixel_budget = Some(image_pixel_budget);
    }
    if let Some(image_target_bytes) = layer.image_target_bytes {
        merged.image_target_bytes = Some(image_target_bytes);
    }
    if let Some(system_prompt_update) = &layer.system_prompt_update {
        merged.system_prompt_update = Some(system_prompt_update.clone());
    }
    if let Some(tool_update) = layer.tool_update {
        merged.tool_update = Some(tool_update);
    }
    let image_capable = merged
        .input_modalities
        .as_ref()
        .is_some_and(|modalities| modalities.contains(&ModelModality::Image));
    if !image_capable {
        if layer.image_pixel_budget.is_none() {
            merged.image_pixel_budget = None;
        }
        if layer.image_target_bytes.is_none() {
            merged.image_target_bytes = None;
        }
    }
    merged
}

/// Layer one usable listing entry over this build's entry for the same id; a declared
/// `leading-only` mode removes the inherited one.
fn listed(
    base: &DeepSeekCatalogModel,
    entry: &ListingEntry,
    facts: &super::listing::ListedFacts,
    route_max_tokens: u64,
) -> DeepSeekCatalogModel {
    let mut inherited = base.clone();
    inherited.system_prompt_update = None;
    inherited.tool_update = None;
    if facts.system_prompt_update.as_deref() != Some("leading-only") {
        inherited.system_prompt_update = base.system_prompt_update.clone();
    }
    if facts.tool_update.as_deref() != Some("leading-only") {
        inherited.tool_update = base.tool_update;
    }
    let mut layer = ModelOverride {
        input_modalities: Some(facts.input_modalities.clone()),
        ..ModelOverride::default()
    };
    if let Some(name) = &entry.name {
        layer.name = Some(name.clone());
    }
    if let Some(context_window) = facts.context_window {
        layer.context_window = Some(context_window);
    }
    if let Some(max_output_tokens) = facts.max_output_tokens {
        layer.max_tokens = Some(route_max_tokens.min(max_output_tokens));
    }
    if facts.system_prompt_update.as_deref() == Some("in-history") {
        layer.system_prompt_update = Some("in-history".into());
    }
    if let Some(tool_update) = &facts.tool_update {
        if tool_update != "leading-only" {
            layer.tool_update = match tool_update.as_str() {
                "in-history" => Some(ToolUpdate::InHistory),
                "addition-only" => Some(ToolUpdate::AdditionOnly),
                _ => None,
            };
        }
    }
    layered(&inherited, &layer)
}

fn gate_of(
    entry: &ListingEntry,
    known: bool,
    client_version: &str,
    problems: &mut Vec<String>,
) -> Option<CatalogRefusal> {
    match &entry.requirement {
        ClientRequirement::None => {
            if known {
                None
            } else {
                Some(CatalogRefusal::Unsupported)
            }
        }
        ClientRequirement::MinVersion { version } => {
            let Ok(required) = semver::Version::parse(version) else {
                problems.push(format!(
                    "model \"{}\" declares an unreadable client requirement",
                    entry.id
                ));
                return Some(CatalogRefusal::Unsupported);
            };
            let satisfies = semver::Version::parse(client_version)
                .map(|client| client >= required)
                .unwrap_or(false);
            if satisfies {
                None
            } else {
                Some(CatalogRefusal::UpgradeRequired {
                    required_version: version.clone(),
                })
            }
        }
        ClientRequirement::Invalid => {
            problems.push(format!(
                "model \"{}\" declares an unreadable client requirement",
                entry.id
            ));
            Some(CatalogRefusal::Unsupported)
        }
    }
}

/// Validate one merged catalog entry with the checks `resolveModels` applies,
/// in the oracle's exact message shapes. Typed construction already excludes
/// non-integer numbers; the dynamic rules remain.
fn validate_merged_model(model: &DeepSeekCatalogModel) -> Result<(), String> {
    if model.id.is_empty() {
        return Err("llm-deepseek: catalog model ids must be non-empty".into());
    }
    if model.name.as_deref() == Some("") {
        return Err(format!(
            "llm-deepseek: catalog model \"{}\" has an empty name",
            model.id
        ));
    }
    if model.context_window == Some(0) {
        return Err(format!(
            "llm-deepseek: catalog model \"{}\" contextWindow must be a positive integer",
            model.id
        ));
    }
    if model.max_tokens == Some(0) {
        return Err(format!(
            "llm-deepseek: catalog model \"{}\" maxTokens must be a positive integer",
            model.id
        ));
    }
    let modalities = model
        .input_modalities
        .clone()
        .unwrap_or_else(|| vec![ModelModality::Text]);
    if modalities.is_empty() {
        return Err(format!(
            "llm-deepseek: catalog model \"{}\" inputModalities must not be empty",
            model.id
        ));
    }
    {
        let mut unique = HashSet::new();
        if modalities.iter().any(|modality| !unique.insert(modality)) {
            return Err(format!(
                "llm-deepseek: catalog model \"{}\" inputModalities must not contain duplicates",
                model.id
            ));
        }
    }
    let has_image = modalities.contains(&ModelModality::Image);
    if !has_image && (model.image_pixel_budget.is_some() || model.image_target_bytes.is_some()) {
        return Err(format!(
            "llm-deepseek: text-only catalog model \"{}\" cannot declare image request limits",
            model.id
        ));
    }
    if let Some(target) = model.image_target_bytes {
        if target == 0 || target > MAX_IMAGE_BYTES {
            return Err(format!(
                "llm-deepseek: catalog model \"{}\" imageTargetBytes must be a positive safe integer no greater than 32 MiB",
                model.id
            ));
        }
    }
    if let Some(update) = &model.system_prompt_update {
        if update != "in-history" {
            return Err(format!(
                "llm-deepseek: catalog model \"{}\" systemPromptUpdate must be \"in-history\" when present",
                model.id
            ));
        }
    }
    Ok(())
}

/// Apply resolution-time defaults exactly as `resolveModels` does: modality
/// inheritance and the image target default for image-capable entries.
fn resolve_entry_defaults(mut model: DeepSeekCatalogModel) -> DeepSeekCatalogModel {
    if model.input_modalities.is_none() {
        model.input_modalities = Some(vec![ModelModality::Text]);
    }
    let has_image = model
        .input_modalities
        .as_ref()
        .is_some_and(|modalities| modalities.contains(&ModelModality::Image));
    if has_image && model.image_target_bytes.is_none() {
        model.image_target_bytes = Some(super::request_pricing::DEFAULT_REQUEST_IMAGE_TARGET_BYTES);
    }
    if !has_image {
        model.image_pixel_budget = None;
        model.image_target_bytes = None;
    }
    model
}

/// Resolve a route's catalog from its listing.
pub fn resolve_listed_catalog(input: &ListedCatalogInput<'_>) -> Result<ListedCatalog, String> {
    let supported: HashMap<&str, &DeepSeekCatalogModel> = input
        .supported
        .iter()
        .map(|model| (model.id.as_str(), model))
        .collect();
    let mut problems: Vec<String> = Vec::new();
    let mut override_errors: Vec<String> = Vec::new();
    let with_override =
        |model: &DeepSeekCatalogModel, override_errors: &mut Vec<String>| -> DeepSeekCatalogModel {
            let Some(layer) = input.overrides.get(&model.id) else {
                return model.clone();
            };
            let candidate = layered(model, layer);
            if let Err(error) = validate_merged_model(&candidate) {
                override_errors.push(format!(
                    "modelOverrides.{} does not apply ({error})",
                    model.id
                ));
                return model.clone();
            }
            candidate
        };
    if input.listing.is_none() {
        let mut resolution = Vec::new();
        for model in input.supported {
            let merged = with_override(model, &mut override_errors);
            validate_merged_model(&merged)?;
            resolution.push(resolve_entry_defaults(merged));
        }
        return Ok(ListedCatalog {
            offered: resolution.clone(),
            resolution,
            refusals: HashMap::new(),
            badges: HashMap::new(),
            problems,
            override_errors,
        });
    }
    let listing = input.listing.unwrap_or(&[]);
    let mut offered: Vec<DeepSeekCatalogModel> = Vec::new();
    let mut refusals: HashMap<String, CatalogRefusal> = HashMap::new();
    let mut badges: HashMap<String, LlmModelBadge> = HashMap::new();
    for entry in listing {
        if let Some(refusal) = gate_of(
            entry,
            supported.contains_key(entry.id.as_str()),
            input.client_version,
            &mut problems,
        ) {
            refusals.insert(entry.id.clone(), refusal);
            continue;
        }
        let facts = match &entry.capabilities {
            ListedCapabilities::Usable { facts, .. } => facts.clone(),
            ListedCapabilities::Unusable { reason, .. } => {
                problems.push(format!("model \"{}\" {reason}", entry.id));
                refusals.insert(entry.id.clone(), CatalogRefusal::Unsupported);
                continue;
            }
        };
        let fallback = DeepSeekCatalogModel {
            id: entry.id.clone(),
            ..deepseek_catalog_model_empty()
        };
        let base = supported
            .get(entry.id.as_str())
            .copied()
            .unwrap_or(&fallback);
        let merged = with_override(
            &listed(base, entry, &facts, input.route_max_tokens),
            &mut override_errors,
        );
        offered.push(merged);
        match &entry.badge {
            None => {}
            Some(ListedBadge::Badge { badge, .. }) => {
                badges.insert(entry.id.clone(), badge.clone());
            }
            Some(ListedBadge::Invalid { reason, .. }) => {
                problems.push(format!("model \"{}\" shows no badge: {reason}", entry.id));
            }
        }
    }
    let offered_ids: HashSet<&str> = offered.iter().map(|model| model.id.as_str()).collect();
    let listed_ids: HashSet<&str> = listing.iter().map(|entry| entry.id.as_str()).collect();
    for id in input.overrides.keys() {
        if !listed_ids.contains(id.as_str()) && !supported.contains_key(id.as_str()) {
            override_errors.push(format!(
                "modelOverrides names \"{id}\", which neither the model listing nor the built-in catalog describes"
            ));
        }
    }
    let mut resolution = Vec::new();
    for model in &offered {
        validate_merged_model(model)?;
        resolution.push(resolve_entry_defaults(model.clone()));
    }
    for model in input.supported {
        if !offered_ids.contains(model.id.as_str()) {
            let merged = with_override(model, &mut override_errors);
            validate_merged_model(&merged)?;
            resolution.push(resolve_entry_defaults(merged));
        }
    }
    let offered: Vec<DeepSeekCatalogModel> =
        resolution.iter().take(offered.len()).cloned().collect();
    Ok(ListedCatalog {
        offered,
        resolution,
        refusals,
        badges,
        problems,
        override_errors,
    })
}

fn deepseek_catalog_model_empty() -> DeepSeekCatalogModel {
    DeepSeekCatalogModel {
        id: String::new(),
        name: None,
        description: None,
        context_window: None,
        max_tokens: None,
        input_modalities: None,
        image_pixel_budget: None,
        image_target_bytes: None,
        system_prompt_update: None,
        tool_update: None,
    }
}

/// Refuse a listed model this build cannot serve, before any network I/O.
pub fn refuse_listed_model(
    model: &str,
    refusal: Option<&CatalogRefusal>,
    client_version: &str,
) -> Result<(), LlmError> {
    match refusal {
        None => Ok(()),
        Some(CatalogRefusal::UpgradeRequired { required_version }) => Err(LlmError::new(
            format!(
                "DeepSeek model \"{model}\" requires DeepSeek Harness {required_version} or later; current version is {client_version}"
            ),
            "CLIENT_UPGRADE_REQUIRED",
        )),
        Some(CatalogRefusal::Unsupported) => Err(LlmError::new(
            format!(
                "DeepSeek model \"{model}\" is not supported by DeepSeek Harness; current version is {client_version}"
            ),
            "MODEL_UNSUPPORTED",
        )),
    }
}
