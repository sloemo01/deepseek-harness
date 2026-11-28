//! Native GPUI Inspector bottom panel shell and platform-neutral interaction model.

use std::rc::Rc;

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_ui_prelude::gpui::{Context, Render, SharedString, Window, div, prelude::*, px, relative};
use dsh_ui_prelude::{ActiveTheme, icon};

use crate::units::u046a::ids::InspectorSourceId;

pub const INSPECTOR_TOGGLE_COMMAND: &str = "inspector.toggle";
pub const INSPECTOR_FRAME_NAME: &str = "dsh-nodejs-inspector";
pub const MIN_HEIGHT: f64 = 20.0;
pub const MAX_HEIGHT: f64 = 80.0;
pub const DEFAULT_HEIGHT: f64 = 45.0;

/// `'unopened' | 'visible' | 'hidden'`: first open creates content, collapse retains it.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PanelState {
    Unopened,
    Visible,
    Hidden,
}

/// Localized labels for the NodeJS inspector bottom panel and command.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InspectorPanelCopy {
    pub title: &'static str,
    pub toggle: &'static str,
    pub close: &'static str,
    pub resize: &'static str,
    pub frame_title: &'static str,
}

pub const ZH: InspectorPanelCopy = InspectorPanelCopy {
    title: "NodeJS 诊断",
    toggle: "展开或收起 NodeJS 诊断",
    close: "收起",
    resize: "调整 NodeJS 诊断面板高度",
    frame_title: "NodeJS 诊断",
};
pub const EN: InspectorPanelCopy = InspectorPanelCopy {
    title: "NodeJS inspector",
    toggle: "Toggle NodeJS inspector",
    close: "Collapse",
    resize: "Resize NodeJS inspector panel",
    frame_title: "NodeJS inspector",
};
pub const JA: InspectorPanelCopy = InspectorPanelCopy {
    title: "NodeJS インスペクター",
    toggle: "NodeJS インスペクターの表示切り替え",
    close: "折りたたむ",
    resize: "NodeJS インスペクターパネルのサイズ変更",
    frame_title: "NodeJS インスペクター",
};
pub const ES: InspectorPanelCopy = InspectorPanelCopy {
    title: "Inspector NodeJS",
    toggle: "Alternar inspector NodeJS",
    close: "Contraer",
    resize: "Cambiar el tamaño del panel inspector NodeJS",
    frame_title: "Inspector NodeJS",
};
pub const FR: InspectorPanelCopy = InspectorPanelCopy {
    title: "Inspecteur NodeJS",
    toggle: "Basculer l'inspecteur NodeJS",
    close: "Réduire",
    resize: "Redimensionner le panneau d'inspection NodeJS",
    frame_title: "Inspecteur NodeJS",
};
pub const DE: InspectorPanelCopy = InspectorPanelCopy {
    title: "NodeJS-Inspektor",
    toggle: "Schalten Sie den NodeJS-Inspektor um",
    close: "Einklappen",
    resize: "Größe des NodeJS-Inspektorfelds ändern",
    frame_title: "NodeJS-Inspektor",
};
pub const RU: InspectorPanelCopy = InspectorPanelCopy {
    title: "NodeJS инспектор",
    toggle: "Переключить инспектор NodeJS",
    close: "Свернуть",
    resize: "Изменение размера панели инспектора NodeJS",
    frame_title: "NodeJS инспектор",
};
pub const PT: InspectorPanelCopy = InspectorPanelCopy {
    title: "NodeJS inspetor",
    toggle: "Alternar inspetor NodeJS",
    close: "Recolher",
    resize: "Redimensionar painel do inspetor NodeJS",
    frame_title: "NodeJS inspetor",
};

/// Small locale facade until the application locale catalog owns runtime selection.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InspectorLocale {
    Zh,
    En,
    Ja,
    Es,
    Fr,
    De,
    Ru,
    Pt,
}

impl InspectorLocale {
    pub fn copy(self) -> InspectorPanelCopy {
        match self {
            Self::Zh => ZH,
            Self::En => EN,
            Self::Ja => JA,
            Self::Es => ES,
            Self::Fr => FR,
            Self::De => DE,
            Self::Ru => RU,
            Self::Pt => PT,
        }
    }
}

/// Shortcut binding shape consumed from the host command catalog.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct InspectorShortcutBinding {
    pub code: String,
    pub second_code: Option<String>,
    pub control: bool,
    pub alt: bool,
    pub shift: bool,
    pub meta: bool,
}

/// Keyboard event state needed by the iframe-forwarding oracle.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct InspectorKeyEvent {
    pub key: String,
    pub code: String,
    pub control: bool,
    pub alt: bool,
    pub shift: bool,
    pub meta: bool,
    pub repeat: bool,
    pub default_prevented: bool,
    pub composing: bool,
    pub alt_graph: bool,
}

