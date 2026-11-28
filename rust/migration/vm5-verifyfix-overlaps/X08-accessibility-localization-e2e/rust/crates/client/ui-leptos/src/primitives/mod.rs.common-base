//! Replaceable DOM primitives used by the browser shell.
//!
//! These components are presentation-only: they receive data and callbacks and
//! do not know about sessions, controllers, transports, or host services.

use leptos::prelude::*;
use wasm_bindgen::JsCast;

/// Button visual treatment.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ButtonVariant {
    #[default]
    Primary,
    Secondary,
    Ghost,
    Danger,
}

impl ButtonVariant {
    fn as_str(self) -> &'static str {
        match self {
            Self::Primary => "primary",
            Self::Secondary => "secondary",
            Self::Ghost => "ghost",
            Self::Danger => "danger",
        }
    }
}

/// Accessible button primitive.
#[component]
pub fn Button(
    children: Children,
    #[prop(optional)] variant: ButtonVariant,
    #[prop(optional)] disabled: bool,
    #[prop(optional)] pressed: Option<bool>,
    #[prop(optional, into)] aria_label: Option<TextProp>,
    #[prop(optional)] on_click: Option<Callback<leptos::ev::MouseEvent>>,
) -> impl IntoView {
    view! {
        <button
            type="button"
            class="dsh-button"
            data-variant=variant.as_str()
            disabled=disabled
            aria-pressed=pressed.map(|value| value.to_string())
            aria-label=aria_label.map(|label| label.get().to_string())
            on:click=move |event| {
                if let Some(on_click) = on_click {
                    on_click.run(event);
                }
            }
        >
            {children()}
        </button>
    }
}

/// Menu surface with roving keyboard selection among enabled menu items.
#[component]
pub fn Menu(
    children: Children,
    #[prop(optional, into)] aria_label: Option<TextProp>,
    #[prop(optional)] on_close: Option<Callback<()>>,
) -> impl IntoView {
    let menu_ref = NodeRef::<leptos::html::Div>::new();
    view! {
        <div
            node_ref=menu_ref
            class="dsh-menu-surface"
            role="menu"
            tabindex="-1"
            aria-label=aria_label.map(|label| label.get().to_string())
            on:keydown=move |event: leptos::ev::KeyboardEvent| {
                let key = event.key();
                let horizontal = key == "ArrowDown" || key == "ArrowUp" || key == "Home" || key == "End";
                if key == "Escape" {
                    event.prevent_default();
                    if let Some(on_close) = on_close {
                        on_close.run(());
                    }
                } else if horizontal {
                    event.prevent_default();
                    if let Some(menu) = menu_ref.get() {
                        focus_menu_item(&menu, &key);
                    }
                }
            }
        >
            {children()}
        </div>
    }
}

fn focus_menu_item(menu: &web_sys::HtmlElement, key: &str) {
    let menu_element: &web_sys::Element = menu.unchecked_ref();
    let Ok(items) = menu_element.query_selector_all("[role='menuitem']:not(:disabled)") else {
        return;
    };
    if items.length() == 0 {
        return;
    }
    let active = document()
        .active_element()
        .and_then(|element| element.dyn_into::<web_sys::HtmlElement>().ok());
    let mut index = None;
    for position in 0..items.length() {
        if let Some(element) = items
            .item(position)
            .and_then(|element| element.dyn_into::<web_sys::HtmlElement>().ok())
        {
            if active.as_ref().is_some_and(|active| active == &element) {
                index = Some(position);
                break;
            }
        }
    }
    let last = items.length() - 1;
    let next = match (key, index) {
        ("Home", _) => 0,
        ("End", _) => last,
        ("ArrowDown", Some(index)) => (index + 1).min(last),
        ("ArrowDown", None) => 0,
        ("ArrowUp", Some(0)) | ("ArrowUp", None) => 0,
        ("ArrowUp", Some(index)) => index - 1,
        _ => 0,
    };
    if let Some(element) = items
        .item(next)
        .and_then(|element| element.dyn_into::<web_sys::HtmlElement>().ok())
    {
        let _ = element.focus();
    }
}

