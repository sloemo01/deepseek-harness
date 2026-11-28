//! Browser platform adapters for theme, locale, keyboard, clipboard, focus,
//! and document shell behavior.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use dsh_client_ui_core::{
    locale::{Locale, MessageCatalog, PresentationCopy},
    locale::{BrowserChromeCopy, Locale, MessageCatalog},
    shortcuts::{
        BindingIssue, NormalizedBinding, ShortcutBinding, ShortcutModifier, ShortcutPlatform,
        ShortcutRuntime, binding_issue, normalize_binding,
    },
    theme::{ColorScheme, FontSettings, ThemeMode},
};
use leptos::prelude::*;
use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use wasm_bindgen_futures::JsFuture;

use crate::primitives::Button;

/// One registered capture/non-capture document listener.
pub struct EventGuard {
    target: web_sys::EventTarget,
    event: &'static str,
    callback: Closure<dyn FnMut(web_sys::Event)>,
    capture: bool,
}

impl EventGuard {
    fn new(
        target: web_sys::EventTarget,
        event: &'static str,
        capture: bool,
        callback: impl FnMut(web_sys::Event) + 'static,
    ) -> Result<Self, JsValue> {
        let callback = Closure::wrap(Box::new(callback) as Box<dyn FnMut(web_sys::Event)>);
        target.add_event_listener_with_callback_and_bool(
            event,
            callback.as_ref().unchecked_ref(),
            capture,
        )?;
        Ok(Self {
            target,
            event,
            callback,
            capture,
        })
    }
}

impl Drop for EventGuard {
    fn drop(&mut self) {
        let _ = self.target.remove_event_listener_with_callback_and_bool(
            self.event,
            self.callback.as_ref().unchecked_ref(),
            self.capture,
        );
    }
}

fn window_target() -> web_sys::EventTarget {
    window().unchecked_into()
}

fn document_target() -> web_sys::EventTarget {
    document().unchecked_into()
}

/// Current browser color-scheme media query.
pub fn system_color_scheme() -> ColorScheme {
    let dark = window()
        .match_media("(prefers-color-scheme: dark)")
        .ok()
        .flatten()
        .is_some_and(|query| query.matches());
    if dark {
        ColorScheme::Dark
    } else {
        ColorScheme::Light
    }
}

fn write_theme_class(
    element: &web_sys::Element,
    scheme: ColorScheme,
    reduced_motion: bool,
    font_size: Option<u32>,
) {
    let theme_class = match scheme {
        ColorScheme::Light => "dsh-theme-light",
        ColorScheme::Dark => "dsh-theme-dark",
    };
    let platform_class = match detect_shortcut_platform() {
        ShortcutPlatform::MacOs => "dsh-platform-macos",
        ShortcutPlatform::Windows => "dsh-platform-windows",
        ShortcutPlatform::Linux => "dsh-platform-linux",
    };
    let mut classes = element
        .get_attribute("class")
        .unwrap_or_default()
        .split_whitespace()
        .filter(|class| {
            !matches!(
                *class,
                "dsh-theme-light"
                    | "dsh-theme-dark"
                    | "dsh-platform-macos"
                    | "dsh-platform-windows"
                    | "dsh-platform-linux"
                    | "dsh-reduced-motion"
            ) && !class.starts_with("dsh-font-text-")
        })
        .map(str::to_owned)
        .collect::<Vec<_>>();
    classes.push(theme_class.to_owned());
    classes.push(platform_class.to_owned());
    if reduced_motion {
        classes.push("dsh-reduced-motion".to_owned());
    }
    if let Some(font_size) = font_size {
        classes.push(format!("dsh-font-text-{font_size}"));
    }
    let _ = element.set_attribute("class", &classes.join(" "));
}

fn browser_reduced_motion() -> bool {
    window()
        .match_media("(prefers-reduced-motion: reduce)")
        .ok()
        .flatten()
        .is_some_and(|query| query.matches())
}

