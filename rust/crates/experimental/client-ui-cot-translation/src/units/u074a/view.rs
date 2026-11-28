//! Native GPUI presentation of reasoning translation and its preferences.
//!
//! The render trees follow `components.generated.jsxmap` and the package CSS:
//! toolbar rows are flex/wrap with 4px gaps and a 28px minimum height, the
//! reasoning view toggle is a small ghost button offset by -10px, notices use
//! 13/20 secondary text, settings fields use the shared 6px field rhythm, and
//! the loading glyph rotates once per second. Browser-only factory slots and
//! the native text-input seat remain narrow injected render seams.

use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use dsh_experimental_translator::units::u075b::TranslationProvider;
use dsh_ui_prelude::gpui::prelude::*;
use dsh_ui_prelude::gpui::{
    self, Animation, AnimationExt, AnyElement, App, Context, Div, SharedString, Transformation,
    Window, div, px, radians,
};
use dsh_ui_prelude::icons::{IconWeight, icon_asset_path};
use dsh_ui_prelude::locale::Locale;
use dsh_ui_prelude::metrics::radius;
use dsh_ui_prelude::{ActiveTheme, FocusRing};

use super::form::{TranslationFormState, TranslationPreferencesForm};
use super::locales::{form_labels, interpolate, lookup};
use super::translation::{ReasoningTranslation, TranslationState};

/// Labels passed to the reasoning-content factory slot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReasoningContentLabels {
    pub copy: String,
    pub copied: String,
    pub code_title: String,
    pub wrap: String,
    pub unwrap: String,
    pub footnotes: String,
}

impl ReasoningContentLabels {
    pub fn localized(locale: Locale) -> Self {
        Self {
            copy: lookup(locale, "copy").to_owned(),
            copied: lookup(locale, "copied").to_owned(),
            code_title: lookup(locale, "codeTitle").to_owned(),
            wrap: lookup(locale, "wrap").to_owned(),
            unwrap: lookup(locale, "unwrap").to_owned(),
            footnotes: lookup(locale, "footnotes").to_owned(),
        }
    }
}

/// Owner input for `conversation.chat.reasoning.content`.
#[derive(Clone, Debug, PartialEq)]
pub struct ReasoningContentRequest {
    pub text: String,
    pub running: bool,
    pub labels: ReasoningContentLabels,
}

/// Factory seam owned by the chat reasoning renderer. Production integration
/// supplies the markdown renderer; the fallback preserves the exact text and
/// whitespace as native text rather than silently dropping content.
pub type ReasoningContentRenderer =
    Rc<dyn Fn(ReasoningContentRequest, &mut Window, &mut App) -> AnyElement>;

/// Native view state for one expanded reasoning body.
pub struct TranslationBodyView {
    pub locale: Locale,
    pub original_text: String,
    pub running: bool,
    pub translation: TranslationState,
    pub original: bool,
    pub controller: Option<Rc<ReasoningTranslation>>,
    pub content_renderer: Option<ReasoningContentRenderer>,
    pub reduced_motion: bool,
}

impl TranslationBodyView {
    pub fn new(locale: Locale, text: impl Into<String>, running: bool) -> Self {
        let original_text = text.into();
        Self {
            locale,
            translation: TranslationState {
                text: original_text.clone(),
                pending: false,
                failed: false,
            },
            original_text,
            running,
            original: false,
            controller: None,
            content_renderer: None,
            reduced_motion: false,
        }
    }

    /// Apply one owner-frame update exactly as the second React effect does.
    pub fn update_source(&mut self, text: impl Into<String>, running: bool) {
        self.original_text = text.into();
        self.running = running;
        if let Some(controller) = &self.controller {
            controller.update(&self.original_text, running);
        }
    }

