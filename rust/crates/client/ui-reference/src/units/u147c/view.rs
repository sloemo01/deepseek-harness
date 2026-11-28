use std::rc::Rc;

use dsh_ui_prelude::{
    ActiveTheme, FocusRing, Locale,
    components::truncated,
    gpui::{
        ClickEvent, Context, Div, ElementId, FocusHandle, FontWeight, IntoElement, KeyDownEvent,
        Render, SharedString, Stateful, Window, anchored, deferred, div, point, prelude::*, px,
        rgba,
    },
    icon,
};

use super::{Kind, Mention, Presence};

pub type OpenFile = Rc<dyn Fn(&str) -> Result<(), ()>>;

#[derive(Clone, Copy)]
struct Copy {
    title: &'static str,
    failure: &'static str,
    close: &'static str,
    retry: &'static str,
}

fn copy(locale: Locale) -> Copy {
    let (title, failure, close, retry) = match locale {
        Locale::Zh => (
            "无法打开文件",
            "无法打开“{path}”，请重试或关闭此提示",
            "关闭",
            "重试",
        ),
        Locale::En => (
            "Couldn’t open file",
            "Couldn’t open “{path}”. Try again or close this message.",
            "Close",
            "Retry",
        ),
        Locale::Ja => (
            "ファイルを開けませんでした",
            "「{path}」を開けませんでした。再試行するか、このメッセージを閉じてください。",
            "閉じる",
            "再試行",
        ),
        Locale::Es => (
            "No se pudo abrir el archivo",
            "No se pudo abrir \"{path}\". Inténtalo de nuevo o cierra este mensaje.",
            "Cerrar",
            "Reintentar",
        ),
        Locale::Fr => (
            "Impossible d'ouvrir le fichier",
            "Impossible d'ouvrir \"{path}\". Réessayez ou fermez ce message.",
            "Fermer",
            "Réessayer",
        ),
        Locale::De => (
            "Datei konnte nicht geöffnet werden",
            "„{path}“ konnte nicht geöffnet werden. Versuchen Sie es erneut oder schließen Sie diese Nachricht.",
            "Schließen",
            "Erneut versuchen",
        ),
        Locale::Ru => (
            "Не удалось открыть файл",
            "Не удалось открыть «{path}». Попробуйте еще раз или закройте это сообщение.",
            "Закрыть",
            "Повторить",
        ),
        Locale::Pt => (
            "Não foi possível abrir o arquivo",
            "Não foi possível abrir “{path}”. Tente novamente ou feche esta mensagem.",
            "Fechar",
            "Tentar novamente",
        ),
    };
    Copy {
        title,
        failure,
        close,
        retry,
    }
}

struct Tooltip(SharedString);

impl Render for Tooltip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        div()
            .rounded(px(8.))
            .max_w(px(360.))
            .px(px(8.))
            .py(px(4.))
            .text_size(px(12.))
            .bg(p.alias_tooltip_bg)
            .text_color(p.alias_tooltip_label)
            .child(self.0.clone())
    }
}

pub struct Reference {
    raw: SharedString,
    label: SharedString,
    path: String,
    kind: Kind,
    presence: Option<Presence>,
    open_file: Option<OpenFile>,
    failed: bool,
    locale: Locale,
    glyph_size: f32,
    focus: FocusHandle,
    close_focus: FocusHandle,
}