fn remove_body_property(name: &str) {
    if let Some(body) = document().body() {
        let _ = body.style().remove_property(name);
    }
}

fn set_or_remove_body_property(name: &str, value: Option<&str>) {
    if let Some(value) = value {
        set_body_property(name, value);
    } else {
        remove_body_property(name);
    }
}

/// Install one resolved theme on document and body attributes/properties.
/// The built-in light/dark palettes themselves live in the compiled external
/// design-platform stylesheet; runtime writes are limited to native UA chrome
/// and user-configured font overrides, matching the oracle theme presenter.
pub fn install_theme(scheme: ColorScheme, mode: ThemeMode, fonts: &FontSettings) {
fn theme_class(scheme: ColorScheme) -> &'static str {
    match scheme {
        ColorScheme::Light => "dsh-theme-light",
        ColorScheme::Dark => "dsh-theme-dark",
    }
}

fn platform_class() -> &'static str {
    let platform = window()
        .navigator()
        .platform()
        .unwrap_or_default()
        .to_ascii_lowercase();
    if platform.contains("win") {
        "dsh-platform-windows"
    } else if platform.contains("mac") {
        "dsh-platform-macos"
    } else {
        "dsh-platform-linux"
    }
}

fn install_theme_class(element: &web_sys::Element, scheme: ColorScheme, reduced_motion: bool) {
    let classes = element.class_list();
    let _ = classes.remove_4(
        "dsh-theme-light",
        "dsh-theme-dark",
        "dsh-reduced-motion",
        "dsh-custom-titlebar",
    );
    let _ = classes.remove_3(
        "dsh-platform-macos",
        "dsh-platform-windows",
        "dsh-platform-linux",
    );
    let _ = classes.add_2(theme_class(scheme), platform_class());
    if reduced_motion {
        let _ = classes.add_1("dsh-reduced-motion");
    }
    if platform_class() == "dsh-platform-windows" {
        let _ = classes.add_1("dsh-custom-titlebar");
    }
}