    /// Swap the disclosure-owned controller after a provider, language, limit,
    /// or callback identity change. Like React state, the manual original-view
    /// toggle survives this controller replacement.
    pub fn replace_controller(&mut self, controller: Rc<ReasoningTranslation>) {
        if let Some(old) = self.controller.take() {
            old.dispose();
        }
        controller.update(&self.original_text, self.running);
        self.controller = Some(controller);
    }

    /// Receive one publication from the controller callback.
    pub fn set_translation_state(&mut self, state: TranslationState) {
        self.translation = state;
    }

    /// Replace owner text and controller-published translation state together.
    pub fn update(
        &mut self,
        original_text: impl Into<String>,
        running: bool,
        translation: TranslationState,
    ) {
        self.original_text = original_text.into();
        self.running = running;
        self.translation = translation;
    }

    pub fn show_original(&self) -> bool {
        self.original || self.translation.failed
    }

    /// Logical value of `data-translation-state` in the browser oracle.
    pub fn data_translation_state(&self) -> &'static str {
        if self.translation.failed {
            "failed"
        } else if self.translation.pending {
            "pending"
        } else {
            "ready"
        }
    }

    /// Logical value of `data-translation-view` in the browser oracle.
    pub fn data_translation_view(&self) -> &'static str {
        if self.show_original() {
            "original"
        } else {
            "translated"
        }
    }

    fn copy<'a>(&self, key: &'a str) -> &'a str {
        lookup(self.locale, key)
    }
}

impl Drop for TranslationBodyView {
    fn drop(&mut self) {
        if let Some(controller) = self.controller.take() {
            controller.dispose();
        }
    }
}

fn small_ghost_button(
    id: &'static str,
    label: &str,
    disabled: bool,
    cx: &mut Context<TranslationBodyView>,
    action: Option<
        impl Fn(&mut TranslationBodyView, &mut Window, &mut Context<TranslationBodyView>) + 'static,
    >,
) -> gpui::Stateful<Div> {
    let palette = cx.theme().palette;
    let base = div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(px(28.0))
        .px(px(10.0))
        .rounded(px(radius::SM))
        .text_size(px(12.0))
        .line_height(px(18.0))
        .text_color(palette.alias_label_primary)
        .child(SharedString::from(label.to_owned()));
    match (disabled, action) {
        (false, Some(action)) => base
            .tab_index(0)
            .cursor_pointer()
            .focus_ring(cx)
            .hover(move |style| style.bg(palette.alias_interactive_bg_hover))
            .active(move |style| style.bg(palette.alias_interactive_bg_active))
            .on_click(cx.listener(move |view, _, window, cx| action(view, window, cx))),
        _ => base.opacity(0.4),
    }
}

fn loading_indicator(id: &'static str, label: &str, reduced_motion: bool, _cx: &App) -> AnyElement {
    // role="status" and aria-label have no GPUI attribute equivalent yet; the
    // label is retained in the element id and exposed through the view state.
    let _ = label;
    let icon = gpui::svg()
        .path(icon_asset_path("loading-outline", IconWeight::Regular))
        .size(px(14.0));
    if reduced_motion {
        return icon.into_any_element();
    }
    icon.with_animation(
        id,
        Animation::new(Duration::from_millis(1000)).repeat(),
        |image, progress| {
            image.with_transformation(Transformation::rotate(radians(
                progress * std::f32::consts::TAU,
            )))
        },
    )
    .into_any_element()
}

