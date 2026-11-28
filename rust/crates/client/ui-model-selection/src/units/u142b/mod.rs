//! Native model catalog and per-session model-selection state.
//!
//! The composer seat and `/model` popup deliberately share one directory model.
//! This unit owns the catalog lifecycle, retained reasoning metadata, durable
//! selection projection merge, latest-selection-wins settlement, provider order,
//! and the searchable two-pane menu projection used by the GPUI view.

use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_ui_prelude::async_trait;

/// Complete model selection for one Session.
#[derive(Clone, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
pub struct ModelSelection {
    /// Provider route id.
    pub provider: String,
    /// Provider-owned model id.
    pub model: String,
    /// Optional adapter-owned reasoning effort.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
}

/// One adapter-owned reasoning effort for an exact model route.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ModelReasoningEffort {
    /// Effort id sent to the provider.
    pub id: String,
    /// Localized/display name supplied by the provider.
    pub name: String,
    /// Optional explanation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// Selectable reasoning metadata for one exact model route.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ModelReasoning {
    /// Selectable effort levels.
    pub efforts: Vec<ModelReasoningEffort>,
    /// Provider default effort id; absent means no explicit default is sent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_effort: Option<String>,
}

/// Provider-authored label shown beside a model name; display data only.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct LlmModelBadge {
    /// Literal or per-locale text map.
    pub text: BTreeMap<String, String>,
    /// Optional tone token.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tone: Option<String>,
}

/// One model displayed inside its provider group.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ModelCatalogModel {
    /// Provider-owned model id.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Optional description.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Reasoning metadata.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<ModelReasoning>,
    /// Optional provider-authored badge.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub badge: Option<LlmModelBadge>,
}

/// One provider and its successfully loaded model catalog.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ModelProviderGroup {
    /// Provider route id.
    pub id: String,
    /// Provider display name.
    pub name: String,
    /// Catalog models in provider order.
    pub models: Vec<ModelCatalogModel>,
}

/// One provider whose catalog lookup failed.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ModelCatalogFailure {
    /// Provider route id.
    pub id: String,
    /// Provider display name.
    pub name: String,
    /// Failure text.
    pub message: String,
}

/// Host-generation model catalog and default for unconfigured sessions.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ModelCatalog {
    /// Default selection.
    pub default: ModelSelection,
    /// Provider routes with at least one available catalog model.
    pub routable_providers: Vec<String>,
    /// Successfully loaded groups.
    pub groups: Vec<ModelProviderGroup>,
    /// Provider-local failures.
    pub failures: Vec<ModelCatalogFailure>,
}

/// Catalog load status.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LoadStatus {
    /// No load requested or invalidated.
    Idle,
    /// Load in flight.
    Loading,
    /// Catalog ready.
    Ready,
    /// Load failed.
    Error,
}

/// Observable lifecycle of the shared model catalog.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ModelCatalogState {
    /// Last good catalog value.
    pub value: Option<ModelCatalog>,
    /// Lifecycle.
    pub status: LoadStatus,
    /// Failure text.
    pub error: Option<String>,
}

impl Default for ModelCatalogState {
    fn default() -> Self {
        Self {
            value: None,
            status: LoadStatus::Idle,
            error: None,
        }
    }
}

/// Host catalog transport facade.
#[async_trait(?Send)]
pub trait ModelCatalogProvider {
    /// Fetch the current Host generation's catalog.
    async fn model_catalog(&self) -> Result<ModelCatalog, String>;
}

/// Loads and caches one Host-generation model catalog. Rust cancellation of a
/// dropped load future replaces the TypeScript AbortSignal path.
pub struct ModelCatalogDirectory {
    state: ModelCatalogState,
    reasoning: HashMap<(String, String), ModelReasoning>,
    generation: u64,
    provider: Rc<dyn ModelCatalogProvider>,
}

impl ModelCatalogDirectory {
    /// Construct a directory over the provider facade.
    pub fn new(provider: Rc<dyn ModelCatalogProvider>) -> Self {
        Self {
            state: ModelCatalogState::default(),
            reasoning: HashMap::new(),
            generation: 0,
            provider,
        }
    }

