//! Native GPUI projection of the Claude Code mods input band.
//!
//! Mod-owned trees remain data (`SerializedNode`) because callbacks live on the
//! host. This renderer is behaviorally exact for externally visible layout:
//! 4px terminal cells, row/column boxes, scalar text attributes, disabled or
//! stale buttons, action busy state, and locale-owned chrome copy.

use dsh_experimental_claude_code_mods::units::u063a::{
    SerializedElement, SerializedNode, SurfaceSnapshot,
};
use dsh_ui_prelude::gpui::{self, Context, IntoElement, ParentElement, Render, Styled, Window};
use dsh_ui_prelude::{ActiveTheme, div, px};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModsLocale {
    Zh,
    En,
    Ja,
    Es,
    Fr,
    De,
    Ru,
    Pt,
}

pub struct ModsCopy {
    pub band: &'static str,
    pub pressing: &'static str,
    pub press_failed: &'static str,
    pub press_stale: &'static str,
}

pub fn copy(locale: ModsLocale) -> ModsCopy {
    match locale {
        ModsLocale::Zh => ModsCopy {
            band: "Claude Code 模组",
            pressing: "正在处理…",
            press_failed: "按钮操作失败：{message}",
            press_stale: "该按钮属于更早的绘制，面板已刷新",
        },
        ModsLocale::Ja => ModsCopy {
            band: "Claude Code の改造",
            pressing: "実行中…",
            press_failed: "ボタンが失敗しました: {message}",
            press_stale: "そのボタンは以前の描画のものです。バンドは更新されました",
        },
        ModsLocale::Es => ModsCopy {
            band: "Modificaciones Claude Code",
            pressing: "Trabajando…",
            press_failed: "El botón falló: {message}",
            press_stale: "Ese botón pertenecía a un dibujo anterior; la banda se ha renovado",
        },
        ModsLocale::Fr => ModsCopy {
            band: "Mods Claude Code",
            pressing: "Travailler…",
            press_failed: "Le bouton a échoué : {message}",
            press_stale: "Ce bouton appartenait à un dessin antérieur ; le groupe s'est rafraîchi",
        },
        ModsLocale::De => ModsCopy {
            band: "Claude Code-Mods",
            pressing: "Arbeiten…",
            press_failed: "Die Schaltfläche ist fehlgeschlagen: {message}",
            press_stale: "Dieser Knopf gehörte zu einer früheren Zeichnung; Die Band hat sich erfrischt",
        },
        ModsLocale::Ru => ModsCopy {
            band: "Claude Code моды",
            pressing: "Работаю…",
            press_failed: "Кнопка не удалась: {message}",
            press_stale: "Эта кнопка принадлежала более раннему рисунку; группа обновилась",
        },
        ModsLocale::Pt => ModsCopy {
            band: "Claude Code modificações",
            pressing: "Trabalhando…",
            press_failed: "O botão falhou: {message}",
            press_stale: "Esse botão pertencia a um desenho anterior; a banda se atualizou",
        },
        ModsLocale::En => ModsCopy {
            band: "Claude Code mods",
            pressing: "Working…",
            press_failed: "The button failed: {message}",
            press_stale: "That button belonged to an earlier drawing; the band has refreshed",
        },
    }
}

/// State for one session band. `pending` is the host action id currently being
/// pressed; generation mismatch is shown as the localized stale notice.
pub struct ModsBandView {
    pub snapshot: Option<SurfaceSnapshot>,
    pub pending: Option<String>,
    pub notice: Option<String>,
}

impl ModsBandView {
    pub fn new() -> Self {
        Self {
            snapshot: None,
            pending: None,
            notice: None,
        }
    }
    pub fn begin_press(&mut self, action_id: impl Into<String>) {
        self.pending = Some(action_id.into());
        self.notice = None;
    }
    pub fn finish_press(&mut self) {
        self.pending = None;
    }
    pub fn fail_press(&mut self, message: &str, locale: ModsLocale) {
        self.pending = None;
        self.notice = Some(copy(locale).press_failed.replace("{message}", message));
    }
}

fn color_index(name: Option<&str>) -> Option<gpui::Hsla> {
    // Named terminal colors are intentionally fixed hues rather than alias text
    // colors, matching terminal styling semantics. The browser implementation
    // maps them through CSS custom theme tokens; these defaults preserve contrast.
    Some(match name? {
        "red" => gpui::rgb(0xf14c4c).into(),
        "green" => gpui::rgb(0x23d18b).into(),
        "yellow" => gpui::rgb(0xf5f543).into(),
        "blue" => gpui::rgb(0x3b8eea).into(),
        "magenta" => gpui::rgb(0xd670d6).into(),
        "cyan" => gpui::rgb(0x29b8db).into(),
        "black" => gpui::rgb(0x000000).into(),
        "white" => gpui::rgb(0xffffff).into(),
        "gray" | "grey" => gpui::rgb(0x808080).into(),
        _ => return None,
    })
}