impl Render for TranslationBodyView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = cx.theme().palette;
        let show_original = self.show_original();
        let action_label = self.copy(if show_original {
            "translation"
        } else {
            "original"
        });
        let failed = self.translation.failed;
        let pending = self.translation.pending;

        let mut toggle = small_ghost_button(
            "cot-translation-view-toggle",
            action_label,
            failed,
            cx,
            Some(
                |view: &mut Self, _window: &mut Window, cx: &mut Context<Self>| {
                    view.original = !view.show_original();
                    cx.notify();
                },
            ),
        );
        // `.toolbar > .viewToggle { margin-inline-start: -10px; color: tertiary }`.
        toggle = toggle
            .ml(px(-10.0))
            .text_color(palette.alias_label_tertiary)
            .hover(move |style| style.text_color(palette.alias_label_secondary))
            .focus(move |style| style.text_color(palette.alias_label_secondary))
            .active(move |style| style.text_color(palette.alias_label_secondary));

        let mut toolbar = div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap(px(4.0))
            .min_h(px(28.0))
            .mb(px(4.0))
            .child(toggle);

        if pending {
            toolbar = toolbar.child(loading_indicator(
                "cot-translation-translating",
                self.copy("translating"),
                self.reduced_motion,
                cx,
            ));
        }
        if failed {
            toolbar = toolbar.child(
                div()
                    .text_size(px(13.0))
                    .text_color(palette.alias_label_primary)
                    .child(self.copy("failed")),
            );
            toolbar = toolbar.child(small_ghost_button(
                "cot-translation-retry",
                self.copy("retry"),
                false,
                cx,
                Some(
                    |view: &mut Self, _window: &mut Window, cx: &mut Context<Self>| {
                        if let Some(controller) = &view.controller {
                            controller.retry();
                        }
                        cx.notify();
                    },
                ),
            ));
        }

        let request = ReasoningContentRequest {
            text: if show_original {
                self.original_text.clone()
            } else {
                self.translation.text.clone()
            },
            running: self.running,
            labels: ReasoningContentLabels::localized(self.locale),
        };
        let content = match &self.content_renderer {
            Some(renderer) => renderer(request, _window, cx),
            None => div()
                .text_size(px(14.0))
                .line_height(px(22.0))
                .text_color(palette.alias_label_primary)
                .child(SharedString::from(request.text))
                .into_any_element(),
        };

        div().w_full().child(toolbar).child(content)
    }
}

/// Injected settings actions, mirroring `SettingsFormActions` plus metadata refresh.
#[derive(Clone, Default)]
pub struct TranslationSettingsActions {
    pub edit: Option<Rc<dyn Fn(&'static str, String)>>,
    pub reset_field: Option<Rc<dyn Fn(&'static str)>>,
    pub save: Option<Rc<dyn Fn()>>,
    pub discard: Option<Rc<dyn Fn()>>,
    pub refresh_providers: Option<Rc<dyn Fn()>>,
}

impl TranslationSettingsActions {
    /// Bind the shared form actions exactly as `SettingsFormModel.actions()` does:
    /// edits are synchronous, save is fire-and-forget, discard is explicit, and
    /// provider refresh only invalidates metadata without sending reasoning.
    pub fn bind(form: &Arc<TranslationPreferencesForm>, refresh_providers: Rc<dyn Fn()>) -> Self {
        let edit_form = form.clone();
        let reset_form = form.clone();
        let save_form = form.clone();
        let discard_form = form.clone();
        Self {
            edit: Some(Rc::new(move |field, text| edit_form.edit(field, text))),
            reset_field: Some(Rc::new(move |field| reset_form.reset_field(field))),
            save: Some(Rc::new(move || {
                let form = save_form.clone();
                tokio::spawn(async move { form.save().await });
            })),
            discard: Some(Rc::new(move || discard_form.discard())),
            refresh_providers: Some(refresh_providers),
        }
    }
}

/// Native input seam. The cross-product settings input owns editing, selection,
/// focus, and IME; this lane cannot duplicate that seat without violating the
/// ownership boundary. The fallback renders identical geometry and current text.
pub struct TranslationInputSpec {
    pub id: String,
    pub label: String,
    pub text: String,
    pub disabled: bool,
    pub invalid: bool,
    pub edit: Option<Rc<dyn Fn(String)>>,
}

pub type TranslationInputRenderer =
    Rc<dyn Fn(TranslationInputSpec, &mut Window, &mut App) -> AnyElement>;

/// Native GPUI state for the Plugins-page settings contribution.
pub struct TranslationSettingsView {
    pub locale: Locale,
    pub state: TranslationFormState,
    pub available_providers: Vec<TranslationProvider>,
    pub actions: TranslationSettingsActions,
    pub provider_menu_open: bool,
    pub input_renderer: Option<TranslationInputRenderer>,
    refreshed_providers: bool,
}

impl TranslationSettingsView {
    pub fn new(locale: Locale, state: TranslationFormState) -> Self {
        Self {
            locale,
            state,
            available_providers: Vec::new(),
            actions: TranslationSettingsActions::default(),
            provider_menu_open: false,
            input_renderer: None,
            refreshed_providers: false,
        }
    }

    pub fn copy<'a>(&self, key: &'a str) -> &'a str {
        lookup(self.locale, key)
    }

