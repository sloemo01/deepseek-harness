//! Viewer composer model seat: stated model and reasoning effort, never selectable.

use std::collections::HashMap;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU64, Ordering},
};

use async_trait::async_trait;
use dsh_ui_prelude::{
    ActiveTheme, FluentBuilder, Locale, div,
    gpui::{Context, IntoElement, ParentElement, Render, Styled, Window},
    px,
};
use serde::{Deserialize, Serialize};

use crate::units::u049a::liveshare_t;

/// Rank at which viewer seats register below the owner's default seats.
pub const VIEWER_SEAT_PRIORITY: i32 = -10;

/// One exact model route as the Session selection fold states it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatedModel {
    pub provider: String,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
}

/// Durable selection fold: last use and the route the next request would use.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SelectionFold {
    pub last_used: Option<StatedModel>,
    pub next: Option<StatedModel>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogEffort {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogReasoning {
    pub efforts: Vec<CatalogEffort>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_effort: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogModel {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<CatalogReasoning>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogGroup {
    pub id: String,
    pub models: Vec<CatalogModel>,
}

/// Host advisory catalog: default route plus display names.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Catalog {
    pub default: StatedModel,
    pub groups: Vec<CatalogGroup>,
}

/// Display and effort names keyed by `provider/model` route.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CatalogNames {
    pub models: HashMap<String, String>,
    pub efforts: HashMap<String, HashMap<String, String>>,
}

pub fn model_route(model: &StatedModel) -> String {
    format!("{}/{}", model.provider, model.model)
}

/// Index the catalog's own names.
pub fn catalog_names(groups: &[CatalogGroup]) -> CatalogNames {
    let mut names = CatalogNames::default();
    for group in groups {
        for model in &group.models {
            let route = format!("{}/{}", group.id, model.id);
            names.models.insert(route.clone(), model.name.clone());
            if let Some(reasoning) = &model.reasoning {
                names.efforts.insert(
                    route,
                    reasoning
                        .efforts
                        .iter()
                        .map(|level| (level.id.clone(), level.name.clone()))
                        .collect(),
                );
            }
        }
    }
    names
}

/// Reasoning metadata by route.
pub fn catalog_reasoning(groups: &[CatalogGroup]) -> HashMap<String, CatalogReasoning> {
    let mut indexed = HashMap::new();
    for group in groups {
        for model in &group.models {
            if let Some(reasoning) = &model.reasoning {
                indexed.insert(format!("{}/{}", group.id, model.id), reasoning.clone());
            }
        }
    }
    indexed
}

/// The effort this seat states, in the reader's words. The Session choice wins; absent, the
/// provider default speaks. Unknown labels remain the raw effort id rather than an invention.
pub fn effort_label(
    model: &StatedModel,
    names: &CatalogNames,
    reasoning: &HashMap<String, CatalogReasoning>,
) -> Option<String> {
    let route = model_route(model);
    let effort = model.reasoning_effort.clone().or_else(|| {
        reasoning
            .get(&route)
            .and_then(|entry| entry.default_effort.clone())
    })?;
    Some(
        names
            .efforts
            .get(&route)
            .and_then(|levels| levels.get(&effort))
            .cloned()
            .unwrap_or(effort),
    )
}

/// Compute exactly what the seat states. `next` wins over the Host fallback; before catalog
/// metadata arrives only the Session's explicit effort is shown.
pub fn viewer_model_value(
    fold: Option<&SelectionFold>,
    fallback: Option<&StatedModel>,
    names: Option<&CatalogNames>,
    reasoning: Option<&HashMap<String, CatalogReasoning>>,
) -> Option<String> {
    let model = fold.and_then(|fold| fold.next.as_ref()).or(fallback)?;
    let route = model_route(model);
    let effort = match (names, reasoning) {
        (Some(names), Some(reasoning)) => effort_label(model, names, reasoning),
        _ => model.reasoning_effort.clone(),
    };
    let name = names
        .and_then(|names| names.models.get(&route))
        .cloned()
        .unwrap_or_else(|| model.model.clone());
    Some(match effort {
        Some(effort) => format!("{name} · {effort}"),
        None => name,
    })
}

/// Narrow catalog seam bound by the native viewer shell to `remote.session/modelCatalog`.
#[async_trait]
pub trait ViewerModelCatalogSource: Send + Sync {
    async fn catalog(&self) -> Result<Option<Catalog>, String>;
}

/// Catalog facts the seat has loaded. A failed catalog read does not clear facts already loaded;
/// the React effect only assigns them when a readable catalog arrives.
#[derive(Clone, Debug, Default)]
pub struct ViewerModelCatalogState {
    pub names: Option<CatalogNames>,
    pub reasoning: Option<HashMap<String, CatalogReasoning>>,
    pub fallback: Option<StatedModel>,
}

/// Cancellation/generation owner for the one catalog read effect. A new read supersedes an older
/// one; superseded and failed answers publish nothing.
pub struct ViewerModelCatalogController {
    state: Arc<Mutex<ViewerModelCatalogState>>,
    generation: Arc<AtomicU64>,
}

impl Clone for ViewerModelCatalogController {
    fn clone(&self) -> Self {
        Self {
            state: self.state.clone(),
            generation: self.generation.clone(),
        }
    }
}

impl Default for ViewerModelCatalogController {
    fn default() -> Self {
        Self::new()
    }
}

impl ViewerModelCatalogController {
    pub fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(ViewerModelCatalogState::default())),
            generation: Arc::new(AtomicU64::new(0)),
        }
    }

    pub fn snapshot(&self) -> ViewerModelCatalogState {
        self.state
            .lock()
            .expect("viewer model catalog poisoned")
            .clone()
    }

    /// Cancel the read effect exactly as the component unmount does.
    pub fn cancel(&self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
    }

    /// Read and index the Host catalog when this is still the current effect generation.
    pub async fn load<S: ViewerModelCatalogSource + ?Sized>(&self, source: &S) {
        let generation = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        let answer = source.catalog().await;
        if self.generation.load(Ordering::SeqCst) != generation {
            return;
        }
        let Ok(Some(catalog)) = answer else {
            return;
        };
        let mut state = self.state.lock().expect("viewer model catalog poisoned");
        state.names = Some(catalog_names(&catalog.groups));
        state.reasoning = Some(catalog_reasoning(&catalog.groups));
        state.fallback = Some(catalog.default);
    }
}