/// Whether a key event exactly matches the effective one-stroke Inspector binding.
pub fn inspector_binding_matches(
    event: &InspectorKeyEvent,
    binding: Option<&InspectorShortcutBinding>,
) -> bool {
    if event.default_prevented || event.composing || event.alt_graph {
        return false;
    }
    let Some(binding) = binding else {
        return false;
    };
    binding.second_code.is_none()
        && binding.code == event.code
        && binding.control == event.control
        && binding.alt == event.alt
        && binding.shift == event.shift
        && binding.meta == event.meta
}

/// Pointer-captured resizing state; height is a percentage of the viewport.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InspectorResizeModel {
    pub height: f64,
    drag: Option<ResizeDrag>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct ResizeDrag {
    pointer_id: i32,
    y: f64,
    height: f64,
}

impl Default for InspectorResizeModel {
    fn default() -> Self {
        Self {
            height: DEFAULT_HEIGHT,
            drag: None,
        }
    }
}

impl InspectorResizeModel {
    pub fn clamp_height(value: f64) -> f64 {
        value.clamp(MIN_HEIGHT, MAX_HEIGHT)
    }

    /// Begin a left-button drag when no other pointer owns the divider.
    pub fn pointer_down(&mut self, button: i32, pointer_id: i32, client_y: f64) -> bool {
        if button != 0 || self.drag.is_some() {
            return false;
        }
        self.drag = Some(ResizeDrag {
            pointer_id,
            y: client_y,
            height: self.height,
        });
        true
    }

    /// Move the owned pointer; upward movement increases height by viewport percentage.
    pub fn pointer_move(&mut self, pointer_id: i32, client_y: f64, viewport_height: f64) -> bool {
        let Some(start) = self.drag else {
            return false;
        };
        if start.pointer_id != pointer_id || viewport_height == 0.0 {
            return false;
        }
        self.height =
            Self::clamp_height(start.height + (start.y - client_y) / viewport_height * 100.0);
        true
    }

    /// End or cancel the owned pointer capture.
    pub fn pointer_end(&mut self, pointer_id: i32) -> bool {
        if self.drag.is_some_and(|drag| drag.pointer_id == pointer_id) {
            self.drag = None;
            return true;
        }
        false
    }

    /// Apply the divider keyboard contract: ArrowUp/Down step five points, Home/End clamp.
    pub fn key(&mut self, key: &str) -> bool {
        let next = match key {
            "ArrowUp" => self.height + 5.0,
            "ArrowDown" => self.height - 5.0,
            "Home" => MIN_HEIGHT,
            "End" => MAX_HEIGHT,
            _ => return false,
        };
        self.height = Self::clamp_height(next);
        true
    }
}

/// Window-local panel lifetime independent of the render adapter.
#[derive(Clone, Debug, PartialEq)]
pub struct InspectorPanelModel {
    pub state: PanelState,
    pub height: f64,
}

impl Default for InspectorPanelModel {
    fn default() -> Self {
        Self {
            state: PanelState::Unopened,
            height: DEFAULT_HEIGHT,
        }
    }
}

impl InspectorPanelModel {
    /// Toggle through the same transition table as the registered shortcut.
    pub fn toggle(&mut self) {
        self.state = match self.state {
            PanelState::Visible => PanelState::Hidden,
            PanelState::Unopened | PanelState::Hidden => PanelState::Visible,
        };
    }

    /// Collapse only when currently visible.
    pub fn close(&mut self) {
        if self.state == PanelState::Visible {
            self.state = PanelState::Hidden;
        }
    }

    pub fn resize(&mut self, height: f64) {
        self.height = InspectorResizeModel::clamp_height(height);
    }
}

/// Build the frontend URL with `URLSearchParams` insertion order and encoding.
pub fn inspector_frontend_url(source_id: &InspectorSourceId) -> String {
    let query = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("disableLocaleInfoBar", "true")
        .append_pair("clientSourceId", source_id.as_str())
        .finish();
    format!("inspector/devtools/devtools_app.html?{query}")
}

/// Default key binding assigned on every desktop and web platform.
pub fn default_inspector_binding() -> InspectorShortcutBinding {
    InspectorShortcutBinding {
        code: "Period".to_owned(),
        second_code: None,
        control: true,
        alt: false,
        shift: true,
        meta: false,
    }
}

/// Native GPUI bottom-panel shell.
///
/// The platform-neutral model above owns exact state, sizing, keyboard, and copy. This
/// adapter supplies pixel geometry from `page.module.css` using the GPUI theme palette.
/// The diagnostics surface itself is supplied by `content` so no WebView or HTML fake is
/// introduced at this seam.
pub struct InspectorPanelView {
    pub model: InspectorPanelModel,
    pub locale: InspectorLocale,
    pub content: Option<SharedString>,
    pub on_close: Option<Rc<dyn Fn(&mut Context<Self>)>>,
}