    pub fn provider_label(&self, provider: TranslationProvider) -> &'static str {
        provider_label(provider, self.locale)
    }

    pub fn missing_provider(&self) -> bool {
        !self.state.provider.text.is_empty()
            && !self
                .available_providers
                .iter()
                .any(|provider| provider.as_str() == self.state.provider.text)
    }

    pub fn paid(&self) -> bool {
        matches!(
            self.state.provider.text.as_str(),
            "deepseek-account" | "deepseek-official"
        )
    }
}

/// Provider label switch from `TranslationSettings.tsx`; unknown future
/// provider strings render verbatim by the caller.
pub fn provider_label(provider: TranslationProvider, locale: Locale) -> &'static str {
    match provider {
        TranslationProvider::Bing => lookup(locale, "bing"),
        TranslationProvider::Google => lookup(locale, "google"),
        TranslationProvider::DeepseekAccount => lookup(locale, "deepseekAccount"),
        TranslationProvider::DeepseekOfficial => lookup(locale, "deepseekOfficial"),
    }
}

fn neutral_tag(label: &str, cx: &App) -> Div {
    let palette = cx.theme().palette;
    div()
        .flex_none()
        .px(px(8.0))
        .py(px(1.0))
        .rounded_full()
        .bg(palette.alias_bg_module_platform)
        .text_size(px(11.0))
        .line_height(px(17.0))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(palette.alias_label_secondary)
        .child(SharedString::from(label.to_owned()))
}

fn notice(text: &str, cx: &App) -> Div {
    div()
        .text_size(px(13.0))
        .line_height(px(20.0))
        .text_color(cx.theme().palette.alias_label_secondary)
        .child(SharedString::from(text.to_owned()))
}

fn tertiary_status(text: &str, cx: &App) -> Div {
    div()
        .mb(px(12.0))
        .text_size(px(12.0))
        .line_height(px(18.0))
        .text_color(cx.theme().palette.alias_label_tertiary)
        .child(SharedString::from(text.to_owned()))
}

fn reset_text_button(
    id: &'static str,
    label: &str,
    disabled: bool,
    cx: &mut Context<TranslationSettingsView>,
    field: &'static str,
) -> gpui::Stateful<Div> {
    let palette = cx.theme().palette;
    let base = div()
        .id(id)
        .text_size(px(12.0))
        .line_height(px(18.0))
        .text_color(palette.alias_label_secondary)
        .child(SharedString::from(label.to_owned()));
    if disabled {
        return base;
    }
    base.tab_index(0)
        .cursor_pointer()
        .focus_ring(cx)
        .hover(move |style| style.text_color(palette.alias_label_primary))
        .on_click(cx.listener(move |view, _, _window, cx| {
            if let Some(reset) = &view.actions.reset_field {
                reset(field);
            }
            cx.notify();
        }))
}