/// Native read-only seat. GPUI has no aria attributes; the visible restriction text, disabled
/// opacity, and absence of click/keyboard handlers carry the same interaction contract.
pub struct ViewerModelSeatView {
    pub value: Option<String>,
    pub title: String,
    pub note: String,
    pub read_only: bool,
    pub locale: Locale,
}

impl ViewerModelSeatView {
    pub fn new(locale: Locale) -> Self {
        Self {
            value: None,
            title: liveshare_t(locale, "viewer.model.title", &[]),
            note: liveshare_t(locale, "viewer.model.locked", &[]),
            read_only: true,
            locale,
        }
    }

    pub fn set_fold(
        &mut self,
        fold: Option<&SelectionFold>,
        fallback: Option<&StatedModel>,
        names: Option<&CatalogNames>,
        reasoning: Option<&HashMap<String, CatalogReasoning>>,
    ) {
        self.value = viewer_model_value(fold, fallback, names, reasoning);
    }

    /// Apply the fold and catalog generation exactly as the React component derives them.
    pub fn update(&mut self, fold: Option<&SelectionFold>, catalog: &ViewerModelCatalogState) {
        self.set_fold(
            fold,
            catalog.fallback.as_ref(),
            catalog.names.as_ref(),
            catalog.reasoning.as_ref(),
        );
    }
}