impl InspectorPanelView {
    pub fn new(locale: InspectorLocale) -> Self {
        Self {
            model: InspectorPanelModel::default(),
            locale,
            content: None,
            on_close: None,
        }
    }
}

impl Render for InspectorPanelView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = cx.theme().palette;
        let copy = self.locale.copy();
        let height = self.model.height as f32 / 100.0;
        let mut root = div()
            .relative()
            .flex()
            .flex_col()
            .w_full()
            .h(relative(height))
            .min_h(px(0.0))
            .overflow_hidden()
            .bg(palette.alias_bg_base)
            .border_t(px(0.5))
            .border_color(palette.alias_border_l3)
            .text_color(palette.alias_label_primary);
        if self.model.state != PanelState::Visible {
            return root.hidden();
        }
        root = root.child(
            div()
                .absolute()
                .top(px(0.0))
                .left(px(0.0))
                .right(px(0.0))
                .h(px(6.0))
                .cursor_row_resize()
                .id("inspector-resize-handle")
                .hover(|style| style.bg(palette.alias_interactive_bg_hover)),
        );
        root = root.child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_between()
                .pl(px(12.0))
                .pr(px(12.0))
                .pt(px(6.0))
                .pb(px(4.0))
                .text_size(px(12.0))
                .h(px(30.0))
                .child(copy.title)
                .child(
                    div()
                        .id("inspector-close")
                        .w(px(28.0))
                        .h(px(20.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .child(icon("close-outline").size(14.0))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.model.close();
                            if let Some(callback) = this.on_close.clone() {
                                callback(cx);
                            }
                            cx.notify();
                        })),
                ),
        );
        if self.model.state != PanelState::Unopened {
            root = root.child(
                div().flex_1().w_full().min_w(px(0.0)).min_h(px(0.0)).child(
                    self.content
                        .clone()
                        .unwrap_or_else(|| copy.frame_title.into()),
                ),
            );
        }
        root
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frontend_url_uses_search_params_order() {
        let id = InspectorSourceId::new("client-page").unwrap();
        assert_eq!(
            inspector_frontend_url(&id),
            "inspector/devtools/devtools_app.html?disableLocaleInfoBar=true&clientSourceId=client-page"
        );
    }

    #[test]
    fn panel_toggle_retains_height() {
        let mut panel = InspectorPanelModel::default();
        panel.toggle();
        panel.resize(65.0);
        panel.close();
        assert_eq!(panel.state, PanelState::Hidden);
        panel.toggle();
        assert_eq!(panel.state, PanelState::Visible);
        assert_eq!(panel.height, 65.0);
    }

    #[test]
    fn resize_pointer_is_owned_and_bounded() {
        let mut resize = InspectorResizeModel::default();
        assert!(!resize.pointer_down(2, 1, 500.0));
        assert!(resize.pointer_down(0, 1, 500.0));
        assert!(!resize.pointer_move(2, 0.0, 1000.0));
        assert!(resize.pointer_move(1, 400.0, 1000.0));
        assert_eq!(resize.height, 55.0);
        assert!(resize.pointer_move(1, -10000.0, 1000.0));
        assert_eq!(resize.height, MAX_HEIGHT);
        assert!(resize.pointer_end(1));
        assert!(!resize.pointer_move(1, 0.0, 1000.0));
    }

    #[test]
    fn keyboard_resize_matches_contract() {
        let mut resize = InspectorResizeModel::default();
        assert!(resize.key("ArrowUp"));
        assert_eq!(resize.height, 50.0);
        assert!(resize.key("ArrowDown"));
        assert_eq!(resize.height, 45.0);
        assert!(resize.key("Home"));
        assert_eq!(resize.height, MIN_HEIGHT);
        assert!(resize.key("End"));
        assert_eq!(resize.height, MAX_HEIGHT);
        assert!(!resize.key("a"));
    }

    #[test]
    fn binding_requires_exact_modifiers_and_single_code() {
        let binding = default_inspector_binding();
        let event = InspectorKeyEvent {
            key: ">".to_owned(),
            code: "Period".to_owned(),
            control: true,
            alt: false,
            shift: true,
            meta: false,
            repeat: true,
            default_prevented: false,
            composing: false,
            alt_graph: false,
        };
        assert!(inspector_binding_matches(&event, Some(&binding)));
        assert!(!inspector_binding_matches(
            &InspectorKeyEvent {
                control: false,
                ..event.clone()
            },
            Some(&binding)
        ));
        assert!(!inspector_binding_matches(&event, None));
        let chord = InspectorShortcutBinding {
            second_code: Some("KeyA".to_owned()),
            ..binding
        };
        assert!(!inspector_binding_matches(&event, Some(&chord)));
    }
}
