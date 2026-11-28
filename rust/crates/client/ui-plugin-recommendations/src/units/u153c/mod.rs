//! Native action-card body for recommendations to enable an official plugin.

pub mod locales;

use std::{collections::HashMap, rc::Rc};

use dsh_ui_prelude::gpui::{AnyElement, App, Div, Entity, FontWeight, Window, prelude::*};
use dsh_ui_prelude::{ActiveTheme, FocusRing, Locale, div, px, serde_json::Value};

pub const ACTION: &str = "enable_official_plugin";
pub const NAMESPACE: &str = "pluginRecommendations";

/// Plugin-lifetime catalog text, shared across card instances and navigation scopes.
#[derive(Default)]
pub struct Catalog(HashMap<String, CatalogDetails>);

/// Body registration is capability-scoped; without navigation the shared frame renders its fallback.
pub trait Registry {
    type Registration;
    fn register_locale(
        &mut self,
        namespace: &'static str,
        lookup: fn(Locale, &str) -> Option<&'static str>,
    ) -> Self::Registration;
    fn register_body(
        &mut self,
        action: &'static str,
        namespace: &'static str,
        catalog: Entity<Catalog>,
    ) -> Self::Registration;
}

/// The composition owner retains locale registration and the cache for the plugin lifetime.
pub fn mount<R: Registry>(registry: &mut R, cx: &mut App) -> (R::Registration, Entity<Catalog>) {
    (
        registry.register_locale(NAMESPACE, locales::lookup),
        cx.new(|_| Catalog::default()),
    )
}

/// Retain the returned handle only while plugin navigation is available to the current peer.
pub fn mount_body<R: Registry>(registry: &mut R, catalog: &Entity<Catalog>) -> R::Registration {
    registry.register_body(ACTION, NAMESPACE, catalog.clone())
}

/// Catalog-authored localized text; an adapter uses the client's locale resolution rules.
#[derive(Clone)]
pub enum LocalizedText {
    Plain(String),
    Localized {
        english: String,
        translations: HashMap<String, String>,
    },
}

#[derive(Clone)]
pub struct CatalogDetails {
    pub title: LocalizedText,
    pub description: LocalizedText,
    pub enabled: bool,
}

pub enum Description {
    Available(CatalogDetails),
    Refused(Reason),
}

#[derive(Clone, Copy)]
pub enum Reason {
    Unknown,
    Unavailable,
    AccessDenied,
    NotLiveRoot,
    Closing,
}

impl Reason {
    fn key(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::Unavailable => "unavailable",
            Self::AccessDenied => "access-denied",
            Self::NotLiveRoot => "not-live-root",
            Self::Closing => "closing",
        }
    }
}

enum Lookup {
    Loading,
    Lost,
    Answer(Description),
}

/// The latest recorded decision from the shared card frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decision {
    pub phase: String,
    pub restart_required: bool,
    pub error_code: Option<String>,
}