fn settings_small_button(
    id: &'static str,
    label: &str,
    disabled: bool,
    cx: &mut Context<TranslationSettingsView>,
    action: impl Fn(&mut TranslationSettingsView, &mut Context<TranslationSettingsView>) + 'static,
) -> gpui::Stateful<Div> {
    let palette = cx.theme().palette;
    let base = div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .h(px(28.0))
        .px(px(10.0))
        .rounded(px(radius::SM))
        .text_size(px(12.0))
        .line_height(px(18.0))
        .text_color(palette.alias_label_primary)
        .child(SharedString::from(label.to_owned()));
    if disabled {
        return base.opacity(0.4);
    }
    base.tab_index(0)
        .cursor_pointer()
        .focus_ring(cx)
        .hover(move |style| style.bg(palette.alias_interactive_bg_hover))
        .active(move |style| style.bg(palette.alias_interactive_bg_active))
        .on_click(cx.listener(move |view, _, _window, cx| action(view, cx)))
}

fn select_box(
    selected: String,
    disabled: bool,
    invalid: bool,
    open: bool,
    cx: &mut Context<TranslationSettingsView>,
) -> gpui::Stateful<Div> {
    let palette = cx.theme().palette;
    let border = if invalid {
        palette.alias_state_error_primary
    } else {
        palette.alias_border_l4
    };
    let base = div()
        .id("cot-translation-provider-select")
        .min_h(px(32.0))
        .flex()
        .items_center()
        .justify_between()
        .px(px(8.0))
        .border(px(0.5))
        .border_color(border)
        .rounded(px(radius::MD))
        .bg(palette.alias_bg_base)
        .text_color(if disabled {
            palette.alias_label_tertiary
        } else {
            palette.alias_label_primary
        })
        .child(SharedString::from(selected))
        .child("▾");
    if disabled {
        return base;
    }
    let _ = open;
    base.tab_index(0)
        .cursor_pointer()
        .focus_ring(cx)
        .on_click(cx.listener(|view, _, _window, cx| {
            view.provider_menu_open = !view.provider_menu_open;
            cx.notify();
        }))
}

fn provider_menu(
    selected_text: String,
    missing: bool,
    locale: Locale,
    providers: Vec<TranslationProvider>,
    cx: &mut Context<TranslationSettingsView>,
) -> AnyElement {
    let palette = cx.theme().palette;
    let mut menu = div()
        .flex()
        .flex_col()
        .mt(px(2.0))
        .p(px(4.0))
        .rounded(px(radius::MD))
        .border(px(0.5))
        .border_color(palette.alias_border_l3)
        .bg(palette.menu_surface_fill)
        .shadow(cx.theme().elevation_soft(palette.alias_border_l3));

    if missing {
        let provider_name = parse_provider_name(&selected_text)
            .map(|provider| provider_label(provider, locale).to_owned())
            .unwrap_or_else(|| selected_text.clone());
        let label = interpolate(
            lookup(locale, "providerUnavailableOption"),
            &[("provider", &provider_name)],
        );
        menu = menu.child(
            div()
                .px(px(8.0))
                .py(px(4.0))
                .rounded(px(radius::SM))
                .opacity(0.45)
                .child(SharedString::from(label)),
        );
    }
    for provider in providers {
        let label = provider_label(provider, locale);
        let value = provider.as_str().to_owned();
        let selected = value == selected_text;
        menu = menu.child(
            div()
                .id(SharedString::from(format!("cot-provider-{value}")))
                .px(px(8.0))
                .py(px(4.0))
                .rounded(px(radius::SM))
                .cursor_pointer()
                .when(selected, |style| {
                    style.bg(palette.alias_interactive_bg_hover)
                })
                .hover(move |style| style.bg(palette.alias_interactive_bg_hover))
                .child(SharedString::from(label))
                .on_click(cx.listener(move |view, _, _window, cx| {
                    if let Some(edit) = &view.actions.edit {
                        edit("provider", value.clone());
                    }
                    view.provider_menu_open = false;
                    cx.notify();
                })),
        );
    }
    menu.into_any_element()
}

fn parse_provider_name(value: &str) -> Option<TranslationProvider> {
    super::types::parse_provider(value)
}

