//! Native multi-line inline editor for short saved-on-Enter drafts.

use std::rc::Rc;

use dsh_ui_prelude::{
    ActiveTheme,
    composer::{ComposerInput, ComposerInputEvent, Draft},
    gpui::{
        App, Context, Entity, Focusable, KeyDownEvent, Render, Subscription, Window, div,
        prelude::*,
    },
    metrics::radius,
    px,
};

pub type InlineEditorChange = Rc<dyn Fn(String, &mut Window, &mut App)>;
pub type InlineEditorAction = Rc<dyn Fn(&mut Window, &mut App)>;

/// Autofocused textarea replacement. Plain or modified Enter saves through the
/// composer's submit event, Shift+Enter inserts a newline, IME Enter is left to
/// composition, and Escape cancels at the wrapper boundary.
pub struct InlineEditor {
    input: Entity<ComposerInput>,
    on_change: InlineEditorChange,
    on_save: InlineEditorAction,
    on_cancel: InlineEditorAction,
    suppress_next_change: bool,
    _subscription: Subscription,
}

impl InlineEditor {
    pub fn new(
        value: &str,
        label: impl Into<dsh_ui_prelude::gpui::SharedString>,
        on_change: InlineEditorChange,
        on_save: InlineEditorAction,
        on_cancel: InlineEditorAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| ComposerInput::new(Draft::new(value), label, cx));
        input.update(cx, |input, _| {
            input.set_can_submit(|_| true);
        });
        let subscription =
            cx.subscribe_in(
                &input,
                window,
                |this, input, event, window, cx| match event {
                    ComposerInputEvent::DraftChanged => {
                        if this.suppress_next_change {
                            this.suppress_next_change = false;
                        } else {
                            let text = input.read(cx).draft().text().to_owned();
                            (this.on_change.clone())(text, window, cx);
                        }
                    }
                    ComposerInputEvent::Submit { .. } => {
                        (this.on_save.clone())(window, cx);
                    }
                },
            );
        window.focus(&input.read(cx).focus_handle(cx));
        Self {
            input,
            on_change,
            on_save,
            on_cancel,
            suppress_next_change: false,
            _subscription: subscription,
        }
    }

    pub fn input(&self) -> &Entity<ComposerInput> {
        &self.input
    }

    pub fn value(&self, cx: &App) -> String {
        self.input.read(cx).draft().text().to_owned()
    }

    /// Replace the controlled draft without emitting a user edit.
    pub fn set_value(&mut self, value: &str, cx: &mut Context<Self>) {
        self.suppress_next_change = true;
        self.input.update(cx, |input, cx| {
            input.set_draft(Draft::new(value), cx);
        });
    }
}

impl Render for InlineEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        div()
            .w_full()
            .min_w_0()
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    (this.on_cancel.clone())(window, cx);
                    cx.stop_propagation();
                }
            }))
            .child(
                div()
                    .id("inline-editor-scroll")
                    .w_full()
                    .min_h(px(28.0))
                    .max_h(px(127.0))
                    .overflow_y_scroll()
                    .px(px(8.0))
                    .py(px(3.0))
                    .rounded(px(radius::SM))
                    .border(px(0.5))
                    .border_color(p.alias_border_l4)
                    .bg(p.alias_bg_base)
                    .text_size(px(13.0))
                    .line_height(px(20.0))
                    .text_color(p.alias_label_primary)
                    .child(self.input.clone()),
            )
    }
}