impl Render for ViewerModelSeatView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = cx.theme().palette;
        let Some(value) = &self.value else {
            return div().w(px(0.0)).h(px(0.0)).into_any_element();
        };
        div()
            .flex()
            .items_center()
            .gap(px(4.0))
            .px(px(6.0))
            .text_size(px(12.0))
            .whitespace_nowrap()
            .text_color(palette.alias_label_tertiary)
            .when(self.read_only, |seat| seat.opacity(0.65))
            .child(div().overflow_hidden().text_ellipsis().child(value.clone()))
            .child(
                div()
                    .text_size(px(11.0))
                    .opacity(0.85)
                    .child(self.note.clone()),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn catalog() -> Catalog {
        Catalog {
            default: StatedModel {
                provider: "internal".into(),
                model: "dsv41f".into(),
                reasoning_effort: None,
            },
            groups: vec![CatalogGroup {
                id: "internal".into(),
                models: vec![CatalogModel {
                    id: "dsv41f".into(),
                    name: "内网 DSV41F".into(),
                    reasoning: Some(CatalogReasoning {
                        efforts: vec![
                            CatalogEffort {
                                id: "low".into(),
                                name: "低强度".into(),
                            },
                            CatalogEffort {
                                id: "high".into(),
                                name: "高强度".into(),
                            },
                        ],
                        default_effort: Some("low".into()),
                    }),
                }],
            }],
        }
    }

    #[test]
    fn catalog_indexes_display_and_effort_names_by_route() {
        let catalog = catalog();
        let names = catalog_names(&catalog.groups);
        assert_eq!(
            names.models.get("internal/dsv41f").map(String::as_str),
            Some("内网 DSV41F")
        );
        assert_eq!(
            names.efforts["internal/dsv41f"]
                .get("high")
                .map(String::as_str),
            Some("高强度")
        );
    }

    #[test]
    fn seat_value_prefers_session_route_then_catalog_default() {
        let catalog = catalog();
        let names = catalog_names(&catalog.groups);
        let reasoning = catalog_reasoning(&catalog.groups);
        let explicit = SelectionFold {
            last_used: None,
            next: Some(StatedModel {
                provider: "internal".into(),
                model: "dsv41f".into(),
                reasoning_effort: Some("high".into()),
            }),
        };
        assert_eq!(
            viewer_model_value(
                Some(&explicit),
                Some(&catalog.default),
                Some(&names),
                Some(&reasoning)
            ),
            Some("内网 DSV41F · 高强度".into())
        );
        let unspecified = SelectionFold {
            last_used: None,
            next: Some(StatedModel {
                provider: "internal".into(),
                model: "dsv41f".into(),
                reasoning_effort: None,
            }),
        };
        assert_eq!(
            viewer_model_value(
                Some(&unspecified),
                Some(&catalog.default),
                Some(&names),
                Some(&reasoning)
            ),
            Some("内网 DSV41F · 低强度".into())
        );
        let unknown = SelectionFold {
            last_used: None,
            next: Some(StatedModel {
                provider: "internal".into(),
                model: "dsv41f".into(),
                reasoning_effort: Some("future".into()),
            }),
        };
        assert_eq!(
            viewer_model_value(
                Some(&unknown),
                Some(&catalog.default),
                Some(&names),
                Some(&reasoning)
            ),
            Some("内网 DSV41F · future".into())
        );
    }

    #[test]
    fn failed_catalog_read_keeps_route_and_raw_effort() {
        let fold = SelectionFold {
            last_used: None,
            next: Some(StatedModel {
                provider: "internal".into(),
                model: "dsv41f".into(),
                reasoning_effort: Some("high".into()),
            }),
        };
        assert_eq!(
            viewer_model_value(Some(&fold), None, None, None),
            Some("dsv41f · high".into())
        );
        assert_eq!(viewer_model_value(None, None, None, None), None);
    }

    struct StaticCatalog {
        answer: Mutex<Option<Result<Option<Catalog>, String>>>,
    }

    #[async_trait]
    impl ViewerModelCatalogSource for StaticCatalog {
        async fn catalog(&self) -> Result<Option<Catalog>, String> {
            self.answer.lock().unwrap().take().unwrap_or(Ok(None))
        }
    }

    #[tokio::test]
    async fn catalog_controller_publishes_only_readable_current_answers() {
        let controller = ViewerModelCatalogController::new();
        let source = StaticCatalog {
            answer: Mutex::new(Some(Ok(Some(catalog())))),
        };
        controller.load(&source).await;
        let state = controller.snapshot();
        assert!(state.names.is_some());
        assert!(state.reasoning.is_some());
        assert_eq!(
            state.fallback.as_ref().map(|model| model.model.as_str()),
            Some("dsv41f")
        );

        let failed = StaticCatalog {
            answer: Mutex::new(Some(Err("offline".into()))),
        };
        controller.load(&failed).await;
        assert!(
            controller.snapshot().names.is_some(),
            "a failed read does not clear loaded names"
        );
    }
}