fn fallback_input(spec: &TranslationInputSpec, cx: &App) -> AnyElement {
    let palette = cx.theme().palette;
    div()
        .h(px(34.0))
        .flex()
        .items_center()
        .px(px(12.0))
        .border(px(0.5))
        .border_color(if spec.invalid {
            palette.alias_state_error_primary
        } else {
            palette.alias_border_l4
        })
        .rounded(px(radius::MD))
        .bg(palette.alias_bg_layer_3)
        .text_size(px(13.0))
        .line_height(px(19.5))
        .text_color(if spec.disabled {
            palette.alias_label_tertiary
        } else {
            palette.alias_label_primary
        })
        .child(SharedString::from(spec.text.clone()))
        .into_any_element()
}

impl Drop for TranslationSettingsView {
    fn drop(&mut self) {
        if let Some(discard) = &self.actions.discard {
            discard();
        }
    }
}

impl Render for TranslationSettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.refreshed_providers {
            self.refreshed_providers = true;
            if let Some(refresh) = &self.actions.refresh_providers {
                refresh();
            }
        }
        let palette = cx.theme().palette;
        let labels = form_labels(self.locale);
        if !self.state.shell.available {
            return tertiary_status(labels.unavailable, cx);
        }

        let disabled = !self.state.shell.writable || self.state.shell.saving;
        let paid = self.paid();
        let mut form = div().flex().flex_col().w_full();
        if !self.state.shell.writable {
            form = form.child(tertiary_status(labels.read_only, cx));
        }

        form = form
            .child(notice(self.copy("privacy"), cx))
            .child(notice(
                self.copy(if paid {
                    "paidNotice"
                } else {
                    "anonymousNotice"
                }),
                cx,
            ))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .flex_wrap()
                            .gap(px(4.0))
                            .min_h(px(28.0))
                            .mb(px(4.0))
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .text_color(palette.alias_label_primary)
                                    .child(self.copy("provider")),
                            )
                            .when(self.state.provider.overridden, |head| {
                                head.child(neutral_tag(self.copy("overridden"), cx)).child(
                                    settings_small_button(
                                        "cot-provider-reset",
                                        self.copy("reset"),
                                        disabled,
                                        cx,
                                        |view, cx| {
                                            if let Some(reset) = &view.actions.reset_field {
                                                reset("provider");
                                            }
                                            cx.notify();
                                        },
                                    ),
                                )
                            }),
                    )
                    .child(select_box(
                        self.selected_provider_label(),
                        disabled,
                        self.state.provider.invalid,
                        self.provider_menu_open,
                        cx,
                    ))
                    .when(self.provider_menu_open, |field| {
                        field.child(provider_menu(
                            self.state.provider.text.clone(),
                            self.missing_provider(),
                            self.locale,
                            self.available_providers.clone(),
                            cx,
                        ))
                    })
                    .when(self.state.provider.invalid, |field| {
                        field.child(
                            div()
                                .text_size(px(12.0))
                                .line_height(px(18.0))
                                .text_color(palette.alias_state_error_primary)
                                .child(self.copy("invalidProvider")),
                        )
                    })
                    .when(
                        self.missing_provider() && !self.state.provider.invalid,
                        |field| field.child(notice(self.copy("providerUnavailable"), cx)),
                    ),
            );

        let language = self.state.target_language.clone();
        let input_spec = TranslationInputSpec {
            id: "cot-translation-target-language".to_owned(),
            label: self.copy("targetLanguage").to_owned(),
            text: language.text.clone(),
            disabled,
            invalid: language.invalid,
            edit: self.actions.edit.clone().map(|edit| {
                Rc::new(move |text| edit("targetLanguage", text)) as Rc<dyn Fn(String)>
            }),
        };
        let input = match &self.input_renderer {
            Some(renderer) => renderer(input_spec.clone_for_renderer(), window, cx),
            None => fallback_input(&input_spec, cx),
        };
        form = form.child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .py(px(12.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_size(px(13.0))
                                .line_height(px(19.5))
                                .text_color(palette.alias_label_primary)
                                .child(self.copy("targetLanguage")),
                        )
                        .when(language.overridden, |head| {
                            head.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(neutral_tag(self.copy("overridden"), cx))
                                    .child(reset_text_button(
                                        "cot-language-reset",
                                        self.copy("reset"),
                                        disabled,
                                        cx,
                                        "targetLanguage",
                                    )),
                            )
                        }),
                )
                .child(input)
                .child(
                    div()
                        .text_size(px(12.0))
                        .line_height(px(18.0))
                        .text_color(if language.invalid {
                            palette.alias_state_error_primary
                        } else {
                            palette.alias_label_tertiary
                        })
                        .child(self.copy(if language.invalid {
                            "invalidLanguage"
                        } else {
                            "targetLanguageHint"
                        })),
                ),
        );

        let blocked =
            !self.state.shell.dirty || self.state.shell.invalid || self.state.shell.saving;
        let save_label = if self.state.shell.saving {
            labels.saving
        } else {
            labels.save
        };
        let mut save = div()
            .id("cot-translation-save")
            .px(px(14.0))
            .py(px(5.0))
            .rounded(px(radius::MD))
            .text_size(px(13.0))
            .line_height(px(19.5))
            .bg(palette.alias_label_primary)
            .text_color(palette.alias_bg_layer_3)
            .child(save_label);
        if blocked {
            save = save.opacity(0.4);
        } else {
            save = save
                .tab_index(0)
                .cursor_pointer()
                .focus_ring(cx)
                .on_click(cx.listener(|view, _, _window, _cx| {
                    if let Some(save) = &view.actions.save {
                        save();
                    }
                }));
        }
        form.child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .pt(px(16.0))
                .when(self.state.shell.failed, |footer| {
                    footer.child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(12.0))
                            .line_height(px(18.0))
                            .text_color(palette.alias_state_error_primary)
                            .child(labels.save_failed),
                    )
                })
                .child(save),
        )
    }
}

