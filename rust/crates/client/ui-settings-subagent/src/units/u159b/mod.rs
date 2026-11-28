//! Subagent settings page (`packages/client/ui-settings-subagent`).
//!
//! Combines delegation limits (`subagent` namespace) and model authorization
//! (`subagent-model-selection-settings` namespace) on one card with a shared
//! save/discard footer, registering into `plugins.item` at order 10.

pub mod locales;

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use dsh_ui_prelude::gpui::{AnyElement, App, Div, FontWeight, Rgba, Window, prelude::*};
use dsh_ui_prelude::{ActiveTheme, FocusRing, Locale, div, px};

pub const LOCALE_NAMESPACE: &str = "settings.subagent";
pub const SUBAGENT_NS: &str = "subagent";
pub const SUBAGENT_MODEL_SELECTION_NS: &str = "subagent-model-selection-settings";
pub const SLOT: &str = "plugins.item";
pub const ENTRY_ID: &str = "subagent";
pub const ORDER: i32 = 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LimitField {
    MaxDepth,
    MaxActiveSubagents,
}

impl LimitField {
    pub const fn key(self) -> &'static str {
        match self {
            Self::MaxDepth => "maxDepth",
            Self::MaxActiveSubagents => "maxActiveSubagents",
        }
    }

    pub const fn minimum(self) -> i64 {
        match self {
            Self::MaxDepth => 0,
            Self::MaxActiveSubagents => 1,
        }
    }

    pub const fn input_id(self) -> &'static str {
        match self {
            Self::MaxDepth => "plugin-config-subagent-max-depth",
            Self::MaxActiveSubagents => "plugin-config-subagent-max-active",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Availability {
    #[default]
    Loading,
    Ready,
    Unavailable,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LimitFieldSnapshot {
    pub value: Option<i64>,
    pub base: Option<i64>,
    pub user_has_field: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LimitsSnapshot {
    pub availability: Availability,
    pub writable: bool,
    pub revision: Option<u64>,
    pub max_depth: LimitFieldSnapshot,
    pub max_active_subagents: LimitFieldSnapshot,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LimitOperation {
    Set(i64),
    Unset,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LimitMutation {
    pub path: [&'static str; 1],
    pub op: LimitOperation,
    pub expected_revision: Option<u64>,
}

#[derive(Clone, Debug)]
struct Draft {
    text: String,
    clear: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LimitFieldState {
    pub text: String,
    pub overridden: bool,
    pub invalid: bool,
    pub dirty: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SubagentLimitsCardState {
    pub available: bool,
    pub writable: bool,
    pub dirty: bool,
    pub invalid: bool,
    pub saving: bool,
    pub failed: bool,
    pub max_depth: LimitFieldState,
    pub max_active_subagents: LimitFieldState,
}

fn format_int(value: Option<i64>) -> String {
    value.map(|v| v.to_string()).unwrap_or_default()
}

fn parse_limit(text: &str, minimum: i64) -> Option<LimitOperation> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Some(LimitOperation::Unset);
    }
    if trimmed == "-0" {
        return None;
    }
    let parsed: i64 = trimmed.parse().ok()?;
    (parsed >= minimum && parsed <= 9_007_199_254_740_991).then_some(LimitOperation::Set(parsed))
}

#[derive(Default)]
pub struct SubagentLimitsController {
    accepted: LimitsSnapshot,
    depth_draft: Option<Draft>,
    active_draft: Option<Draft>,
    baseline: Option<u64>,
    saving: bool,
    failed: bool,
}

impl SubagentLimitsController {
    pub fn new(accepted: LimitsSnapshot) -> Self {
        Self {
            accepted,
            ..Self::default()
        }
    }

    pub fn publish_accepted(&mut self, snapshot: LimitsSnapshot) {
        self.accepted = snapshot;
    }

    fn has_draft(&self) -> bool {
        self.depth_draft.is_some() || self.active_draft.is_some()
    }

    fn stage(&mut self, field: LimitField, draft: Draft) {
        if !self.has_draft() {
            self.baseline = self.accepted.revision;
        }
        match field {
            LimitField::MaxDepth => self.depth_draft = Some(draft),
            LimitField::MaxActiveSubagents => self.active_draft = Some(draft),
        }
        self.failed = false;
    }

    pub fn edit(&mut self, field: LimitField, text: String) {
        self.stage(field, Draft { text, clear: false });
    }

    pub fn reset_field(&mut self, field: LimitField) {
        let base = match field {
            LimitField::MaxDepth => self.accepted.max_depth.base,
            LimitField::MaxActiveSubagents => self.accepted.max_active_subagents.base,
        };
        self.stage(
            field,
            Draft {
                text: format_int(base),
                clear: true,
            },
        );
    }

    pub fn discard(&mut self) {
        self.depth_draft = None;
        self.active_draft = None;
        self.baseline = None;
        self.failed = false;
    }

    fn plan_field(
        field: LimitField,
        snap: LimitFieldSnapshot,
        draft: Option<&Draft>,
    ) -> Option<Option<LimitOperation>> {
        let draft = draft?;
        if draft.clear {
            return snap.user_has_field.then_some(Some(LimitOperation::Unset));
        }
        (draft.text != format_int(snap.value)).then(|| parse_limit(&draft.text, field.minimum()))
    }

    fn field_state(
        field: LimitField,
        snap: LimitFieldSnapshot,
        draft: Option<&Draft>,
    ) -> LimitFieldState {
        let plan = Self::plan_field(field, snap, draft);
        let (text, overridden) = match draft {
            None => (format_int(snap.value), snap.user_has_field),
            Some(d) => (
                d.text.clone(),
                !d.clear
                    && matches!(
                        parse_limit(&d.text, field.minimum()),
                        Some(LimitOperation::Set(_))
                    ),
            ),
        };
        LimitFieldState {
            text,
            overridden,
            invalid: plan == Some(None),
            dirty: plan.is_some(),
        }
    }

    pub fn state(&self) -> SubagentLimitsCardState {
        let max_depth = Self::field_state(
            LimitField::MaxDepth,
            self.accepted.max_depth,
            self.depth_draft.as_ref(),
        );
        let max_active_subagents = Self::field_state(
            LimitField::MaxActiveSubagents,
            self.accepted.max_active_subagents,
            self.active_draft.as_ref(),
        );
        SubagentLimitsCardState {
            available: self.accepted.availability == Availability::Ready,
            writable: self.accepted.writable,
            dirty: max_depth.dirty || max_active_subagents.dirty,
            invalid: max_depth.invalid || max_active_subagents.invalid,
            saving: self.saving,
            failed: self.failed,
            max_depth,
            max_active_subagents,
        }
    }

    pub fn begin_save(&mut self) -> Option<Vec<LimitMutation>> {
        if self.saving || !self.accepted.writable {
            return None;
        }
        let mut mutations = Vec::new();
        for (field, snap, draft) in [
            (
                LimitField::MaxDepth,
                self.accepted.max_depth,
                self.depth_draft.as_ref(),
            ),
            (
                LimitField::MaxActiveSubagents,
                self.accepted.max_active_subagents,
                self.active_draft.as_ref(),
            ),
        ] {
            match Self::plan_field(field, snap, draft) {
                Some(Some(op)) => mutations.push(LimitMutation {
                    path: [field.key()],
                    op,
                    expected_revision: self.baseline,
                }),
                Some(None) => return None,
                None => {}
            }
        }
        if mutations.is_empty() {
            return None;
        }
        self.saving = true;
        self.failed = false;
        Some(mutations)
    }

    pub fn finish_save(&mut self, accepted: bool) {
        if !self.saving {
            return;
        }
        if accepted {
            self.discard();
        }
        self.saving = false;
        self.failed = !accepted;
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct AllowedSubagentModel {
    pub provider: String,
    pub model: String,
}

impl AllowedSubagentModel {
    pub fn key(&self) -> String {
        format!("{}\0{}", self.provider, self.model)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogModel {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelProviderGroup {
    pub id: String,
    pub name: String,
    pub models: Vec<CatalogModel>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SubagentModelCandidate {
    pub provider: String,
    pub model: String,
    pub key: String,
    pub provider_name: String,
    pub model_name: String,
    pub available: bool,
    pub selected: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CatalogStatus {
    #[default]
    Idle,
    Loading,
    Ready,
    Error,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ModelSelectionSnapshot {
    pub availability: Availability,
    pub writable: bool,
    pub revision: Option<u64>,
    pub enabled: bool,
    pub allowed_models: Vec<AllowedSubagentModel>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelSelectionMutation {
    pub enabled: bool,
    pub allowed_models: Vec<AllowedSubagentModel>,
    pub expected_revision: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SubagentModelSelectionCardState {
    pub available: bool,
    pub writable: bool,
    pub dirty: bool,
    pub invalid: bool,
    pub saving: bool,
    pub failed: bool,
    pub enabled: bool,
    pub candidates: Vec<SubagentModelCandidate>,
    pub catalog_status: CatalogStatus,
    pub catalog_partial: bool,
    pub conflicted: bool,
}

pub fn subagent_model_candidates(
    groups: &[ModelProviderGroup],
    stored: &[AllowedSubagentModel],
    selected: &BTreeSet<String>,
) -> Vec<SubagentModelCandidate> {
    let mut stored_by_key: BTreeMap<String, &AllowedSubagentModel> =
        stored.iter().map(|r| (r.key(), r)).collect();
    let mut out = Vec::new();
    for group in groups {
        for model in &group.models {
            let route = AllowedSubagentModel {
                provider: group.id.clone(),
                model: model.id.clone(),
            };
            let key = route.key();
            stored_by_key.remove(&key);
            out.push(SubagentModelCandidate {
                provider: route.provider,
                model: route.model,
                provider_name: group.name.clone(),
                model_name: model.name.clone(),
                available: true,
                selected: selected.contains(&key),
                key,
            });
        }
    }
    for (key, route) in stored_by_key {
        out.push(SubagentModelCandidate {
            provider: route.provider.clone(),
            model: route.model.clone(),
            provider_name: route.provider.clone(),
            model_name: route.model.clone(),
            available: false,
            selected: selected.contains(&key),
            key,
        });
    }
    out
}

fn same_routes(left: &[AllowedSubagentModel], right: &[AllowedSubagentModel]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let right_keys: BTreeSet<String> = right.iter().map(AllowedSubagentModel::key).collect();
    left.iter().all(|r| right_keys.contains(&r.key()))
}

#[derive(Default)]
pub struct SubagentModelSelectionController {
    accepted: ModelSelectionSnapshot,
    catalog_groups: Vec<ModelProviderGroup>,
    catalog_status: CatalogStatus,
    catalog_partial: bool,
    draft_enabled: Option<bool>,
    draft_routes: Option<BTreeMap<String, AllowedSubagentModel>>,
    draft_revision: Option<u64>,
    saving: bool,
    failed: bool,
    conflicted: bool,
}

impl SubagentModelSelectionController {
    pub fn new(accepted: ModelSelectionSnapshot) -> Self {
        Self {
            accepted,
            ..Self::default()
        }
    }

    pub fn publish_accepted(&mut self, snapshot: ModelSelectionSnapshot) {
        let rev_changed = snapshot.revision != self.draft_revision;
        self.accepted = snapshot;
        if !self.saving && self.draft_routes.is_some() && rev_changed {
            if self.accepted.enabled == self.effective_enabled()
                && same_routes(&self.accepted.allowed_models, &self.desired_routes())
            {
                self.clear_draft();
            } else {
                self.conflicted = true;
            }
        }
    }

    pub fn set_catalog_loading(&mut self) {
        self.catalog_status = CatalogStatus::Loading;
    }

    pub fn publish_catalog(&mut self, groups: Vec<ModelProviderGroup>, partial: bool) {
        self.catalog_groups = groups;
        self.catalog_partial = partial;
        self.catalog_status = CatalogStatus::Ready;
    }

    pub fn set_catalog_error(&mut self) {
        self.catalog_status = CatalogStatus::Error;
    }

    pub fn reset_connection(&mut self) {
        self.catalog_groups.clear();
        self.catalog_partial = false;
        self.catalog_status = CatalogStatus::Idle;
    }

    fn effective_enabled(&self) -> bool {
        self.draft_enabled.unwrap_or(self.accepted.enabled)
    }

    fn desired_routes(&self) -> Vec<AllowedSubagentModel> {
        match &self.draft_routes {
            Some(map) => map.values().cloned().collect(),
            None => self.accepted.allowed_models.clone(),
        }
    }

    fn ensure_draft(&mut self) {
        if self.draft_routes.is_none() {
            self.draft_revision = self.accepted.revision;
            self.draft_enabled = Some(self.accepted.enabled);
            self.draft_routes = Some(
                self.accepted
                    .allowed_models
                    .iter()
                    .map(|r| (r.key(), r.clone()))
                    .collect(),
            );
        }
    }

    fn clear_draft(&mut self) {
        self.draft_enabled = None;
        self.draft_routes = None;
        self.draft_revision = None;
        self.conflicted = false;
        self.failed = false;
    }

    pub fn toggle_enabled(&mut self) {
        if !self.accepted.writable || self.saving {
            return;
        }
        self.ensure_draft();
        let next = !self.effective_enabled();
        self.draft_enabled = Some(next);
        self.failed = false;
    }

    pub fn toggle_model(&mut self, key: &str) {
        if !self.accepted.writable || self.saving {
            return;
        }
        self.ensure_draft();
        if let Some(routes) = &mut self.draft_routes {
            if routes.remove(key).is_none() {
                if let Some((provider, model)) = key.split_once('\0') {
                    routes.insert(
                        key.to_string(),
                        AllowedSubagentModel {
                            provider: provider.to_string(),
                            model: model.to_string(),
                        },
                    );
                }
            }
        }
        self.failed = false;
    }

    pub fn discard(&mut self) {
        if self.saving {
            return;
        }
        self.clear_draft();
    }

    pub fn state(&self) -> SubagentModelSelectionCardState {
        let enabled = self.effective_enabled();
        let desired = self.desired_routes();
        let selected: BTreeSet<String> = desired.iter().map(AllowedSubagentModel::key).collect();
        let dirty = self.draft_routes.is_some()
            && (enabled != self.accepted.enabled
                || !same_routes(&self.accepted.allowed_models, &desired));
        let invalid = enabled && selected.is_empty();
        let candidates = subagent_model_candidates(
            &self.catalog_groups,
            &self.accepted.allowed_models,
            &selected,
        );
        SubagentModelSelectionCardState {
            available: self.accepted.availability == Availability::Ready,
            writable: self.accepted.writable,
            dirty,
            invalid,
            saving: self.saving,
            failed: self.failed,
            enabled,
            candidates,
            catalog_status: self.catalog_status,
            catalog_partial: self.catalog_partial,
            conflicted: self.conflicted,
        }
    }

    pub fn begin_save(&mut self) -> Option<ModelSelectionMutation> {
        let st = self.state();
        if !st.available || !st.writable || !st.dirty || st.invalid || st.conflicted || self.saving
        {
            return None;
        }
        self.saving = true;
        self.failed = false;
        Some(ModelSelectionMutation {
            enabled: st.enabled,
            allowed_models: self.desired_routes(),
            expected_revision: self.draft_revision,
        })
    }

    pub fn finish_save(&mut self, accepted: bool) {
        if !self.saving {
            return;
        }
        if accepted {
            self.clear_draft();
        }
        self.saving = false;
        self.failed = !accepted;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SubagentCardShell {
    pub available: bool,
    pub writable: bool,
    pub dirty: bool,
    pub invalid: bool,
    pub saving: bool,
    pub failed: bool,
}

pub fn subagent_card_shell(
    limits: &SubagentLimitsCardState,
    models: &SubagentModelSelectionCardState,
) -> SubagentCardShell {
    let available = limits.available || models.available;
    let writable = (!limits.available || limits.writable) && (!models.available || models.writable);
    let dirty = (limits.available && limits.dirty) || (models.available && models.dirty);
    let invalid = (limits.available && limits.invalid)
        || (models.available && (models.invalid || (models.dirty && models.conflicted)));
    let saving = (limits.available && limits.saving) || (models.available && models.saving);
    let failed = (limits.available && limits.failed) || (models.available && models.failed);
    SubagentCardShell {
        available,
        writable,
        dirty,
        invalid,
        saving,
        failed,
    }
}

pub trait Registry {
    type Registration;
    fn register_locale(
        &mut self,
        namespace: &'static str,
        lookup: fn(Locale, &str) -> Option<&'static str>,
    ) -> Self::Registration;
    fn bind_scope(&mut self, namespace: &'static str) -> Self::Registration;
    fn while_served_any(
        &mut self,
        namespaces: &'static [&'static str],
        entry: Entry,
    ) -> Self::Registration;
}

pub struct Entry {
    pub slot: &'static str,
    pub id: &'static str,
    pub order: i32,
    pub locale: &'static str,
    pub label: fn(Locale) -> &'static str,
}

pub fn mount<R: Registry>(registry: &mut R) -> [R::Registration; 4] {
    static SERVED: [&str; 2] = [SUBAGENT_NS, SUBAGENT_MODEL_SELECTION_NS];
    [
        registry.register_locale(LOCALE_NAMESPACE, locales::lookup),
        registry.bind_scope(SUBAGENT_NS),
        registry.bind_scope(SUBAGENT_MODEL_SELECTION_NS),
        registry.while_served_any(
            &SERVED,
            Entry {
                slot: SLOT,
                id: ENTRY_ID,
                order: ORDER,
                locale: LOCALE_NAMESPACE,
                label: |locale| copy(locale, "subagentTitle"),
            },
        ),
    ]
}

fn copy(locale: Locale, key: &str) -> &'static str {
    locales::lookup(locale, key).expect("owned subagent settings copy")
}

pub fn render_summary(locale: Locale) -> &'static str {
    copy(locale, "subagentDescription")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Gesture {
    EditLimit { field: LimitField, text: String },
    ResetLimit(LimitField),
    ToggleEnabled,
    ToggleModel(String),
    RetryCatalog,
    Save,
    Discard,
}

pub type Dispatch = Rc<dyn Fn(Gesture, &mut Window, &mut App)>;

pub trait Input {
    fn render(
        &self,
        spec: InputSpec<'_>,
        dispatch: &Dispatch,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement;
}

pub struct InputSpec<'a> {
    pub field: LimitField,
    pub id: &'static str,
    pub label: &'static str,
    pub description: &'static str,
    pub text: &'a str,
    pub writable: bool,
    pub invalid: bool,
    pub border: Rgba,
    pub focused_border: Rgba,
    pub fill: Rgba,
    pub ink: Rgba,
}

fn action_button(
    id: impl Into<dsh_ui_prelude::gpui::ElementId>,
    body: Div,
    gesture: Gesture,
    dispatch: &Dispatch,
    cx: &App,
) -> dsh_ui_prelude::gpui::Stateful<Div> {
    let click = dispatch.clone();
    let key = dispatch.clone();
    let key_gesture = gesture.clone();
    body.id(id)
        .focusable()
        .tab_index(0)
        .focus_ring(cx)
        .cursor_pointer()
        .on_click(move |_, window, cx| click(gesture.clone(), window, cx))
        .on_key_down(move |event, window, cx| {
            if !event.is_held && matches!(event.keystroke.key.as_str(), "enter" | "space") {
                cx.stop_propagation();
                key(key_gesture.clone(), window, cx);
            }
        })
}

pub fn render_page(
    limits: &SubagentLimitsCardState,
    models: &SubagentModelSelectionCardState,
    locale: Locale,
    input: &impl Input,
    dispatch: &Dispatch,
    window: &mut Window,
    cx: &mut App,
) -> Div {
    let p = cx.theme().palette;
    let shell = subagent_card_shell(limits, models);

    if !shell.available {
        return div()
            .p(px(16.0))
            .text_size(px(13.0))
            .line_height(px(20.0))
            .text_color(p.alias_label_tertiary)
            .child(copy(locale, "unavailable"));
    }

    let mut root = div().flex().flex_col().gap(px(20.0)).w_full();

    if !shell.writable {
        root = root.child(
            div()
                .px(px(12.0))
                .py(px(8.0))
                .rounded(px(8.0))
                .bg(p.alias_interactive_bg_hover)
                .text_size(px(12.0))
                .line_height(px(18.0))
                .text_color(p.alias_label_secondary)
                .child(copy(locale, "readOnly")),
        );
    }

    if limits.available {
        let mut section = div().flex().flex_col().gap(px(12.0)).child(
            div()
                .text_size(px(15.0))
                .line_height(px(22.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.alias_label_primary)
                .child(copy(locale, "subagentLimitsTitle")),
        );

        for (field, field_state, label_key, hint_key, invalid_key, reset_id) in [
            (
                LimitField::MaxDepth,
                &limits.max_depth,
                "subagentMaxDepth",
                "subagentMaxDepthHint",
                "subagentMaxDepthInvalid",
                "subagent-reset-depth",
            ),
            (
                LimitField::MaxActiveSubagents,
                &limits.max_active_subagents,
                "subagentMaxActive",
                "subagentMaxActiveHint",
                "subagentMaxActiveInvalid",
                "subagent-reset-active",
            ),
        ] {
            let label = copy(locale, label_key);
            let hint = copy(locale, hint_key);
            let mut header = div().flex().items_center().gap(px(8.0)).child(
                div()
                    .text_size(px(14.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.alias_label_primary)
                    .child(label),
            );
            if field_state.overridden {
                header = header.child(
                    div()
                        .px(px(6.0))
                        .py(px(1.0))
                        .rounded(px(999.0))
                        .bg(p.alias_interactive_bg_hover)
                        .text_size(px(11.0))
                        .text_color(p.alias_label_secondary)
                        .child(copy(locale, "overridden")),
                );
                if limits.writable && !shell.saving {
                    header = header.child(action_button(
                        reset_id,
                        div()
                            .ml_auto()
                            .px(px(6.0))
                            .py(px(2.0))
                            .rounded(px(6.0))
                            .text_size(px(12.0))
                            .text_color(p.alias_label_secondary)
                            .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                            .child(copy(locale, "reset")),
                        Gesture::ResetLimit(field),
                        dispatch,
                        cx,
                    ));
                }
            }
            let input_el = input.render(
                InputSpec {
                    field,
                    id: field.input_id(),
                    label,
                    description: hint,
                    text: &field_state.text,
                    writable: limits.writable && !shell.saving,
                    invalid: field_state.invalid,
                    border: if field_state.invalid {
                        p.alias_state_error_primary
                    } else {
                        p.alias_border_l1
                    },
                    focused_border: p.alias_brand_primary,
                    fill: p.alias_bg_layer_2,
                    ink: p.alias_label_primary,
                },
                dispatch,
                window,
                cx,
            );
            let mut field_col = div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(header)
                .child(input_el)
                .child(
                    div()
                        .text_size(px(12.0))
                        .line_height(px(18.0))
                        .text_color(p.alias_label_tertiary)
                        .child(hint),
                );
            if field_state.invalid {
                field_col = field_col.child(
                    div()
                        .text_size(px(12.0))
                        .text_color(p.alias_state_error_primary)
                        .child(copy(locale, invalid_key)),
                );
            }
            section = section.child(field_col);
        }

        root = root.child(section);
    }

    if models.available {
        let mut section = div().flex().flex_col().gap(px(12.0)).child(
            div()
                .text_size(px(15.0))
                .line_height(px(22.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.alias_label_primary)
                .child(copy(locale, "subagentModelSelectionTitle")),
        );

        let switch_bg = if models.enabled {
            p.alias_brand_primary
        } else {
            p.alias_border_l1
        };
        let switch_track = div()
            .flex()
            .items_center()
            .w(px(36.0))
            .h(px(20.0))
            .p(px(2.0))
            .rounded(px(999.0))
            .bg(switch_bg)
            .justify_end()
            .when(!models.enabled, |d| d.justify_start())
            .child(
                div()
                    .size(px(16.0))
                    .rounded(px(999.0))
                    .bg(p.alias_label_on_color),
            );
        let switch_el: AnyElement = if models.writable && !shell.saving {
            action_button(
                "subagent-model-selection-toggle",
                switch_track,
                Gesture::ToggleEnabled,
                dispatch,
                cx,
            )
            .into_any_element()
        } else {
            switch_track.into_any_element()
        };

        section = section
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .child(
                        div()
                            .text_size(px(14.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.alias_label_primary)
                            .child(copy(locale, "subagentModelSelectionToggle")),
                    )
                    .child(switch_el),
            )
            .child(
                div()
                    .text_size(px(12.0))
                    .line_height(px(18.0))
                    .text_color(p.alias_label_tertiary)
                    .child(copy(
                        locale,
                        if models.enabled {
                            "subagentModelSelectionChoose"
                        } else {
                            "subagentModelSelectionOff"
                        },
                    )),
            );

        if models.enabled {
            if models.catalog_status == CatalogStatus::Loading {
                section = section.child(
                    div()
                        .text_size(px(12.0))
                        .text_color(p.alias_label_tertiary)
                        .child(copy(locale, "subagentModelSelectionLoading")),
                );
            }
            if models.catalog_status == CatalogStatus::Error {
                section = section.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .text_size(px(12.0))
                        .text_color(p.alias_state_error_primary)
                        .child(copy(locale, "subagentModelSelectionLoadFailed"))
                        .child(action_button(
                            "subagent-catalog-retry",
                            div()
                                .px(px(8.0))
                                .py(px(3.0))
                                .rounded(px(6.0))
                                .bg(p.alias_interactive_bg_hover)
                                .text_color(p.alias_label_primary)
                                .child(copy(locale, "subagentModelSelectionRetry")),
                            Gesture::RetryCatalog,
                            dispatch,
                            cx,
                        )),
                );
            }
            if models.catalog_partial {
                section = section.child(
                    div()
                        .text_size(px(12.0))
                        .text_color(p.alias_label_tertiary)
                        .child(copy(locale, "subagentModelSelectionPartial")),
                );
            }
            if !models.candidates.is_empty() {
                let mut list = div().flex().flex_col().gap(px(6.0)).child(
                    div()
                        .text_size(px(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.alias_label_secondary)
                        .child(copy(locale, "subagentModelSelectionAllowed")),
                );
                for (idx, candidate) in models.candidates.iter().enumerate() {
                    let row = div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .px(px(10.0))
                        .py(px(6.0))
                        .rounded(px(8.0))
                        .border_1()
                        .border_color(if candidate.selected {
                            p.alias_brand_primary
                        } else {
                            p.alias_border_l2
                        })
                        .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                        .child(
                            div()
                                .size(px(16.0))
                                .rounded(px(4.0))
                                .border_1()
                                .border_color(if candidate.selected {
                                    p.alias_brand_primary
                                } else {
                                    p.alias_border_l1
                                })
                                .when(candidate.selected, |d| d.bg(p.alias_brand_primary)),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .min_w_0()
                                .flex_1()
                                .child(
                                    div()
                                        .text_size(px(13.0))
                                        .text_color(p.alias_label_primary)
                                        .child(candidate.model_name.clone()),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.0))
                                        .text_color(p.alias_label_tertiary)
                                        .child(format!(
                                            "{} · {}/{}",
                                            candidate.provider_name,
                                            candidate.provider,
                                            candidate.model
                                        )),
                                ),
                        );
                    let row_el: AnyElement = if models.writable && !shell.saving {
                        action_button(
                            ("subagent-model-row", idx),
                            row,
                            Gesture::ToggleModel(candidate.key.clone()),
                            dispatch,
                            cx,
                        )
                        .into_any_element()
                    } else {
                        row.into_any_element()
                    };
                    list = list.child(row_el);
                }
                section = section.child(list);
            } else if models.catalog_status == CatalogStatus::Ready {
                section = section.child(
                    div()
                        .text_size(px(12.0))
                        .text_color(p.alias_label_tertiary)
                        .child(copy(locale, "subagentModelSelectionEmpty")),
                );
            }
            if models.invalid {
                section = section.child(
                    div()
                        .text_size(px(12.0))
                        .text_color(p.alias_state_error_primary)
                        .child(copy(locale, "subagentModelSelectionRequired")),
                );
            }
        }
        if models.conflicted {
            section = section.child(
                div()
                    .text_size(px(12.0))
                    .text_color(p.alias_state_warn_primary)
                    .child(copy(locale, "subagentModelSelectionConflict")),
            );
        }

        root = root.child(section);
    }

    if shell.failed {
        root = root.child(
            div()
                .text_size(px(12.0))
                .text_color(p.alias_state_error_primary)
                .child(copy(locale, "saveFailed")),
        );
    }

    if shell.writable {
        let can_save = shell.dirty && !shell.invalid && !shell.saving;
        let save_label = if shell.saving {
            copy(locale, "saving")
        } else {
            copy(locale, "save")
        };
        let save_btn = div()
            .px(px(14.0))
            .py(px(6.0))
            .rounded(px(8.0))
            .text_size(px(13.0))
            .font_weight(FontWeight::MEDIUM)
            .bg(if can_save {
                p.alias_brand_primary
            } else {
                p.alias_interactive_bg_hover
            })
            .text_color(if can_save {
                p.alias_label_on_color
            } else {
                p.alias_label_tertiary
            })
            .child(save_label);
        let save_el: AnyElement = if can_save {
            action_button(
                "subagent-settings-save",
                save_btn,
                Gesture::Save,
                dispatch,
                cx,
            )
            .into_any_element()
        } else {
            save_btn.into_any_element()
        };
        root = root.child(div().flex().justify_end().child(save_el));
    }

    root
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_eight_locales_present() {
        for locale in [
            Locale::En,
            Locale::Zh,
            Locale::Ja,
            Locale::Es,
            Locale::Fr,
            Locale::De,
            Locale::Ru,
            Locale::Pt,
        ] {
            for key in locales::KEYS {
                assert!(locales::lookup(locale, key).is_some(), "missing {key}");
            }
        }
    }

    #[test]
    fn limits_enforce_integer_minimums() {
        let mut ctrl = SubagentLimitsController::new(LimitsSnapshot {
            availability: Availability::Ready,
            writable: true,
            revision: Some(3),
            max_depth: LimitFieldSnapshot {
                value: Some(2),
                base: Some(2),
                user_has_field: false,
            },
            max_active_subagents: LimitFieldSnapshot {
                value: Some(4),
                base: Some(4),
                user_has_field: false,
            },
        });
        ctrl.edit(LimitField::MaxActiveSubagents, "0".into());
        assert!(ctrl.state().max_active_subagents.invalid);
        assert!(ctrl.begin_save().is_none());

        ctrl.edit(LimitField::MaxActiveSubagents, "8".into());
        ctrl.edit(LimitField::MaxDepth, "0".into());
        assert!(!ctrl.state().invalid);
        let mutations = ctrl.begin_save().expect("valid mutations");
        assert_eq!(mutations.len(), 2);
        assert_eq!(mutations[0].op, LimitOperation::Set(0));
        assert_eq!(mutations[1].op, LimitOperation::Set(8));
    }

    #[test]
    fn model_selection_joins_catalog_and_detects_conflicts() {
        let mut ctrl = SubagentModelSelectionController::new(ModelSelectionSnapshot {
            availability: Availability::Ready,
            writable: true,
            revision: Some(1),
            enabled: false,
            allowed_models: vec![AllowedSubagentModel {
                provider: "legacy".into(),
                model: "old-model".into(),
            }],
        });
        ctrl.publish_catalog(
            vec![ModelProviderGroup {
                id: "deepseek".into(),
                name: "DeepSeek".into(),
                models: vec![CatalogModel {
                    id: "deepseek-chat".into(),
                    name: "DeepSeek Chat".into(),
                }],
            }],
            false,
        );
        ctrl.toggle_enabled();
        ctrl.toggle_model("deepseek\0deepseek-chat");
        let st = ctrl.state();
        assert!(st.dirty && !st.invalid && st.enabled);
        assert_eq!(st.candidates.len(), 2);
        assert!(st.candidates[0].available && st.candidates[0].selected);
        assert!(!st.candidates[1].available && st.candidates[1].selected);

        // Concurrent host revision causes conflict.
        ctrl.publish_accepted(ModelSelectionSnapshot {
            availability: Availability::Ready,
            writable: true,
            revision: Some(2),
            enabled: false,
            allowed_models: vec![],
        });
        assert!(ctrl.state().conflicted);
        assert!(ctrl.begin_save().is_none());
    }
}