fn install_browser_theme(
    scheme: ColorScheme,
    mode: ThemeMode,
    fonts: &FontSettings,
    reduced_motion: bool,
) {
/// Install one resolved theme as semantic classes and attributes.
///
/// Palette values live in the external `theme.css` artifact. This adapter only
/// changes class tokens, so it remains functional with `style-src 'self'` and
/// performs no runtime inline-style or `<style>` injection. User font-family
/// lists are intentionally not written as inline CSS; a deployment that enables
/// those settings must provide them through a generated external stylesheet.
/// Validated integer text sizes use the finite `dsh-font-text-*` token sheet.
pub fn install_theme(scheme: ColorScheme, mode: ThemeMode, fonts: &FontSettings) {
    let reduced_motion = browser_reduced_motion();
    let font_size = fonts.size_px.and_then(|size| {
        let size = size.round();
        (size >= 10.0 && size <= 22.0).then_some(size as u32)
    });
    if let Some(root) = document().document_element() {
        let mode = match mode {
            ThemeMode::Light => "light",
            ThemeMode::Dark => "dark",
            ThemeMode::System => "system",
        };
        let _ = root.set_attribute("data-ds-theme-source", mode);
        let _ = root.set_attribute("data-ds-color-scheme", scheme.as_str());
        write_theme_class(&root, scheme, reduced_motion, font_size);
    }
    set_root_property("color-scheme", scheme.as_str());
    if let Some(root) = document().document_element() {
        install_theme_class(&root, scheme, reduced_motion);
    }
    if let Some(body) = document().body() {
        install_theme_class(&body, scheme, reduced_motion);
        if scheme == ColorScheme::Dark {
            let _ = body.set_attribute("data-ds-dark-theme", "");
        } else {
            let _ = body.remove_attribute("data-ds-dark-theme");
        }
    }
    set_or_remove_body_property("--dsh-font-family-text", fonts.text_family.as_deref());
    set_or_remove_body_property("--dsh-font-family-code", fonts.code_family.as_deref());
    if let Some(size) = fonts.size_px {
        set_body_property("--dsh-content-font-size", &format!("{size}px"));
    } else {
        remove_body_property("--dsh-content-font-size");
        write_theme_class(&body, scheme, reduced_motion, font_size);
    }
}

/// Install one resolved theme on document and body attributes/properties.
/// Reduced-motion media is not known by this non-reactive helper, so it only
/// replaces appearance and platform classes and never fabricates that state.
pub fn install_theme(scheme: ColorScheme, mode: ThemeMode, fonts: &FontSettings) {
    install_browser_theme(scheme, mode, fonts, false);
}

fn system_reduced_motion() -> bool {
    window()
        .match_media("(prefers-reduced-motion: reduce)")
        .ok()
        .flatten()
        .is_some_and(|query| query.matches())
}

/// Reactive browser theme binding. It follows system color-scheme changes,
/// selects the compiled external palette through the same dark-theme selector
/// used by the oracle stylesheets, and publishes user font overrides.
/// installs external-token classes, and publishes the same dark-theme selector
/// used by the oracle stylesheets.
#[component]
pub fn ThemeBinding(
    #[prop(into)] mode: Signal<ThemeMode>,
    #[prop(into)] fonts: Signal<FontSettings>,
) -> impl IntoView {
    let system = RwSignal::new(system_color_scheme());
    let reduced_motion = RwSignal::new(system_reduced_motion());
    let media_guard = StoredValue::new_local(None);
    let motion_guard = StoredValue::new_local(None);
    if let Ok(Some(media)) = window().match_media("(prefers-color-scheme: dark)") {
        if let Ok(guard) = EventGuard::new(
            media.unchecked_into::<web_sys::EventTarget>(),
            "change",
            false,
            move |_| {
                system.set(system_color_scheme());
            },
        ) {
            media_guard.set_value(Some(guard));
        }
    }
    if let Ok(Some(media)) = window().match_media("(prefers-reduced-motion: reduce)") {
        if let Ok(guard) = EventGuard::new(
            media.unchecked_into::<web_sys::EventTarget>(),
            "change",
            false,
            move |_| {
                reduced_motion.set(system_reduced_motion());
            },
        ) {
            motion_guard.set_value(Some(guard));
        }
    }

    Effect::new(move |_| {
        let mode = mode.get();
        install_browser_theme(
            mode.resolve(system.get()),
            mode,
            &fonts.get(),
            reduced_motion.get(),
        );
    });
}

/// Resolve the browser locale using the oracle ordering: an explicit settings
/// preference first, then each browser language tag in order, then English.
pub fn detect_browser_locale(preference: Option<&str>) -> Locale {
    if let Some(locale) = preference.and_then(Locale::from_tag) {
        return locale;
    }
    let navigator = window().navigator();
    let languages = js_sys::Reflect::get(navigator.as_ref(), &JsValue::from_str("languages"))
        .ok()
        .and_then(|value| value.dyn_into::<js_sys::Array>().ok())
        .map(|languages| {
            languages
                .iter()
                .filter_map(|value| value.as_string())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    languages
        .iter()
        .find_map(|tag| Locale::from_tag(tag))
        .or_else(|| navigator.language().as_deref().and_then(Locale::from_tag))
        .unwrap_or_default()
}

/// Derive the fixed chrome-copy projection from a locale signal.
///
/// The full generated catalog is transient construction state here; retained
/// reactive state is the bounded [`BrowserChromeCopy`] value. Locale changes
/// replace that fixed-size value rather than appending or caching per-component
/// copies.
pub fn chrome_copy(locale: RwSignal<Locale>) -> Memo<BrowserChromeCopy> {
    Memo::new(move |_| {
        let catalog = MessageCatalog::new(locale.get());
        BrowserChromeCopy::resolve(&catalog)
    })
}

/// Install the active document language and expose no render output.
#[component]
pub fn LocaleBinding(#[prop(into)] locale: Signal<Locale>) -> impl IntoView {
    Effect::new(move |_| {
        let locale = locale.get();
        if let Some(root) = document().document_element() {
            let _ = root.set_attribute("lang", locale.as_tag());
            let _ = root.set_attribute("data-dsh-locale", locale.as_tag());
        }
    });
}

/// Browser language tags in preference order, falling back to the singular
/// legacy `navigator.language` when the array is unavailable or empty.
pub fn browser_languages() -> Vec<String> {
    let navigator = window().navigator();
    let languages = navigator
        .languages()
        .iter()
        .filter_map(|value| value.as_string())
        .collect::<Vec<_>>();
    if languages.is_empty() {
        navigator.language().into_iter().collect()
    } else {
        languages
    }
}

/// Resolve a registered explicit preference before ordered browser tags. Tags
/// match by exact supported id where available and otherwise by primary subtag;
/// English remains the terminal fallback through `Locale::default()`.
pub fn resolve_browser_locale(preference: Option<&str>, languages: &[String]) -> Locale {
    preference
        .and_then(Locale::from_tag)
        .or_else(|| languages.iter().find_map(|tag| Locale::from_tag(tag)))
        .unwrap_or_default()
}

/// Create and register the browser-selected locale signal and catalog context.
/// The returned signal remains writable so settings code can install an
/// explicit selection after boot without replacing renderer context.
pub fn provide_browser_locale(preference: Option<&str>) -> RwSignal<Locale> {
    let locale = resolve_browser_locale(preference, &browser_languages());
    provide_locale(RwSignal::new(locale))
}

/// Shared catalog ownership for one Leptos composition. Locale switches mutate
/// only the locale discriminator; the generated dictionary table is shared
/// process-wide, never rebuilt, and renderers borrow it synchronously.
pub type SharedMessageCatalog = MessageCatalog;

/// Register a locale signal and its shared message catalog as Leptos context
/// for presentation adapters.
pub fn provide_locale(locale: RwSignal<Locale>) -> RwSignal<Locale> {
    provide_context(locale);
    let catalog = RwSignal::new(MessageCatalog::new(locale.get_untracked()));
    Effect::new(move |_| {
        let locale = locale.get();
        catalog.update(|current| current.set_locale(locale));
    });
    provide_context(catalog);
    locale
}

/// Read the nearest locale signal supplied by the composition root.
pub fn use_locale() -> Option<RwSignal<Locale>> {
    use_context()
}

/// Read the shared catalog installed by `provide_locale`. A missing catalog is
/// composition misconfiguration and fails loudly instead of silently rendering
/// English copy.
pub fn use_message_catalog() -> RwSignal<SharedMessageCatalog> {
    use_context().expect("Leptos presentation requires platform::provide_locale")
}

/// Resolve one typed copy key reactively from the shared catalog.
pub fn localized_copy(
    catalog: RwSignal<SharedMessageCatalog>,
    key: PresentationCopy,
) -> Signal<String> {
    Signal::derive(move || catalog.with(|catalog| key.resolve(catalog)))
}

/// Browser document title projection matching the oracle rule:
/// session title em-dash product title while a session is shown, otherwise the
/// product title; product title is restored on disposal.
#[component]
pub fn DocumentTitle(
    #[prop(into)] product_title: TextProp,
    #[prop(into)] session_title: Signal<Option<String>>,
    #[prop(into)] show_session_title: Signal<bool>,
) -> impl IntoView {
    let restore = product_title.clone();
    Effect::new(move |_| {
        let product = product_title.get().to_string();
        let title = if show_session_title.get() {
            session_title.get()
        } else {
            None
        };
        document().set_title(&match title {
            Some(title) if !title.is_empty() => format!("{title} — {product}"),
            _ => product,
        });
    });
    on_cleanup(move || {
        document().set_title(&restore.get());
    });
}

/// Install a reactive beforeunload guard. The composition root owns whether
/// unsaved state exists; this adapter only performs the browser interaction.
#[component]
pub fn BeforeUnloadGuard(#[prop(into)] enabled: Signal<bool>) -> impl IntoView {
    let guard = EventGuard::new(window_target(), "beforeunload", false, move |event| {
        if enabled.get() {
            event.prevent_default();
            let event: web_sys::BeforeUnloadEvent = event.unchecked_into();
            event.set_return_value("");
        }
    })
    .ok();
    StoredValue::new_local(guard);
}

/// Whether keyboard or pointer input last owned focus.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InputModality {
    Keyboard,
    Pointer,
}

impl InputModality {
    fn as_str(self) -> &'static str {
        match self {
            Self::Keyboard => "keyboard",
            Self::Pointer => "pointer",
        }
    }
}

/// Document-wide input-modality listener owner.
pub struct InputModalityGuard {
    #[allow(dead_code)]
    guards: Vec<EventGuard>,
}

fn publish_input_modality(modality: InputModality) {
    if let Some(root) = document().document_element() {
        let _ = root.set_attribute("data-input-modality", modality.as_str());
    }
}

/// Install pointer/keyboard modality tracking used by focus rings and tooltips.
pub fn install_input_modality() -> Result<InputModalityGuard, JsValue> {
    let pointer_owns_focus = Rc::new(Cell::new(false));
    let key_focus_origin = Rc::new(RefCell::new(None::<web_sys::EventTarget>));
    let mut guards = Vec::new();

    guards.push(EventGuard::new(window_target(), "pointerdown", true, {
        let pointer_owns_focus = Rc::clone(&pointer_owns_focus);
        let key_focus_origin = Rc::clone(&key_focus_origin);
        move |_| {
            pointer_owns_focus.set(true);
            *key_focus_origin.borrow_mut() = None;
            publish_input_modality(InputModality::Pointer);
        }
    })?);

    guards.push(EventGuard::new(window_target(), "keydown", true, {
        let pointer_owns_focus = Rc::clone(&pointer_owns_focus);
        let key_focus_origin = Rc::clone(&key_focus_origin);
        move |event| {
            let event: web_sys::KeyboardEvent = event.unchecked_into();
            *key_focus_origin.borrow_mut() = event.target();
            if event.is_composing() {
                return;
            }
            let key = event.key();
            let navigation = matches!(key.as_str(), "Tab" | "Home" | "End" | "PageUp" | "PageDown")
                || key.starts_with("Arrow");
            if navigation {
                pointer_owns_focus.set(false);
                publish_input_modality(InputModality::Keyboard);
            }
        }
    })?);

    guards.push(EventGuard::new(window_target(), "focusin", true, {
        let pointer_owns_focus = Rc::clone(&pointer_owns_focus);
        let key_focus_origin = Rc::clone(&key_focus_origin);
        move |event| {
            if key_focus_origin.borrow().is_none() || event.target() == *key_focus_origin.borrow() {
                return;
            }
            *key_focus_origin.borrow_mut() = None;
            if pointer_owns_focus.get() {
                pointer_owns_focus.set(false);
                publish_input_modality(InputModality::Keyboard);
            }
        }
    })?);

    guards.push(EventGuard::new(window_target(), "blur", false, {
        let key_focus_origin = Rc::clone(&key_focus_origin);
        move |_| *key_focus_origin.borrow_mut() = None
    })?);

    publish_input_modality(InputModality::Keyboard);
    Ok(InputModalityGuard { guards })
}

/// IME composition lifetime for local keyboard handlers.
pub struct CompositionGuard {
    composing: Rc<Cell<bool>>,
    ended: Rc<Cell<bool>>,
    #[allow(dead_code)]
    guards: Vec<EventGuard>,
}

impl CompositionGuard {
    /// Observe composition until its closing key is released or consumed.
    pub fn new() -> Result<Self, JsValue> {
        let composing = Rc::new(Cell::new(false));
        let ended = Rc::new(Cell::new(false));
        let mut guards = Vec::new();
        guards.push(EventGuard::new(
            document_target(),
            "compositionstart",
            true,
            {
                let composing = Rc::clone(&composing);
                move |_| composing.set(true)
            },
        )?);
        guards.push(EventGuard::new(
            document_target(),
            "compositionend",
            true,
            {
                let composing = Rc::clone(&composing);
                let ended = Rc::clone(&ended);
                move |_| {
                    composing.set(false);
                    ended.set(true);
                }
            },
        )?);
        guards.push(EventGuard::new(document_target(), "keyup", true, {
            let ended = Rc::clone(&ended);
            move |_| ended.set(false)
        })?);
        guards.push(EventGuard::new(window_target(), "blur", false, {
            let composing = Rc::clone(&composing);
            let ended = Rc::clone(&ended);
            move |_| {
                composing.set(false);
                ended.set(false);
            }
        })?);
        Ok(Self {
            composing,
            ended,
            guards,
        })
    }

    /// Whether a keydown belongs to composition and must not trigger commands.
    pub fn guards(&self, event: &web_sys::KeyboardEvent) -> bool {
        let guarded = self.composing.get()
            || self.ended.get()
            || event.is_composing()
            || event.key_code() == 229;
        self.ended.set(false);
        guarded
    }
}

/// Keyboard shortcut dispatch owner.
pub struct KeyboardShortcutGuard {
    #[allow(dead_code)]
    composition: Rc<CompositionGuard>,
    #[allow(dead_code)]
    keydown: EventGuard,
}

fn modifiers_from_event(event: &web_sys::KeyboardEvent) -> Vec<ShortcutModifier> {
    let mut modifiers = Vec::new();
    if event.ctrl_key() {
        modifiers.push(ShortcutModifier::Control);
    }
    if event.alt_key() {
        modifiers.push(ShortcutModifier::Alt);
    }
    if event.shift_key() {
        modifiers.push(ShortcutModifier::Shift);
    }
    if event.meta_key() {
        modifiers.push(ShortcutModifier::Meta);
    }
    modifiers
}

/// Convert a physical browser keydown into a canonical non-chord binding.
pub fn binding_from_event(
    event: &web_sys::KeyboardEvent,
    platform: ShortcutPlatform,
) -> Result<NormalizedBinding, BindingIssue> {
    normalize_binding(
        &ShortcutBinding {
            code: event.code(),
            second_code: None,
            modifiers: modifiers_from_event(event),
        },
        platform,
    )
}

/// Install browser physical-key dispatch. The callback receives only
/// combinations admitted by browser reservation rules; returning true consumes
/// the event. IME-composition keydowns never dispatch.
pub fn install_keyboard_shortcuts(
    platform: ShortcutPlatform,
    callback: impl Fn(web_sys::KeyboardEvent, NormalizedBinding) -> bool + 'static,
) -> Result<KeyboardShortcutGuard, JsValue> {
    let composition = CompositionGuard::new()?;
    let guard_composition = Rc::new(composition);
    let closure_composition = Rc::clone(&guard_composition);
    let keydown = EventGuard::new(document_target(), "keydown", true, move |event| {
        let event: web_sys::KeyboardEvent = event.unchecked_into();
        if closure_composition.guards(&event) {
            return;
        }
        if let Ok(binding) = binding_from_event(&event, platform) {
            if binding_issue(&binding, ShortcutRuntime::Web, platform).is_none()
                && callback(event.clone(), binding)
            {
                event.prevent_default();
                event.stop_propagation();
            }
        }
    })?;
    Ok(KeyboardShortcutGuard {
        composition: guard_composition,
        keydown,
    })
}

/// Best-effort browser platform detection for shortcut rules.
pub fn detect_shortcut_platform() -> ShortcutPlatform {
    let platform = window()
        .navigator()
        .platform()
        .unwrap_or_default()
        .to_ascii_lowercase();
    if platform.contains("mac") {
        ShortcutPlatform::MacOs
    } else if platform.contains("win") {
        ShortcutPlatform::Windows
    } else {
        ShortcutPlatform::Linux
    }
}

/// Result of a clipboard write.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ClipboardWriteOutcome {
    Copied,
    Denied,
}