impl TranslationSettingsView {
    fn selected_provider_label(&self) -> String {
        if self.missing_provider() {
            let provider_name = parse_provider_name(&self.state.provider.text)
                .map(|provider| provider_label(provider, self.locale).to_owned())
                .unwrap_or_else(|| self.state.provider.text.clone());
            interpolate(
                lookup(self.locale, "providerUnavailableOption"),
                &[("provider", &provider_name)],
            )
        } else {
            parse_provider_name(&self.state.provider.text)
                .map(|provider| provider_label(provider, self.locale).to_owned())
                .unwrap_or_else(|| self.state.provider.text.clone())
        }
    }
}

impl TranslationInputSpec {
    fn clone_for_renderer(&self) -> Self {
        Self {
            id: self.id.clone(),
            label: self.label.clone(),
            text: self.text.clone(),
            disabled: self.disabled,
            invalid: self.invalid,
            edit: self.edit.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_attributes_match_state_projection() {
        let mut view = TranslationBodyView::new(Locale::En, "original", false);
        assert_eq!(view.data_translation_state(), "ready");
        assert_eq!(view.data_translation_view(), "translated");
        view.translation.pending = true;
        assert_eq!(view.data_translation_state(), "pending");
        view.translation.failed = true;
        assert_eq!(view.data_translation_state(), "failed");
        assert_eq!(view.data_translation_view(), "original");
    }

    #[test]
    fn provider_copy_is_exact() {
        assert_eq!(
            provider_label(TranslationProvider::Bing, Locale::En),
            "Bing"
        );
        assert_eq!(
            provider_label(TranslationProvider::DeepseekOfficial, Locale::Zh),
            "DeepSeek Flash · 官方 API（付费）"
        );
    }
}
