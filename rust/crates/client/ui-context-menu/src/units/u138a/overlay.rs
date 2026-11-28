//! Shared native overlay composition (`MenuOverlay`) joining controller state,
//! the contextual menu surface, and persistent toast feedback.

use std::rc::Rc;

use dsh_prelude::futures::{StreamExt, channel::mpsc};
use dsh_ui_prelude::{
    Locale,
    gpui::{
        self, AppContext, Context, Entity, IntoElement, Render, Subscription as UiSubscription,
        Task, Window, div, prelude::*,
    },
};

use super::{
    ContextMenuController, Execution, Menu, MenuClosed, MenuExit, Notice, Occurrence, Renderers,
    resolved_menu_actions,
    store::{MenuState, Subscription as StoreSubscription},
    types::ContextMenuTarget,
};

/// Root shell overlay for the single shared context menu. Store publication is
/// synchronized through GPUI's foreground executor; row selection returns its
/// full encoded id to the owning resolution.
pub struct ContextMenuOverlay {
    controller: ContextMenuController,
    menu: Entity<Menu<ContextMenuTarget, String>>,
    toast: Entity<super::ContextMenuToast>,
    menu_occurrence: Option<u64>,
    notice: Option<u64>,
    renderers: Renderers<ContextMenuTarget>,
    locale: Locale,
    _store_subscription: StoreSubscription,
    _active_subscription: StoreSubscription,
    active_snapshot: usize,
    _events: Vec<UiSubscription>,
    _listener: Task<()>,
}

impl ContextMenuOverlay {
    /// Construct the overlay around an existing window-local controller.
    pub fn new(
        controller: ContextMenuController,
        locale: Locale,
        renderers: Renderers<ContextMenuTarget>,
        cx: &mut Context<Self>,
    ) -> Self {
        let menu = cx.new(|cx| Menu::new(locale, renderers.clone(), cx));
        let toast = cx.new(|_| super::ContextMenuToast::default());
        let mut events = Vec::new();
        events.push(
            cx.subscribe(&menu, |overlay, _, execution: &Execution<String>, _cx| {
                if let Some(id) = &execution.run {
                    overlay.controller.select(id);
                }
            }),
        );
        events.push(cx.subscribe(&menu, |overlay, _, _: &MenuClosed, _cx| {
            overlay.controller.close();
        }));
        events.push(
            cx.subscribe(&toast, |overlay, _, _: &super::ToastDone, _cx| {
                overlay.controller.store().notify(None);
            }),
        );

        let (sender, mut receiver) = mpsc::unbounded::<()>();
        let store_sender = sender.clone();
        let store_subscription = controller.store().source().subscribe(Rc::new(move || {
            let _ = store_sender.unbounded_send(());
        }));
        let active_subscription = controller.active().subscribe(Rc::new(move || {
            let _ = sender.unbounded_send(());
        }));
        let listener = cx.spawn(async move |entity, cx| {
            while receiver.next().await.is_some() {
                if entity.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        });
        Self {
            controller,
            menu,
            toast,
            menu_occurrence: None,
            notice: None,
            renderers,
            locale,
            _store_subscription: store_subscription,
            _active_subscription: active_subscription,
            active_snapshot: 0,
            _events: events,
            _listener: listener,
        }
    }

    /// Access the composed controller for registrations, openings, embedded resolutions, and feedback.
    pub fn controller(&self) -> ContextMenuController {
        self.controller.clone()
    }

    /// Update locale-owned back/failure labels and renderer slots.
    pub fn configure(
        &mut self,
        locale: Locale,
        renderers: Renderers<ContextMenuTarget>,
        cx: &mut Context<Self>,
    ) {
        self.locale = locale;
        self.renderers = renderers.clone();
        let menu = self.menu.clone();
        menu.update(cx, |menu, cx| menu.configure(locale, renderers, cx));
    }

    fn sync_toast(&mut self, notice: Option<&Notice>, cx: &mut Context<Self>) {
        let next = notice.map(|notice| notice.id);
        if self.notice == next {
            return;
        }
        self.notice = next;
        let toast = self.toast.clone();
        match notice.cloned() {
            Some(notice) => toast.update(cx, |toast, cx| toast.show(notice, cx)),
            None => toast.update(cx, |toast, cx| toast.clear(cx)),
        }
    }
}

impl Render for ContextMenuOverlay {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state: Rc<MenuState> = self.controller.store().snapshot();
        self.sync_toast(state.notice.as_ref(), cx);

        let menu = self.menu.clone();
        let active = self.controller.active().snapshot();
        let active_snapshot = Rc::as_ptr(&active) as usize;
        if active_snapshot != self.active_snapshot {
            self.active_snapshot = active_snapshot;
            if active.is_some() {
                let focused = window.focused(cx);
                menu.update(cx, |menu, _cx| menu.set_return_focus(focused));
            }
        }
        if let Some(target) = state.target.clone() {
            let point = gpui::point(
                gpui::px(state.point.x as f32),
                gpui::px(state.point.y as f32),
            );
            let actions = resolved_menu_actions(&state.items);
            if self.menu_occurrence == Some(state.occurrence) {
                menu.update(cx, |menu, cx| menu.replace_embedded_actions(actions, cx));
            } else {
                let occurrence = Occurrence::embedded(target, actions);
                menu.update(cx, |menu, cx| menu.show(occurrence, point, window, cx));
                self.menu_occurrence = Some(state.occurrence);
            }
            let exit = if state.closing {
                Some(if state.replacing {
                    MenuExit::Replace
                } else {
                    MenuExit::Dismiss
                })
            } else {
                None
            };
            menu.update(cx, |menu, cx| menu.set_exiting(exit, cx));
        } else if self.menu_occurrence.take().is_some() {
            menu.update(cx, |menu, cx| menu.close(window, cx));
        }

        div()
            .size_full()
            .child(self.menu.clone())
            .child(self.toast.clone())
    }
}