    /// Current catalog state.
    pub fn state(&self) -> &ModelCatalogState {
        &self.state
    }

    /// Last advertised reasoning metadata, including unavailable models.
    pub fn reasoning_for(&self, selection: &ModelSelection) -> Option<&ModelReasoning> {
        self.reasoning
            .get(&(selection.provider.clone(), selection.model.clone()))
    }

    /// Return the current generation's catalog. A ready value is reused;
    /// callers in GPUI ordinarily share the one spawned load for a generation.
    pub async fn load(&mut self) -> Result<ModelCatalog, String> {
        if self.state.status == LoadStatus::Ready
            && let Some(value) = &self.state.value
        {
            return Ok(value.clone());
        }
        let generation = self.generation;
        self.state.status = LoadStatus::Loading;
        self.state.error = None;
        match self.provider.model_catalog().await {
            Ok(catalog) => {
                if generation == self.generation {
                    for group in &catalog.groups {
                        for model in &group.models {
                            if let Some(reasoning) = &model.reasoning {
                                self.reasoning.insert(
                                    (group.id.clone(), model.id.clone()),
                                    reasoning.clone(),
                                );
                            }
                        }
                    }
                    self.state = ModelCatalogState {
                        value: Some(catalog.clone()),
                        status: LoadStatus::Ready,
                        error: None,
                    };
                }
                Ok(catalog)
            }
            Err(error) => {
                if generation == self.generation {
                    self.state.status = LoadStatus::Error;
                    self.state.error = Some(error.clone());
                }
                Err(error)
            }
        }
    }

    /// Invalidate the loaded catalog; the next explicit menu read reloads it.
    pub fn invalidate(&mut self, clear: bool) {
        self.generation += 1;
        self.state = ModelCatalogState {
            value: if clear { None } else { self.state.value.take() },
            status: LoadStatus::Idle,
            error: None,
        };
    }

    /// Invalidate and reload after Host-side model input changes.
    pub async fn refresh(&mut self) -> Result<ModelCatalog, String> {
        self.invalidate(false);
        self.load().await
    }

    /// Clear Host-specific values and load the replacement Host generation.
    pub async fn reset_generation(&mut self) -> Result<ModelCatalog, String> {
        self.reasoning.clear();
        self.invalidate(true);
        self.load().await
    }
}

/// Directory lifecycle.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DirectoryStatus {
    /// No operation yet.
    Idle,
    /// Catalog loading.
    Loading,
    /// Ready.
    Ready,
    /// Selection in flight.
    Selecting,
    /// Catalog or selection error.
    Error,
}

/// Directory snapshot both selection entries render.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ModelDirectoryState {
    /// Saved selection, retained even when its provider/model leaves the catalog.
    pub current: Option<ModelSelection>,
    /// Saved effort caption retained when the selected model is unavailable.
    pub retained_effort: Option<String>,
    /// Whether current is present in the available catalog; None while unresolved.
    pub routable: Option<bool>,
    /// Successfully loaded provider groups.
    pub groups: Vec<ModelProviderGroup>,
    /// Provider-local failures.
    pub failures: Vec<ModelCatalogFailure>,
    /// Operation lifecycle.
    pub status: DirectoryStatus,
    /// Selection submitted by the latest select until it settles.
    pub pending: Option<ModelSelection>,
    /// Whole-request or selection failure text.
    pub error: Option<String>,
}

impl Default for ModelDirectoryState {
    fn default() -> Self {
        Self {
            current: None,
            retained_effort: None,
            routable: None,
            groups: Vec::new(),
            failures: Vec::new(),
            status: DirectoryStatus::Idle,
            pending: None,
            error: None,
        }
    }
}

/// Durable model-selection projection from Session history.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ModelSelectionProjection {
    /// Next selection to use, absent when the session follows the Host default.
    pub next: Option<ModelSelection>,
}

/// Selection transport facade.
#[async_trait(?Send)]
pub trait ModelSelectionTransport {
    /// Submit a complete provider/model/reasoning selection.
    async fn select_model(
        &self,
        session_id: &str,
        selection: &ModelSelection,
    ) -> Result<(), String>;
}

/// Product analytics sink.
pub type TrackProductEvent = Rc<dyn Fn(&str, BTreeMap<String, String>)>;