impl Reference {
    pub fn new(
        raw: &str,
        mention: &Mention<'_>,
        kind: Kind,
        locale: Locale,
        glyph_size: f32,
        open_file: Option<OpenFile>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            raw: raw.to_owned().into(),
            label: mention.label.to_owned().into(),
            path: mention.path.to_owned(),
            kind,
            presence: None,
            open_file: open_file.filter(|_| kind == Kind::File),
            failed: false,
            locale,
            glyph_size,
            focus: cx.focus_handle(),
            close_focus: cx.focus_handle(),
        }
    }

    pub fn project(&mut self, presence: Option<Presence>, locale: Locale, cx: &mut Context<Self>) {
        self.presence = presence;
        self.locale = locale;
        if presence != Some(Presence::Present) {
            self.failed = false;
        }
        cx.notify();
    }

    fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.presence != Some(Presence::Present) {
            return;
        }
        let Some(open_file) = &self.open_file else {
            return;
        };
        self.failed = open_file(&self.path).is_err();
        window.focus(if self.failed {
            &self.close_focus
        } else {
            &self.focus
        });
        cx.notify();
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.failed = false;
        window.focus(&self.focus);
        cx.notify();
    }

    fn button(
        &self,
        id: impl Into<ElementId>,
        label: &'static str,
        retry: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let p = cx.theme().palette;
        div()
            .id(id)
            .focusable()
            .tab_index(0)
            .focus_ring_inset(cx)
            .cursor_pointer()
            .when(!retry, |button| button.track_focus(&self.close_focus))
            .rounded(px(8.))
            .px(px(12.))
            .h(px(36.))
            .flex()
            .items_center()
            .text_size(px(13.))
            .when(retry, |button| {
                button
                    .bg(p.alias_button_primary_fill)
                    .text_color(p.alias_label_primary_foreground)
            })
            .when(!retry, |button| {
                button.border_1().border_color(p.alias_border_l3)
            })
            .hover(move |button| button.opacity(0.85))
            .active(move |button| button.opacity(0.7))
            .child(label)
            .on_click(cx.listener(move |this, _, window, cx| {
                if retry {
                    this.open(window, cx);
                } else {
                    this.close(window, cx);
                }
            }))
    }
}

impl Render for Reference {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.presence != Some(Presence::Present) {
            return div().child(self.raw.clone());
        }
        let theme = cx.theme();
        let p = theme.palette;
        let locale = copy(self.locale);
        let raw = self.raw.clone();
        let chip = div()
            .id("reference-chip")
            .max_w_full()
            .min_w_0()
            .mx(px(2.))
            .flex()
            .items_center()
            .gap(px(4.))
            .text_color(p.alias_state_business_primary)
            .font_weight(FontWeight::MEDIUM)
            .child(
                div().flex_none().child(
                    icon(match self.kind {
                        Kind::File => "browse-outline",
                        Kind::Folder => "folder-close",
                    })
                    .size(self.glyph_size),
                ),
            )
            .child(truncated(self.label.clone()))
            .tooltip(move |_, cx| cx.new(|_| Tooltip(raw.clone())).into());
        let chip = if self.open_file.is_some() {
            chip.track_focus(&self.focus)
                .focusable()
                .tab_index(0)
                .focus_ring_inset(cx)
                .cursor_pointer()
                .text_color(p.alias_link)
                .hover(|style| style.underline())
                .active(|style| style.opacity(0.8))
                .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                    if !matches!(event, ClickEvent::Mouse(mouse) if mouse.down.click_count > 1) {
                        this.open(window, cx);
                    }
                }))
        } else {
            chip
        };
        let mut root = div().min_w_0().max_w_full().child(chip);
        if self.failed {
            let size = window.viewport_size();
            let panel = div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .w(px(384.))
                .max_w((size.width - px(32.)).max(px(0.)))
                .p(px(20.))
                .rounded(px(16.))
                .bg(p.alias_bg_base)
                .shadow(theme.elevation_panel(p.alias_border_l1))
                .text_color(p.alias_label_primary)
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(16.))
                        .child(locale.title),
                )
                .child(
                    div()
                        .text_color(p.alias_label_secondary)
                        .text_size(px(13.))
                        .child(locale.failure.replace("{path}", &self.path)),
                )
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(8.))
                        .child(self.button("reference-close", locale.close, false, cx))
                        .child(self.button("reference-retry", locale.retry, true, cx)),
                );
            let overlay = div()
                .id("reference-failure")
                .w(size.width)
                .h(size.height)
                .flex()
                .items_center()
                .justify_center()
                .bg(rgba(0x00000038))
                .child(panel)
                .on_key_down(cx.listener(|this, key: &KeyDownEvent, window, cx| {
                    if key.keystroke.key == "escape" {
                        cx.stop_propagation();
                        this.close(window, cx);
                    }
                }));
            root = root.child(deferred(
                anchored().position(point(px(0.), px(0.))).child(overlay),
            ));
        }
        root
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_file_open_errors_can_interpolate_the_failed_path() {
        for locale in Locale::ALL {
            let text = copy(locale);
            assert_eq!(text.failure.matches("{path}").count(), 1);
            assert!(!text.retry.is_empty() && !text.close.is_empty());
        }
    }
}