fn fallback_clipboard_write(text: &str) -> bool {
    let focused = document()
        .active_element()
        .and_then(|element| element.dyn_into::<web_sys::HtmlElement>().ok());
    let Ok(element) = document().create_element("textarea") else {
        return false;
    };
    let textarea: web_sys::HtmlTextAreaElement = element.unchecked_into();
    textarea.set_value(text);
    textarea.set_read_only(true);
    let _ = textarea.set_attribute("class", "dsh-offscreen");
    textarea.set_class_name("dsh-offscreen");
    let Some(body) = document().body() else {
        return false;
    };
    if body.append_child(&textarea).is_err() {
        return false;
    }
    textarea.select();
    let copied = js_sys::Reflect::get(document().as_ref(), &JsValue::from_str("execCommand"))
        .ok()
        .and_then(|value| value.dyn_into::<js_sys::Function>().ok())
        .and_then(|exec| {
            exec.call1(document().as_ref(), &JsValue::from_str("copy"))
                .ok()
        })
        .and_then(|result| result.as_bool())
        .unwrap_or(false);
    textarea.remove();
    if let Some(focused) = focused {
        let _ = focused.focus();
    }
    copied
}

/// Write text to the clipboard, preferring the async Clipboard API and falling
/// back to the transient-activation textarea copy path. Denial is explicit and
/// never thrown through the UI.
pub async fn write_clipboard(text: &str) -> ClipboardWriteOutcome {
    let navigator = window().navigator();
    let clipboard_value = js_sys::Reflect::get(navigator.as_ref(), &JsValue::from_str("clipboard"))
        .unwrap_or(JsValue::UNDEFINED);
    if !clipboard_value.is_undefined() {
        let clipboard: web_sys::Clipboard = clipboard_value.unchecked_into();
        if JsFuture::from(clipboard.write_text(text)).await.is_ok() {
            return ClipboardWriteOutcome::Copied;
        }
    }
    if fallback_clipboard_write(text) {
        ClipboardWriteOutcome::Copied
    } else {
        ClipboardWriteOutcome::Denied
    }
}