/// One session's shared directory controller. Latest selection operation wins;
/// an older response never overwrites newer state.
pub struct ModelDirectory {
    state: ModelDirectoryState,
    generation: u64,
    disposed: bool,
    session_id: String,
    transport: Rc<dyn ModelSelectionTransport>,
    available: Rc<dyn Fn() -> bool>,
    is_blank: Rc<dyn Fn() -> bool>,
    track: Option<TrackProductEvent>,
}

impl ModelDirectory {
    /// Construct a directory.
    pub fn new(
        session_id: impl Into<String>,
        transport: Rc<dyn ModelSelectionTransport>,
        available: impl Fn() -> bool + 'static,
        is_blank: impl Fn() -> bool + 'static,
        track: Option<TrackProductEvent>,
    ) -> Self {
        Self {
            state: ModelDirectoryState::default(),
            generation: 0,
            disposed: false,
            session_id: session_id.into(),
            transport,
            available: Rc::new(available),
            is_blank: Rc::new(is_blank),
            track,
        }
    }

    /// Current shared snapshot.
    pub fn state(&self) -> &ModelDirectoryState {
        &self.state
    }

    /// Merge the shared catalog and durable projection into the directory snapshot.
    pub fn sync_inputs(
        &mut self,
        catalog: &ModelCatalogDirectory,
        projection: Option<&ModelSelectionProjection>,
    ) {
        if self.disposed {
            return;
        }
        let catalog_state = catalog.state();
        let intended = projection
            .and_then(|projection| projection.next.clone())
            .or_else(|| {
                catalog_state
                    .value
                    .as_ref()
                    .map(|value| value.default.clone())
            });
        let reasoning = intended
            .as_ref()
            .and_then(|selection| catalog.reasoning_for(selection));
        let effort = intended
            .as_ref()
            .and_then(|selection| selection.reasoning_effort.clone())
            .or_else(|| reasoning.and_then(|reasoning| reasoning.default_effort.clone()));
        let retained_effort = effort.as_ref().map(|effort| {
            reasoning
                .and_then(|reasoning| reasoning.efforts.iter().find(|level| &level.id == effort))
                .map_or_else(|| effort.clone(), |level| level.name.clone())
        });
        if catalog_state.status != LoadStatus::Ready
            || catalog_state.value.is_none()
            || projection.is_none()
        {
            self.state = ModelDirectoryState {
                current: if catalog_state.value.is_none() {
                    None
                } else {
                    self.state.current.clone()
                },
                retained_effort,
                routable: None,
                groups: catalog_state
                    .value
                    .as_ref()
                    .map_or_else(Vec::new, |value| value.groups.clone()),
                failures: catalog_state
                    .value
                    .as_ref()
                    .map_or_else(Vec::new, |value| value.failures.clone()),
                status: if catalog_state.status == LoadStatus::Error {
                    DirectoryStatus::Error
                } else {
                    DirectoryStatus::Loading
                },
                pending: self.state.pending.clone(),
                error: catalog_state.error.clone(),
            };
            return;
        }
        let catalog_value = catalog_state.value.as_ref().expect("checked above");
        let selection = intended.expect("catalog default exists when ready");
        let routable = catalog_value.groups.iter().any(|group| {
            group.id == selection.provider
                && group.models.iter().any(|model| model.id == selection.model)
        });
        self.state = ModelDirectoryState {
            current: Some(selection),
            retained_effort,
            routable: Some(routable),
            groups: catalog_value.groups.clone(),
            failures: catalog_value.failures.clone(),
            status: if self.state.status == DirectoryStatus::Selecting {
                DirectoryStatus::Selecting
            } else {
                DirectoryStatus::Ready
            },
            pending: self.state.pending.clone(),
            error: None,
        };
    }

