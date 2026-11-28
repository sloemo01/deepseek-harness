//! Leptos three-column application shell.
//!
//! Geometry and panel decisions come from `dsh-client-ui-core`; this module
//! owns DOM slots, pointer capture, resize measurement, and visual composition.

use std::{cell::Cell, rc::Rc};

use dsh_client_ui_core::layout::{CENTER_MIN, ShellLayout, layout_width_class, layout_x_class};
use dsh_client_ui_core::locale::BrowserChromeCopy;
use leptos::prelude::*;
use wasm_bindgen::{JsCast, closure::Closure};

/// Shell stylesheet compiled into the external browser artifact.
/// It is exported for artifact tests and manifest validation; runtime code must
/// reference the linked asset rather than injecting this text.
pub const SHELL_CSS: &str = include_str!("shell.css");

/// Which frame track a drag handle resizes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ShellTrack {
    Sidebar,
    Rightbar,
}

/// Pointer-captured, rAF-throttled drag handle.
#[component]
pub fn ShellDragHandle(
    track: ShellTrack,
    #[prop(into)] left: Signal<f32>,
    #[prop(into)] label: Signal<String>,
    on_start: Callback<()>,
    on_drag: Callback<f32>,
    on_end: Callback<()>,
) -> impl IntoView {
    let active = RwSignal::new(false);
    let origin = Rc::new(Cell::new(0.0f32));
    let latest = Rc::new(Cell::new(0.0f32));
    let pointer = Rc::new(Cell::new(None::<i32>));
    let frame = Rc::new(Cell::new(None::<i32>));
    let handle_ref = NodeRef::<leptos::html::Div>::new();

    // Continuous drag geometry is a dynamic value rather than a static CSS
    // rule. It is written through CSSOM so the strict CSP never has to parse
    // or authorize an inline style attribute.
    Effect::new(move |_| {
        let left = format!("{:.0}px", left.get());
        if let Some(element) = handle_ref.get() {
            let style = element.unchecked_ref::<web_sys::HtmlElement>().style();
            let _ = style.set_property("left", &left);
        }
    });

    let end_drag = {
        let pointer = Rc::clone(&pointer);
        let frame = Rc::clone(&frame);
        move |event: leptos::ev::PointerEvent| {
            if pointer.get() != Some(event.pointer_id()) {
                return;
            }
            pointer.set(None);
            if let Some(id) = frame.take() {
                let _ = window().cancel_animation_frame(id);
            }
            if let Some(target) = event
                .current_target()
                .and_then(|target| target.dyn_into::<web_sys::HtmlElement>().ok())
            {
                if target.has_pointer_capture(event.pointer_id()) {
                    let _ = target.release_pointer_capture(event.pointer_id());
                }
            }
            active.set(false);
            on_end.run(());
        }
    };

    view! {
        <div
            node_ref=handle_ref
            data-side=match track {
                ShellTrack::Sidebar => "sidebar",
                ShellTrack::Rightbar => "rightbar",
            }
            data-dragging=move || active.get().then_some("")
            class=move || format!("dsh-shell-resize-handle {}", layout_x_class(left.get()))
            role="separator"
            aria-label=move || label.get()
            aria-orientation="vertical"
            tabindex="0"
            on:pointerdown={
                let origin = Rc::clone(&origin);
                let latest = Rc::clone(&latest);
                let pointer = Rc::clone(&pointer);
                move |event: leptos::ev::PointerEvent| {
                    if event.button() != 0 || pointer.get().is_some() {
                        return;
                    }
                    event.prevent_default();
                    if let Some(target) = event
                        .current_target()
                        .and_then(|target| target.dyn_into::<web_sys::HtmlElement>().ok())
                    {
                        let _ = target.set_pointer_capture(event.pointer_id());
                    }
                    pointer.set(Some(event.pointer_id()));
                    origin.set(event.client_x() as f32);
                    latest.set(event.client_x() as f32);
                    active.set(true);
                    on_start.run(());
                }
            }
            on:pointermove={
                let origin = Rc::clone(&origin);
                let latest = Rc::clone(&latest);
                let pointer = Rc::clone(&pointer);
                let frame = Rc::clone(&frame);
                move |event: leptos::ev::PointerEvent| {
                    if pointer.get() != Some(event.pointer_id()) {
                        return;
                    }
                    latest.set(event.client_x() as f32);
                    if frame.get().is_some() {
                        return;
                    }
                    let origin = Rc::clone(&origin);
                    let latest = Rc::clone(&latest);
                    let frame = Rc::clone(&frame);
                    let frame_for_callback = Rc::clone(&frame);
                    let callback = Closure::once_into_js(move || {
                        frame_for_callback.set(None);
                        on_drag.run(latest.get() - origin.get());
                    });
                    if let Ok(id) = window().request_animation_frame(callback.unchecked_ref()) {
                        frame.set(Some(id));
                    }
                }
            }
            on:pointerup={
                let end_drag = end_drag.clone();
                move |event| end_drag(event)
            }
            on:pointercancel={
                let end_drag = end_drag.clone();
                move |event| end_drag(event)
            }
            on:lostpointercapture={
                let end_drag = end_drag.clone();
                move |event| end_drag(event)
            }
        />
    }
}