impl Decision {
    /// Parse the recorded data as a whole; a malformed property invalidates both fields.
    pub fn from_record(phase: String, data: Option<&Value>) -> Self {
        let mut value = Self {
            phase,
            restart_required: false,
            error_code: None,
        };
        if let Some(Some(data)) = data.map(Value::as_object) {
            let application = data.get("application");
            let error = data.get("errorCode");
            if application.is_none_or(|v| v.as_str() == Some("restart-required"))
                && error.is_none_or(Value::is_string)
            {
                value.restart_required = application.is_some();
                value.error_code = error.and_then(Value::as_str).map(str::to_owned);
            }
        }
        value
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verb {
    Enable,
    Dismiss,
}

pub enum ActionResult {
    Answered,
    Refused(String),
    Unconfirmed(String),
    Lost,
}

#[derive(Clone)]
pub enum Gesture {
    OpenDetails(String),
    RetryLookup,
    Act(Verb),
}

pub type Dispatch = Rc<dyn Fn(Gesture, &mut Window, &mut App)>;

/// Per-mounted-card state. Session and card identity belong to the shared frame.
pub struct Card {
    name: Option<String>,
    title: String,
    decision: Option<Decision>,
    lookup: Lookup,
    generation: u64,
    pending: Option<Verb>,
    error: Option<&'static str>,
}

impl Card {
    pub fn new(title: String, details: &Value, decision: Option<Decision>) -> Self {
        Self {
            name: details
                .get("name")
                .and_then(Value::as_str)
                .map(str::to_owned),
            title,
            decision,
            lookup: Lookup::Loading,
            generation: 0,
            pending: None,
            error: None,
        }
    }

    /// Request a describe for this card on mount or when its recorded phase changes.
    /// The caller closes over the current Session/card IDs and drops replies after unmount.
    pub fn begin_lookup(&mut self) -> Option<u64> {
        self.name.as_ref()?;
        self.generation += 1;
        Some(self.generation)
    }

    pub fn set_decision(&mut self, decision: Option<Decision>) -> Option<u64> {
        let changed = self.phase() != decision.as_ref().map(|d| d.phase.as_str());
        self.decision = decision;
        if changed { self.begin_lookup() } else { None }
    }

    pub fn retry_lookup(&mut self, catalog: &Catalog) -> Option<u64> {
        if self.pending.is_some() || self.project(catalog).lookup_problem.is_none() {
            return None;
        }
        self.lookup = Lookup::Loading;
        self.begin_lookup()
    }

    /// Update the shared cache only for a still-current answer. False means the
    /// reply was superseded and nothing should be republished.
    pub fn finish_lookup(
        &mut self,
        generation: u64,
        result: Option<Description>,
        catalog: &mut Catalog,
    ) -> bool {
        if generation != self.generation {
            return false;
        }
        let Some(name) = &self.name else { return false };
        if let Some(Description::Available(details)) = &result {
            catalog.0.insert(name.clone(), details.clone());
        }
        self.lookup = result.map_or(Lookup::Lost, Lookup::Answer);
        true
    }

    fn phase(&self) -> Option<&str> {
        self.decision.as_ref().map(|d| d.phase.as_str())
    }

    fn project<'a>(&'a self, catalog: &'a Catalog) -> Projection<'a> {
        let preferred = self.name.as_ref().and_then(|name| catalog.0.get(name));
        let (available, loading, problem) = match &self.lookup {
            Lookup::Lost => (None, false, Some("lookup-failed")),
            Lookup::Answer(Description::Refused(reason)) => (None, false, Some(reason.key())),
            Lookup::Answer(Description::Available(details)) => {
                (preferred.or(Some(details)), false, None)
            }
            Lookup::Loading => (preferred, preferred.is_none(), None),
        };
        let enabled = available.is_some_and(|d| d.enabled);
        let phase = self.phase();
        let settled = phase.is_some_and(|p| !matches!(p, "failed" | "unconfirmed"));
        let status = match phase {
            None if enabled => Some("already-enabled"),
            Some("dismissed") => Some("dismissed"),
            Some("already-enabled") => Some("already-enabled"),
            Some("failed") => Some("failed"),
            Some("unconfirmed") => Some("unconfirmed"),
            Some("enabled") if self.decision.as_ref().is_some_and(|d| d.restart_required) => {
                Some("restart-required")
            }
            Some("enabled") => Some("enabled"),
            _ => None,
        };
        let failure = self
            .decision
            .as_ref()
            .filter(|d| d.phase == "failed")
            .and_then(|d| d.error_code.as_deref())
            .map(|code| {
                if code == "incompatible-version" {
                    "version-error"
                } else {
                    "management-error"
                }
            });
        let offered = !settled && !enabled;
        Projection {
            available,
            loading,
            offered,
            status,
            failure,
            lookup_problem: (!settled).then_some(problem).flatten(),
            enable: offered && (available.is_some() || loading),
        }
    }

    /// Gate an action with the same rules as the visible buttons, and start its pending state.
    pub fn begin_action(&mut self, verb: Verb, catalog: &Catalog) -> bool {
        let view = self.project(catalog);
        if self.name.is_none()
            || self.pending.is_some()
            || view.loading
            || match verb {
                Verb::Enable => !view.enable,
                Verb::Dismiss => !view.offered,
            }
        {
            return false;
        }
        self.pending = Some(verb);
        self.error = None;
        true
    }

    pub fn finish_action(&mut self, result: ActionResult) {
        if self.pending.take().is_none() {
            return;
        }
        self.error = match result {
            ActionResult::Answered => None,
            ActionResult::Lost => Some("transport"),
            ActionResult::Refused(reason) | ActionResult::Unconfirmed(reason) => {
                Some(match reason.as_str() {
                    "unknown" => "unknown",
                    "access-denied" => "access-denied",
                    "not-live-root" => "not-live-root",
                    "closing" => "closing",
                    _ => "unavailable",
                })
            }
        };
    }
}

struct Projection<'a> {
    available: Option<&'a CatalogDetails>,
    loading: bool,
    offered: bool,
    enable: bool,
    status: Option<&'static str>,
    failure: Option<&'static str>,
    lookup_problem: Option<&'static str>,
}

fn click(
    id: &'static str,
    element: Div,
    action: Gesture,
    dispatch: &Dispatch,
    cx: &App,
) -> dsh_ui_prelude::gpui::Stateful<Div> {
    let key = dispatch.clone();
    let click = dispatch.clone();
    let key_action = action.clone();
    element
        .id(id)
        .focusable()
        .tab_index(0)
        .focus_ring(cx)
        .cursor_pointer()
        .on_click(move |_, window, cx| click(action.clone(), window, cx))
        .on_key_down(move |event, window, cx| {
            if !event.is_held && matches!(event.keystroke.key.as_str(), "enter" | "space") {
                cx.stop_propagation();
                key(key_action.clone(), window, cx);
            }
        })
}

fn button(
    id: &'static str,
    text: &'static str,
    primary: bool,
    disabled: bool,
    action: Gesture,
    dispatch: &Dispatch,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    let body = div()
        .flex()
        .items_center()
        .justify_center()
        .h(px(28.))
        .px(px(10.))
        .rounded(px(8.))
        .text_size(px(12.))
        .child(text)
        .when(primary, |b| {
            b.bg(p.alias_button_primary_fill)
                .text_color(p.alias_label_primary_inverted)
        });
    if disabled {
        return body.opacity(0.4).into_any_element();
    }
    click(id, body, action, dispatch, cx)
        .hover(move |s| {
            s.bg(if primary {
                p.alias_button_primary_hover
            } else {
                p.alias_interactive_bg_hover
            })
        })
        .active(move |s| {
            s.bg(if primary {
                p.alias_button_primary_dimmed
            } else {
                p.alias_interactive_bg_active
            })
        })
        .into_any_element()
}

/// Render into the shared action-card frame. The fallback retains the frame's title, brief and dismiss action.
pub fn render(
    card: &Card,
    catalog: &Catalog,
    locale: Locale,
    resolve: &dyn Fn(&LocalizedText) -> String,
    fallback: AnyElement,
    dispatch: &Dispatch,
    cx: &App,
) -> AnyElement {
    let Some(name) = &card.name else {
        return fallback;
    };
    let t = |key| locales::lookup(locale, key).expect("owned recommendation copy");
    let p = cx.theme().palette;
    let view = card.project(catalog);
    let title = view
        .available
        .map_or_else(|| card.title.clone(), |d| resolve(&d.title));
    let description = view.available.map(|d| resolve(&d.description));
    let details = div()
        .relative()
        .flex()
        .flex_col()
        .items_start()
        .min_w_0()
        .m(px(-8.))
        .p(px(8.))
        .rounded(px(8.))
        .child(
            div()
                .text_size(px(16.))
                .line_height(px(24.))
                .font_weight(FontWeight::MEDIUM)
                .child(title),
        )
        .when(view.loading || description.is_some(), |d| {
            d.child(
                div()
                    .w_full()
                    .mt(px(8.))
                    .text_size(px(13.))
                    .line_height(px(22.1))
                    .text_color(p.alias_label_secondary)
                    .when_some(description, |d, value| d.child(value))
                    .when(view.loading, |d| {
                        d.flex().items_center().h(px(22.1)).child(
                            div()
                                .w(dsh_ui_prelude::gpui::relative(0.5))
                                .h(px(10.4))
                                .rounded(px(4.))
                                .bg(p.alias_bg_skeleton),
                        )
                    }),
            )
        });
    let mut body = div().p(px(20.)).child(
        click(
            "recommendation-details",
            details,
            Gesture::OpenDetails(name.clone()),
            dispatch,
            cx,
        )
        .hover(move |s| s.bg(p.alias_interactive_bg_hover)),
    );
    let statuses = [
        view.status,
        view.failure,
        view.lookup_problem,
        if view.offered { card.error } else { None },
    ];
    body = body.children(statuses.into_iter().flatten().map(|key| {
        div()
            .mt(px(16.))
            .pt(px(12.))
            .border_t(px(0.5))
            .border_color(p.alias_border_l1)
            .text_size(px(12.))
            .line_height(px(19.2))
            .text_color(p.alias_label_secondary)
            .child(t(key))
    }));
    if view.offered {
        let busy = card.pending.is_some();
        body = body.child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(12.))
                .mt(px(16.))
                .pt(px(16.))
                .border_t(px(0.5))
                .border_color(p.alias_border_l1)
                .child(
                    div()
                        .text_size(px(12.))
                        .line_height(px(18.))
                        .text_color(p.alias_label_secondary)
                        .child(t("scope")),
                )
                .child(
                    div()
                        .ml_auto()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .when(view.lookup_problem.is_some(), |d| {
                            d.child(button(
                                "recommendation-retry",
                                t("retryLookup"),
                                false,
                                busy,
                                Gesture::RetryLookup,
                                dispatch,
                                cx,
                            ))
                        })
                        .child(button(
                            "recommendation-dismiss",
                            t(if card.pending == Some(Verb::Dismiss) {
                                "working"
                            } else {
                                "dismiss"
                            }),
                            false,
                            busy || view.loading,
                            Gesture::Act(Verb::Dismiss),
                            dispatch,
                            cx,
                        ))
                        .when(view.enable, |d| {
                            d.child(button(
                                "recommendation-enable",
                                t(if card.pending == Some(Verb::Enable) {
                                    "working"
                                } else if card.phase().is_none() {
                                    "enable"
                                } else {
                                    "retry"
                                }),
                                true,
                                busy || view.loading,
                                Gesture::Act(Verb::Enable),
                                dispatch,
                                cx,
                            ))
                        }),
                ),
        );
    }
    div()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(12.))
                .px(px(20.))
                .py(px(10.))
                .bg(p.alias_bg_module_platform)
                .text_size(px(12.))
                .line_height(px(18.))
                .text_color(p.alias_label_secondary)
                .child(t("heading"))
                .child(t("official")),
        )
        .child(body)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_ui_prelude::serde_json::json;

    #[test]
    fn stale_lookup_cannot_publish_and_a_current_refusal_overrides_cache() {
        let mut card = Card::new(String::from("Proposal"), &json!({"name":"example"}), None);
        let mut cache = Catalog::default();
        let stale = card.begin_lookup().unwrap();
        let active = card.begin_lookup().unwrap();
        let available = || {
            Description::Available(CatalogDetails {
                title: LocalizedText::Plain(String::from("Title")),
                description: LocalizedText::Plain(String::new()),
                enabled: false,
            })
        };
        assert!(!card.finish_lookup(stale, Some(available()), &mut cache));
        assert!(card.finish_lookup(active, Some(available()), &mut cache));
        let active = card.begin_lookup().unwrap();
        assert!(card.finish_lookup(
            active,
            Some(Description::Refused(Reason::Closing)),
            &mut cache
        ));
        assert!(!card.begin_action(Verb::Enable, &cache));
        assert!(card.begin_action(Verb::Dismiss, &cache));
    }
}