    /// Select a complete provider/model/reasoning selection.
    pub async fn select(
        &mut self,
        selection: ModelSelection,
        catalog: &ModelCatalogDirectory,
        projection: Option<&ModelSelectionProjection>,
    ) -> Result<(), String> {
        if !(self.available)() {
            return Err(
                "model selection is unavailable for addressed subagent sessions".to_string(),
            );
        }
        let previous = self.state.current.clone();
        let previous_effort = previous
            .as_ref()
            .and_then(|selection| selection.reasoning_effort.clone())
            .or_else(|| {
                previous
                    .as_ref()
                    .and_then(|selection| catalog.reasoning_for(selection))
                    .and_then(|reasoning| reasoning.default_effort.clone())
            });
        let next_effort = selection.reasoning_effort.clone().or_else(|| {
            catalog
                .reasoning_for(&selection)
                .and_then(|reasoning| reasoning.default_effort.clone())
        });
        self.generation += 1;
        let generation = self.generation;
        self.state.status = DirectoryStatus::Selecting;
        self.state.pending = Some(selection.clone());
        self.state.error = None;
        let result = self
            .transport
            .select_model(&self.session_id, &selection)
            .await;
        if self.disposed || generation != self.generation {
            return result;
        }
        if let Err(error) = result {
            self.state.status = DirectoryStatus::Error;
            self.state.pending = None;
            self.state.error = Some(error.clone());
            return Err(error);
        }
        if let Some(previous) = &previous {
            let from = format!("{}/{}", previous.provider, previous.model);
            let to = format!("{}/{}", selection.provider, selection.model);
            if let Some(track) = &self.track {
                let mut attributes = BTreeMap::new();
                if !(self.is_blank)() {
                    attributes.insert("session_id".into(), self.session_id.clone());
                }
                if from != to {
                    attributes.insert("switch_from".into(), from);
                    attributes.insert("switch_to".into(), to);
                    track("model_switch", attributes);
                } else if previous_effort != next_effort {
                    attributes.insert("model_name".into(), to);
                    attributes.insert(
                        "switch_from".into(),
                        previous_effort.unwrap_or_else(|| "default".into()),
                    );
                    attributes.insert(
                        "switch_to".into(),
                        next_effort.unwrap_or_else(|| "default".into()),
                    );
                    track("thinking_level_switch", attributes);
                }
            }
        }
        self.state.status = DirectoryStatus::Ready;
        self.state.pending = None;
        self.state.error = None;
        self.sync_inputs(catalog, projection);
        Ok(())
    }

    /// Invalidate an in-flight selection response from a previous Host generation.
    pub fn reset_connected(
        &mut self,
        catalog: &ModelCatalogDirectory,
        projection: Option<&ModelSelectionProjection>,
    ) {
        if self.disposed {
            return;
        }
        self.generation += 1;
        if self.state.status == DirectoryStatus::Selecting {
            self.state.status = DirectoryStatus::Idle;
        }
        self.state.pending = None;
        self.state.error = None;
        self.sync_inputs(catalog, projection);
    }

    /// Scope teardown: late settlements lose write access.
    pub fn dispose(&mut self) {
        self.disposed = true;
    }
}

/// Put account and official providers first while preserving every other relative order.
pub fn order_model_providers(groups: &[ModelProviderGroup]) -> Vec<ModelProviderGroup> {
    let rank = |id: &str| match id {
        "deepseek-account" => 0,
        "deepseek-official" => 1,
        _ => 2,
    };
    let mut copy = groups.to_vec();
    copy.sort_by_key(|group| rank(&group.id));
    copy
}

fn folded(text: &str) -> String {
    text.chars().flat_map(char::to_lowercase).collect()
}

fn subsequence(needle: &str, haystack: &str) -> bool {
    let mut rest = haystack.chars();
    needle
        .chars()
        .all(|ch| rest.by_ref().any(|candidate| candidate == ch))
}

fn model_score(query: &str, model: &ModelCatalogModel) -> Option<(u8, usize)> {
    if query.is_empty() {
        return Some((0, 0));
    }
    let query = folded(query);
    let name = folded(&model.name);
    let id = folded(&model.id);
    if name.starts_with(&query) || id.starts_with(&query) {
        return Some((0, 0));
    }
    if let Some(at) = name.find(&query).or_else(|| id.find(&query)) {
        return Some((1, at));
    }
    if subsequence(&query, &name) || subsequence(&query, &id) {
        return Some((2, model.name.len()));
    }
    model
        .description
        .as_ref()
        .and_then(|description| folded(description).find(&query))
        .map(|at| (3, at))
}