/// Copy button with visible success and nonfatal denial feedback.
#[component]
pub fn ClipboardCopyButton(
    #[prop(into)] text: TextProp,
    #[prop(into)] label: TextProp,
    #[prop(into)] copied_label: TextProp,
    #[prop(into)] denied_label: TextProp,
) -> impl IntoView {
    let state = RwSignal::new("idle");
    view! {
        <Button
            variant=crate::primitives::ButtonVariant::Ghost
            on_click=Callback::new(move |_| {
                let text = text.get().to_string();
                wasm_bindgen_futures::spawn_local(async move {
                    state.set(match write_clipboard(&text).await {
                        ClipboardWriteOutcome::Copied => "copied",
                        ClipboardWriteOutcome::Denied => "denied",
                    });
                });
            })
        >
            {move || match state.get() {
                "copied" => copied_label.get().to_string(),
                "denied" => denied_label.get().to_string(),
                _ => label.get().to_string(),
            }}
        </Button>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browser_locale_resolution_prefers_explicit_then_ordered_tags() {
        let tags = |values: &[&str]| {
            values
                .iter()
                .map(|value| (*value).to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            resolve_browser_locale(Some("fr-FR"), &tags(&["zh-CN"])),
            Locale::Fr
        );
        assert_eq!(
            resolve_browser_locale(None, &tags(&["und", "pt-BR"])),
            Locale::Pt
        );
        assert_eq!(resolve_browser_locale(None, &tags(&["und"])), Locale::En);
    }
}