/// One row in a menu surface.
#[component]
pub fn MenuItem(
    children: Children,
    #[prop(optional, into)] shortcut: Option<TextProp>,
    #[prop(optional)] disabled: bool,
    #[prop(optional)] danger: bool,
    #[prop(optional)] on_select: Option<Callback<()>>,
) -> impl IntoView {
    view! {
        <button
            type="button"
            class="dsh-menu-item"
            role="menuitem"
            disabled=disabled
            data-danger=danger.then_some("")
            on:click=move |_| {
                if let Some(on_select) = on_select {
                    on_select.run(());
                }
            }
        >
            <span class="dsh-menu-item-label">{children()}</span>
            {shortcut.map(|shortcut| view! { <kbd>{shortcut.get().to_string()}</kbd> })}
        </button>
    }
}

/// Group label inside a menu.
#[component]
pub fn MenuGroup(children: Children, #[prop(into)] label: TextProp) -> impl IntoView {
    view! {
        <div class="dsh-menu-group" role="group" aria-label=label.get().to_string()>
            <div class="dsh-menu-group-label">{label.get().to_string()}</div>
            {children()}
        </div>
    }
}

fn focusable(element: &web_sys::HtmlElement) -> Vec<web_sys::HtmlElement> {
    let element: &web_sys::Element = element.unchecked_ref();
    let Ok(nodes) = element.query_selector_all(
        "a[href], button:not(:disabled), textarea:not(:disabled), input:not(:disabled), select:not(:disabled), [tabindex]:not([tabindex='-1'])",
    ) else {
        return Vec::new();
    };
    let mut result = Vec::new();
    for index in 0..nodes.length() {
        if let Some(element) = nodes
            .item(index)
            .and_then(|node| node.dyn_into::<web_sys::HtmlElement>().ok())
        {
            result.push(element);
        }
    }
    result
}

/// Modal surface with explicit focus capture, focus trapping, Escape close,
/// and focus restoration when the component is disposed.
///
/// The parent controls whether the modal is mounted (normally with `<Show>`),
/// so restoration is tied exactly to this surface's lifetime.
#[component]
pub fn Modal(
    children: Children,
    #[prop(into)] aria_label: TextProp,
    #[prop(optional)] on_close: Option<Callback<()>>,
) -> impl IntoView {
    let modal_ref = NodeRef::<leptos::html::Div>::new();
    let previous_focus = document()
        .active_element()
        .and_then(|element| element.dyn_into::<web_sys::HtmlElement>().ok());

    modal_ref.on_load(move |element| {
        let focusables = focusable(&element);
        if let Some(first) = focusables.first() {
            let _ = first.focus();
        } else {
            let _ = element.focus();
        }
    });

    on_cleanup(move || {
        if let Some(previous) = previous_focus {
            let _ = previous.focus();
        }
    });

    view! {
        <div class="dsh-modal-backdrop" data-dsh-modal-backdrop>
            <div
                node_ref=modal_ref
                class="dsh-modal"
                role="dialog"
                aria-modal="true"
                aria-label=aria_label.get().to_string()
                tabindex="-1"
                on:keydown=move |event: leptos::ev::KeyboardEvent| {
                    if event.key() == "Escape" {
                        event.prevent_default();
                        event.stop_propagation();
                        if let Some(on_close) = on_close {
                            on_close.run(());
                        }
                    } else if event.key() == "Tab" {
                        if let Some(modal) = modal_ref.get() {
                            let items = focusable(&modal);
                            if items.is_empty() {
                                event.prevent_default();
                                let _ = modal.focus();
                                return;
                            }
                            let active = document()
                                .active_element()
                                .and_then(|element| element.dyn_into::<web_sys::HtmlElement>().ok());
                            let first = items.first().cloned();
                            let last = items.last().cloned();
                            let at_first = active.as_ref().zip(first.as_ref()).is_some_and(|(a, b)| a == b);
                            let at_last = active.as_ref().zip(last.as_ref()).is_some_and(|(a, b)| a == b);
                            let inside = active.as_ref().is_some_and(|active| items.iter().any(|item| item == active));
                            if (!inside && event.shift_key()) || (at_first && event.shift_key()) {
                                event.prevent_default();
                                if let Some(last) = last {
                                    let _ = last.focus();
                                }
                            } else if !inside || (!event.shift_key() && at_last) {
                                event.prevent_default();
                                if let Some(first) = first {
                                    let _ = first.focus();
                                }
                            }
                        }
                    }
                }
            >
                {children()}
            </div>
        </div>
    }
}