/// Filter one provider group by the model-menu search. Blank queries preserve
/// catalog order; nonblank matches rank prefix, substring position, ordered
/// subsequence, description hit, then catalog order.
pub fn filter_model_group(group: &ModelProviderGroup, query: &str) -> Vec<ModelCatalogModel> {
    let mut scored: Vec<_> = group
        .models
        .iter()
        .enumerate()
        .filter_map(|(index, model)| {
            model_score(query, model).map(|score| (index, score, model.clone()))
        })
        .collect();
    scored.sort_by(|(ai, (arank, aat), _), (bi, (brank, bat), _)| {
        arank.cmp(brank).then(aat.cmp(bat)).then(ai.cmp(bi))
    });
    scored.into_iter().map(|(_, _, model)| model).collect()
}

/// Which pane the model dropdown shows.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ModelMenuPane {
    /// Root Model/Effort row pair.
    Root,
    /// Drilled model list.
    Model,
    /// Drilled effort list.
    Effort,
    /// Plugin-owned detail pane.
    Detail {
        /// Slot registration key.
        key: String,
        /// Localized accessible title.
        title: String,
    },
}

/// Headless interactive state of the composer model dropdown.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ModelMenuState {
    /// Whether open.
    pub open: bool,
    /// Current pane.
    pub pane: ModelMenuPane,
    /// Model search query.
    pub query: String,
    /// Explicit keyboard highlight; absent derives current selection.
    pub highlighted_index: Option<usize>,
}

impl Default for ModelMenuState {
    fn default() -> Self {
        Self {
            open: false,
            pane: ModelMenuPane::Root,
            query: String::new(),
            highlighted_index: None,
        }
    }
}

impl ModelMenuState {
    /// Open using the TS behavior: no current choice drills directly to models,
    /// otherwise the root pane opens with an empty query.
    pub fn show(&mut self, has_current_choice: bool) {
        self.open = true;
        self.query.clear();
        self.highlighted_index = None;
        self.pane = if has_current_choice {
            ModelMenuPane::Root
        } else {
            ModelMenuPane::Model
        };
    }

    /// Drill into one list pane.
    pub fn drill(&mut self, pane: ModelMenuPane) {
        self.pane = pane;
        self.highlighted_index = None;
    }

    /// Escape/Shift+Tab leaves a drilled pane before closing the menu.
    pub fn back_or_close(&mut self) {
        if self.pane == ModelMenuPane::Root {
            self.open = false;
        } else {
            self.pane = ModelMenuPane::Root;
        }
        self.highlighted_index = None;
    }

    /// Change the query and reset explicit highlight.
    pub fn change_query(&mut self, query: impl Into<String>) {
        self.query = query.into();
        self.highlighted_index = None;
    }

    /// Close the menu.
    pub fn close(&mut self) {
        self.open = false;
        self.pane = ModelMenuPane::Root;
        self.query.clear();
        self.highlighted_index = None;
    }
}

/// Flat provider/model pair visible in the drilled model pane.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct VisibleModel {
    /// Provider id.
    pub provider: String,
    /// Model id.
    pub model: String,
}

/// Ordered provider groups after filtering empty groups away.
pub fn filtered_model_groups(
    groups: &[ModelProviderGroup],
    query: &str,
) -> Vec<(ModelProviderGroup, Vec<ModelCatalogModel>)> {
    order_model_providers(groups)
        .into_iter()
        .map(|group| {
            let models = filter_model_group(&group, query);
            (group, models)
        })
        .filter(|(_, models)| !models.is_empty())
        .collect()
}

/// Flatten visible groups in display order.
pub fn visible_models(
    groups: &[(ModelProviderGroup, Vec<ModelCatalogModel>)],
) -> Vec<VisibleModel> {
    groups
        .iter()
        .flat_map(|(group, models)| {
            models.iter().map(|model| VisibleModel {
                provider: group.id.clone(),
                model: model.id.clone(),
            })
        })
        .collect()
}