/// Render the active root panel or the default conversation seat.
#[component]
pub fn MainPanel(
    #[prop(into)] active_panel: Signal<Option<String>>,
    conversation: ChildrenFn,
    panel: ChildrenFn,
) -> impl IntoView {
    view! {
        <div class="dsh-shell-main-panel" data-global-panel=move || active_panel.get().is_some().then_some("")>
            {move || {
                if active_panel.get().is_some() {
                    panel()
                } else {
                    conversation()
                }
            }}
        </div>
    }
}

struct ResizeObservation {
    observer: web_sys::ResizeObserver,
    #[allow(dead_code)]
    callback: Closure<dyn FnMut()>,
}

type ResizeSlot = StoredValue<Option<ResizeObservation>, LocalStorage>;

/// Leptos translation of the oracle AppFrame shell composition.
///
/// The neutral layout state is owned by the composition root and supplied as a
/// signal. This component renders slot content supplied by that root; it does
/// not know what sessions, workspaces, panels, or transports mean.
#[component]
pub fn AppFrame(
    layout: RwSignal<ShellLayout>,
    #[prop(into)] copy: Signal<BrowserChromeCopy>,
    sidebar: ChildrenFn,
    main: ChildrenFn,
    #[prop(optional)] rightbar: Option<ChildrenFn>,
    #[prop(optional)] bottom: Option<ChildrenFn>,
    #[prop(optional)] overlay: Option<ChildrenFn>,
    #[prop(optional)] leading: Option<ChildrenFn>,
) -> impl IntoView {
    let frame_ref = NodeRef::<leptos::html::Div>::new();
    let resize_slot: ResizeSlot = StoredValue::new_local(None);

    frame_ref.on_load({
        let resize_slot = resize_slot;
        move |element| {
            let measure = Rc::new(move || {
                let element_ref: &web_sys::Element = element.unchecked_ref();
                let width = element_ref.get_bounding_client_rect().width() as f32;
                if width > 0.0 {
                    layout.update(|layout| layout.resize_viewport(width));
                }
            });
            measure();

            let scheduled = Rc::new(Cell::new(false));
            let observer_callback = Closure::wrap(Box::new({
                let measure = Rc::clone(&measure);
                let scheduled = Rc::clone(&scheduled);
                move || {
                    if scheduled.replace(true) {
                        return;
                    }
                    let measure = Rc::clone(&measure);
                    let scheduled = Rc::clone(&scheduled);
                    let callback = Closure::once_into_js(move || {
                        scheduled.set(false);
                        measure();
                    });
                    let _ = window().request_animation_frame(callback.unchecked_ref());
                }
            }) as Box<dyn FnMut()>);
            if let Ok(observer) =
                web_sys::ResizeObserver::new(observer_callback.as_ref().unchecked_ref())
            {
                // The element is still available through the observer callback;
                // this first call used it directly above.
                if let Some(element) = frame_ref.get() {
                    observer.observe(&element);
                }
                resize_slot.set_value(Some(ResizeObservation {
                    observer,
                    callback: observer_callback,
                }));
            }
        }
    });

    on_cleanup(move || {
        if let Some(mut slot) = resize_slot.try_write_value() {
            if let Some(observation) = slot.take() {
                observation.observer.disconnect();
            }
        }
    });

    let frame = move || layout.with(|layout| layout.frame());
    let sidebar_ref = NodeRef::<leptos::html::Div>::new();

    // Grid geometry is continuous and therefore cannot be represented as a
    // finite class set. Static selectors live in shell.css; only these numeric
    // values are applied through CSSOM, which is not CSP inline-style parsing.
    Effect::new(move |_| {
        let frame = frame();
        let center_min = if frame.columns.rightbar == 0.0 {
            0.0
        } else {
            CENTER_MIN
        };
        let rightbar_max = if frame.columns.rightbar == 0.0 {
            0.0
        } else {
            frame.available_rightbar
        };
        let columns = format!(
            "{:.0}px minmax({:.0}px, 1fr) minmax(0px, {:.0}px)",
            frame.columns.sidebar, center_min, rightbar_max,
        );
        if let Some(element) = frame_ref.get() {
            let style = element.unchecked_ref::<web_sys::HtmlElement>().style();
            let _ = style.set_property("grid-template-columns", &columns);
        }
    });
    Effect::new(move |_| {
        let frame = frame();
        if let Some(element) = sidebar_ref.get() {
            let style = element.unchecked_ref::<web_sys::HtmlElement>().style();
            if frame.drawer {
                let width = format!("{:.0}px", frame.sidebar_width);
                let _ = style.set_property("width", &width);
            } else {
                let _ = style.remove_property("width");
            }
        }
    });

    let dragging = RwSignal::new(false);
    let sidebar_base = RwSignal::new(0.0f32);
    let rightbar_base = RwSignal::new(0.0f32);

    let sidebar_left = Signal::derive(move || frame().columns.sidebar);
    let rightbar_left = Signal::derive(move || frame().rightbar_handle.unwrap_or_default());
    let active_panel = Signal::derive(move || {
        layout.with(|layout| layout.active_panel().map(|panel| panel.as_str().to_owned()))
    });

    view! {
        <div
            node_ref=frame_ref
            class="dsh-app-frame"
            data-rightbar-track=move || (frame().columns.rightbar > 0.0).then_some("")
            data-sidebar-collapsed=move || frame().sidebar_collapsed.then_some("")
            data-sidebar-drawer=move || frame().drawer.then_some("")
            data-rightbar-collapsed=move || (frame().columns.rightbar == 0.0).then_some("")
            data-rightbar-fullscreen=move || frame().rightbar.fullscreen().then_some("")
            data-rightbar-instant=move || frame().rightbar_instant.then_some("")
            data-dragging=move || dragging.get().then_some("")
            data-active-panel=move || active_panel.get()
        >
            {move || {
                if frame().drawer {
                    let close = move |_| {
                        if frame().drawer_open {
                            layout.update(|layout| layout.toggle_sidebar());
                        }
                    };
                    view! {
                        <div class="dsh-shell-drawer-mask" aria-hidden="true" on:click=close></div>
                    }.into_any()
                } else {
                    ().into_any()
                }
            }}
            <div
                node_ref=sidebar_ref
                class=move || format!("dsh-shell-sidebar-column {}", layout_width_class(frame().sidebar_width))
                inert=move || {
                    let frame = frame();
                    frame.drawer && frame.sidebar_collapsed
                }
            >
                {sidebar()}
            </div>
            <div class="dsh-shell-center-column" inert=move || frame().drawer_open>
                {main()}
            </div>
            <div class=move || format!("dsh-shell-rightbar-column {}", layout_width_class(frame().columns.rightbar)) data-rightbar-col inert=move || frame().drawer_open>
                {rightbar.as_ref().map(|rightbar| rightbar())}
            </div>
            <div class="dsh-shell-bottom-row" data-shell-bottom inert=move || frame().drawer_open>
                {bottom.as_ref().map(|bottom| bottom())}
            </div>
            <div class="dsh-shell-overlay-layer" data-shell-overlay>
                {overlay.as_ref().map(|overlay| overlay())}
            </div>
            {move || {
                if frame().leading {
                    view! {
                        <div class="dsh-shell-leading-seat" data-shell-leading inert=frame().drawer_open>
                            {leading.as_ref().map(|leading| leading())}
                        </div>
                    }.into_any()
                } else {
                    ().into_any()
                }
            }}
            {move || {
                let current = frame();
                if current.sidebar_handle.is_some() {
                    view! {
                        <ShellDragHandle
                            track=ShellTrack::Sidebar
                            left=sidebar_left
                            label=move || copy.with(|copy| copy.resize_sidebar.clone())
                            on_start=Callback::new(move |_| {
                                sidebar_base.set(current.columns.sidebar);
                                dragging.set(true);
                            })
                            on_drag=Callback::new(move |dx| {
                                layout.update(|layout| layout.set_sidebar_width(sidebar_base.get() + dx));
                            })
                            on_end=Callback::new(move |_| dragging.set(false))
                        />
                    }.into_any()
                } else {
                    ().into_any()
                }
            }}
            {move || {
                let current = frame();
                if current.rightbar_handle.is_some() {
                    view! {
                        <ShellDragHandle
                            track=ShellTrack::Rightbar
                            left=rightbar_left
                            label=move || copy.with(|copy| copy.resize_rightbar.clone())
                            on_start=Callback::new(move |_| {
                                rightbar_base.set(current.available_rightbar);
                                dragging.set(true);
                            })
                            on_drag=Callback::new(move |dx| {
                                layout.update(|layout| layout.set_right_width(rightbar_base.get() - dx));
                            })
                            on_end=Callback::new(move |_| dragging.set(false))
                        />
                    }.into_any()
                } else {
                    ().into_any()
                }
            }}
        </div>
    }
}