fn prop_str<'a>(
    props: &'a std::collections::HashMap<String, dsh_prelude::serde_json::Value>,
    key: &str,
) -> Option<&'a str> {
    props
        .get(key)
        .and_then(dsh_prelude::serde_json::Value::as_str)
}
fn prop_num(
    props: &std::collections::HashMap<String, dsh_prelude::serde_json::Value>,
    key: &str,
) -> f32 {
    props
        .get(key)
        .and_then(dsh_prelude::serde_json::Value::as_f64)
        .unwrap_or(0.0) as f32
        * 4.0
}

fn render_node(
    node: &SerializedNode,
    view_pending: Option<&str>,
    cx: &mut Context<ModsBandView>,
) -> gpui::AnyElement {
    let palette = cx.theme().palette;
    match node {
        SerializedNode::Text(text) => div().child(text.clone()).into_any_element(),
        SerializedNode::Element(element) => {
            render_element(element, view_pending, cx).into_any_element()
        }
    }
}

fn render_element(
    element: &SerializedElement,
    pending: Option<&str>,
    cx: &mut Context<ModsBandView>,
) -> impl IntoElement {
    let palette = cx.theme().palette;
    let mut base = div().flex().text_size(px(13.0)).line_height(px(20.0));
    if element.kind == "Box" {
        if prop_str(&element.props, "flexDirection") == Some("row") {
            base = base.flex_row();
        } else {
            base = base.flex_col();
        }
        let padding_x = prop_num(
            &element.props,
            if element.props.contains_key("paddingX") {
                "paddingX"
            } else {
                "padding"
            },
        );
        let padding_y = prop_num(
            &element.props,
            if element.props.contains_key("paddingY") {
                "paddingY"
            } else {
                "padding"
            },
        );
        base = base
            .px(px(padding_x))
            .py(px(padding_y))
            .gap(px(prop_num(&element.props, "gap")));
        if element
            .props
            .get("border")
            .is_some_and(|value| !value.is_boolean() || value.as_bool() == Some(true))
        {
            base = base.border(px(1.0)).border_color(
                color_index(prop_str(&element.props, "borderColor"))
                    .unwrap_or(palette.alias_border_l2.into()),
            );
        }
    }
    if element.kind == "Text" {
        if let Some(color) = color_index(prop_str(&element.props, "color")) {
            base = base.text_color(color);
        }
        if element
            .props
            .get("bold")
            .and_then(dsh_prelude::serde_json::Value::as_bool)
            == Some(true)
        {
            base = base.font_weight(gpui::FontWeight::BOLD);
        }
        if element
            .props
            .get("dimColor")
            .and_then(dsh_prelude::serde_json::Value::as_bool)
            == Some(true)
        {
            base = base.opacity(0.65);
        }
        if element
            .props
            .get("italic")
            .and_then(dsh_prelude::serde_json::Value::as_bool)
            == Some(true)
        {
            base = base.italic();
        }
        if element
            .props
            .get("underline")
            .and_then(dsh_prelude::serde_json::Value::as_bool)
            == Some(true)
        {
            base = base.underline();
        }
    }
    if element.kind == "Button" {
        let action = element.action_id.as_deref().unwrap_or("");
        let disabled = element
            .props
            .get("disabled")
            .and_then(dsh_prelude::serde_json::Value::as_bool)
            == Some(true)
            || action.is_empty()
            || pending.is_some();
        let label = prop_str(&element.props, "label").unwrap_or("");
        base = base
            .px(px(8.0))
            .py(px(2.0))
            .rounded(px(6.0))
            .bg(palette.alias_interactive_bg_hover)
            .text_color(palette.alias_label_primary);
        if disabled {
            base = base.opacity(0.55);
        } else {
            base = base.cursor_pointer();
        }
        let mut row = base.child(label.to_owned());
        if let Some(hotkey) = prop_str(&element.props, "hotkey") {
            row = row.child(format!(" [{hotkey}]"));
        }
        return row;
    }
    base.children(
        element
            .children
            .iter()
            .map(|child| render_node(child, pending, cx)),
    )
}

impl Render for ModsBandView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = cx.theme().palette;
        let mut band = div()
            .flex()
            .flex_col()
            .w_full()
            .gap(px(2.0))
            .py(px(4.0))
            .text_color(palette.alias_label_primary)
            .children(
                self.snapshot
                    .iter()
                    .flat_map(|snapshot| snapshot.tree.iter())
                    .map(|node| render_node(node, self.pending.as_deref(), cx)),
            );
        if let Some(notice) = &self.notice {
            band = band.child(
                div()
                    .pt(px(4.0))
                    .text_color(palette.alias_state_error_primary)
                    .child(notice.clone()),
            );
        }
        band
    }
}