/// Resolve the active model row exactly as the view does: explicit highlight,
/// otherwise current selection, clamped to the visible list.
pub fn active_model_index(
    visible: &[VisibleModel],
    current: Option<&ModelSelection>,
    highlighted: Option<usize>,
) -> Option<usize> {
    if visible.is_empty() {
        return None;
    }
    let current_index = current.and_then(|current| {
        visible
            .iter()
            .position(|model| model.provider == current.provider && model.model == current.model)
    });
    Some((highlighted.or(current_index).unwrap_or(0)).min(visible.len() - 1))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    fn model(id: &str, name: &str) -> ModelCatalogModel {
        ModelCatalogModel {
            id: id.into(),
            name: name.into(),
            description: None,
            reasoning: None,
            badge: None,
        }
    }

    fn group(id: &str, models: Vec<ModelCatalogModel>) -> ModelProviderGroup {
        ModelProviderGroup {
            id: id.into(),
            name: id.into(),
            models,
        }
    }

    #[test]
    fn provider_order_prioritizes_account_then_official_stably() {
        let groups = vec![
            group("z", vec![]),
            group("deepseek-official", vec![]),
            group("a", vec![]),
            group("deepseek-account", vec![]),
        ];
        let ordered = order_model_providers(&groups);
        assert_eq!(
            ordered
                .iter()
                .map(|group| group.id.as_str())
                .collect::<Vec<_>>(),
            ["deepseek-account", "deepseek-official", "z", "a"]
        );
    }

    #[test]
    fn filtering_searches_within_groups_and_ranks_prefix() {
        let provider = group(
            "p",
            vec![
                model("alpha-x", "Alpha X"),
                model("xalpha", "Xalpha"),
                model("beta", "Beta"),
            ],
        );
        let rows = filter_model_group(&provider, "alpha");
        assert_eq!(rows[0].id, "alpha-x");
        assert_eq!(rows.len(), 2);
    }

    struct CatalogStub(ModelCatalog);
    #[async_trait(?Send)]
    impl ModelCatalogProvider for CatalogStub {
        async fn model_catalog(&self) -> Result<ModelCatalog, String> {
            Ok(self.0.clone())
        }
    }

    struct SelectStub(Arc<Mutex<Vec<ModelSelection>>>);
    #[async_trait(?Send)]
    impl ModelSelectionTransport for SelectStub {
        async fn select_model(
            &self,
            _session_id: &str,
            selection: &ModelSelection,
        ) -> Result<(), String> {
            self.0.lock().unwrap().push(selection.clone());
            Ok(())
        }
    }

    #[test]
    fn catalog_reasoning_is_retained_and_directory_projects_default() {
        let runtime = dsh_ui_prelude::tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        runtime.block_on(async {
            let mut reasoning_model = model("r1", "Reasoner");
            reasoning_model.reasoning = Some(ModelReasoning {
                efforts: vec![ModelReasoningEffort {
                    id: "high".into(),
                    name: "High".into(),
                    description: None,
                }],
                default_effort: Some("high".into()),
            });
            let catalog_value = ModelCatalog {
                default: ModelSelection {
                    provider: "p".into(),
                    model: "r1".into(),
                    reasoning_effort: None,
                },
                routable_providers: vec!["p".into()],
                groups: vec![group("p", vec![reasoning_model])],
                failures: vec![],
            };
            let mut catalog = ModelCatalogDirectory::new(Rc::new(CatalogStub(catalog_value)));
            catalog.load().await.unwrap();
            let calls = Arc::new(Mutex::new(Vec::new()));
            let mut directory =
                ModelDirectory::new("s1", Rc::new(SelectStub(calls)), || true, || false, None);
            let projection = ModelSelectionProjection::default();
            directory.sync_inputs(&catalog, Some(&projection));
            assert_eq!(directory.state().current.as_ref().unwrap().model, "r1");
            assert_eq!(directory.state().retained_effort.as_deref(), Some("High"));
            assert_eq!(directory.state().routable, Some(true));
        });
    }

    #[test]
    fn menu_back_leaves_drilled_pane_before_closing() {
        let mut menu = ModelMenuState::default();
        menu.show(true);
        menu.drill(ModelMenuPane::Model);
        menu.back_or_close();
        assert!(menu.open);
        assert_eq!(menu.pane, ModelMenuPane::Root);
        menu.back_or_close();
        assert!(!menu.open);
    }
}