/// Tooltip text exposed through CSS-generated content and `title` fallback.
#[component]
pub fn Tooltip(
    children: Children,
    #[prop(into)] text: TextProp,
    #[prop(optional)] side: Option<&'static str>,
) -> impl IntoView {
    view! {
        <span class="dsh-tooltip" data-side=side.unwrap_or("top") data-tooltip=text.get().to_string() title=text.get().to_string()>
            {children()}
        </span>
    }
}

/// Controlled text input primitive.
#[component]
pub fn TextInput(
    #[prop(into)] value: TextProp,
    #[prop(optional, into)] placeholder: Option<TextProp>,
    #[prop(optional, into)] aria_label: Option<TextProp>,
    #[prop(optional)] disabled: bool,
    #[prop(optional)] multiline: bool,
    #[prop(optional)] on_input: Option<Callback<String>>,
    #[prop(optional)] on_key_down: Option<Callback<leptos::ev::KeyboardEvent>>,
) -> impl IntoView {
    let input_handler = move |event| {
        if let Some(on_input) = on_input {
            on_input.run(event_target_value(&event));
        }
    };
    let key_handler = move |event: leptos::ev::KeyboardEvent| {
        if let Some(on_key_down) = on_key_down {
            on_key_down.run(event);
        }
    };
    if multiline {
        view! {
            <textarea
                class="dsh-input"
                prop:value=move || value.get().to_string()
                placeholder=placeholder.map(|value| value.get().to_string())
                aria-label=aria_label.map(|value| value.get().to_string())
                disabled=disabled
                on:input=input_handler
                on:keydown=key_handler
            />
        }
        .into_any()
    } else {
        view! {
            <input
                class="dsh-input"
                type="text"
                prop:value=move || value.get().to_string()
                placeholder=placeholder.map(|value| value.get().to_string())
                aria-label=aria_label.map(|value| value.get().to_string())
                disabled=disabled
                on:input=input_handler
                on:keydown=key_handler
            />
        }
        .into_any()
    }
}

/// Supported static icon artwork.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum IconKind {
    Menu,
    Close,
    Add,
    ChevronDown,
    Copy,
    Info,
    Warning,
    Error,
}

impl IconKind {
    fn path(self) -> &'static str {
        match self {
            Self::Menu => "M4 7h16M4 12h16M4 17h16",
            Self::Close => "M6 6l12 12M18 6L6 18",
            Self::Add => "M12 5v14M5 12h14",
            Self::ChevronDown => "M6 9l6 6 6-6",
            Self::Copy => "M8 8h10v12H8zM6 16H4V4h12v2",
            Self::Info => "M12 8h.01M12 11v6M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18Z",
            Self::Warning => "M12 4 2.8 20h18.4L12 4Zm0 6v4m0 3h.01",
            Self::Error => "M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18ZM8.5 8.5l7 7m0-7-7 7",
        }
    }
}

/// Inline SVG icon. Artwork is static Rust data and never HTML-interpolated.
#[component]
pub fn Icon(
    kind: IconKind,
    #[prop(optional)] size: u16,
    #[prop(optional, into)] label: Option<TextProp>,
) -> impl IntoView {
    let size = size.max(1);
    view! {
        <svg
            class="dsh-icon"
            width=size.to_string()
            height=size.to_string()
            viewBox="0 0 24 24"
            fill="none"
            stroke="currentColor"
            stroke-width="1.8"
            stroke-linecap="round"
            stroke-linejoin="round"
            aria-hidden=label.is_none().then_some("true")
            aria-label=label.map(|label| label.get().to_string())
        >
            <path d=kind.path() />
        </svg>
    }
}

/// CSS custom-property installation for the foundation primitives.
///
/// The host may alternatively serve this exact stylesheet as an external file
/// to avoid an inline-style CSP exception.
pub const FOUNDATION_CSS: &str = include_str!("foundation.css");

/// Inline fallback style installer for development fixtures.
#[component]
pub fn FoundationStyle() -> impl IntoView {
    view! { <style>{FOUNDATION_CSS}</style> }
}
