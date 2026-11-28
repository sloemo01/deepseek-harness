//! Markdown fence layers for display math and unified diffs.

use crate::units::u126a::markdown::markdown_labels;
use dsh_ui_prelude::gpui::{AnyElement, App, IntoElement, ParentElement, Styled, div, px};
use dsh_ui_prelude::{ActiveTheme, Locale};

/// A markdown fence as passed through the layered fence composition.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FenceRequest {
    pub lang: String,
    pub code: String,
    pub streaming: bool,
}

/// Narrow fence-composition facade. Layer registration ordering is owned by the
/// conversation renderer; each layer either handles a language or delegates.
pub trait FenceLayer: Send + Sync {
    fn language(&self) -> &'static str;
    fn render(
        &self,
        request: &FenceRequest,
        inner: AnyElement,
        locale: Locale,
        cx: &App,
    ) -> AnyElement;
}

fn fence_chrome(code: &str, _diff: bool, streaming: bool, locale: Locale, cx: &App) -> AnyElement {
    let p = cx.theme().palette;
    let labels = markdown_labels(locale).code;
    div()
        .rounded(px(10.0))
        .bg(p.alias_markdown_code_block)
        .border(px(0.5))
        .border_color(p.alias_border_l1)
        .px(px(12.0))
        .py(px(8.0))
        .font_family("monospace")
        .text_size(px(12.0))
        .line_height(px(18.0))
        .child(if streaming {
            format!("{code}\n{}", labels.copy_label)
        } else {
            code.to_owned()
        })
        .into_any_element()
}

pub struct MathFenceLayer;

impl FenceLayer for MathFenceLayer {
    fn language(&self) -> &'static str {
        "math"
    }
    /// Show display TeX only after settlement; while streaming the inner source
    /// remains visible so partial formulas never become typesetting errors.
    fn render(
        &self,
        request: &FenceRequest,
        inner: AnyElement,
        locale: Locale,
        cx: &App,
    ) -> AnyElement {
        if request.streaming {
            inner
        } else {
            fence_chrome(&request.code, false, false, locale, cx)
        }
    }
}

pub struct DiffFenceLayer {
    pub language: &'static str,
}

impl FenceLayer for DiffFenceLayer {
    fn language(&self) -> &'static str {
        self.language
    }
    /// Unified-diff rows replace the inner code block for both `diff` and `patch`.
    fn render(
        &self,
        request: &FenceRequest,
        _inner: AnyElement,
        locale: Locale,
        cx: &App,
    ) -> AnyElement {
        fence_chrome(&request.code, true, request.streaming, locale, cx)
    }
}

/// Exact registration order from `register.ts`: math first, then diff/patch.
pub fn chat_fence_layers() -> Vec<Box<dyn FenceLayer>> {
    vec![
        Box::new(MathFenceLayer),
        Box::new(DiffFenceLayer { language: "diff" }),
        Box::new(DiffFenceLayer { language: "patch" }),
    ]
}

pub fn render_fence_with_layers(
    request: &FenceRequest,
    inner: AnyElement,
    layers: &[Box<dyn FenceLayer>],
    locale: Locale,
    cx: &App,
) -> AnyElement {
    for layer in layers {
        if layer.language() == request.lang {
            return layer.render(request, inner, locale, cx);
        }
    }
    inner
}
