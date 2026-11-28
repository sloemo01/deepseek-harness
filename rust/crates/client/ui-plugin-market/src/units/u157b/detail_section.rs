//! Native port of `PluginDetailSection.tsx`: read and render an entry
//! version's detail document in the active language.
//!
//! The pure mapping (`detailDocumentState` of the shared primitive, applied
//! to the market's [`DetailState`]) is platform-neutral; the GPUI render
//! adapter carries the exact chrome metrics of `DetailDocument.module.css`:
//!
//! - `.section`: column, 12px gaps, `min-width: 0`.
//! - `.document`: scrollable region capped at `min(560px, 60vh)`, 0.5px
//!   horizontal rules, 12px vertical padding, focus ring at 3px offset.
//! - `.failure`: row with a 10px gap; the message is 13px/20px error text
//!   behind a state dot, the retry an outline `sm` button.
//! - `.skeleton`: three 12px bars of `--dsw-radius-xs` rounding, widths
//!   `min(480px, 90%)`/`min(480px, 90%)`/`min(240px, 50%)`, pulsing over 2s
//!   (`opacity` keys `1 → 0.6` at 40% `→ 1`), still under reduced motion.
//!
//! Cross-lane facade: [`DetailMarkdown`] is the seat of the shared
//! `MarkdownText` renderer owned by the ui-primitives migration lane (copy
//! buttons, wrap toggles, footnote navigation, reference links). The
//! integration should inject that lane's port when it lands; until then
//! [`StructuralMarkdown`] renders the document's blocks and inline text
//! natively, including resolver-accepted and absolute HTTP(S) images, with
//! relative links staying text exactly as the oracle requires.

use std::{rc::Rc, time::Duration};

use dsh_ui_prelude::{
    ActiveTheme, FocusRing,
    gpui::{
        Animation, AnimationExt, AnyElement, App, ElementId, InteractiveElement, IntoElement,
        ParentElement, ScrollHandle, SharedString, StatefulInteractiveElement, Styled, Window, div,
        img, prelude::*, px, relative,
    },
    markdown::{self, MarkdownKind, Tag},
    metrics::radius,
};

use super::super::u157a::{
    locales,
    model::PluginDetail,
    store::{
        DetailRequest, DetailState, DetailsState, DiscoverController, PluginMarketRemote,
        RegistryProbe, detail_key,
    },
    view::{ButtonVariant, small_button, state_dot},
};

// ---------------------------------------------------------------------------
// Pure state mapping (oracle: DetailDocument.tsx + PluginDetailSection.tsx).
// ---------------------------------------------------------------------------

/// One read of a long Markdown description, as the owner tracks it.
///
/// Oracle: `DetailDocumentRead`; absence (`undefined` before the read
/// starts) is the `Option` around it.
#[derive(Clone, Debug, PartialEq)]
pub enum DetailDocumentRead {
    /// The read is in flight.
    Loading,
    /// The read settled with a document or none.
    Ready {
        /// The document's Markdown; `None` when the version has no document.
        markdown: Option<String>,
    },
    /// The read failed with a localized message.
    Error {
        /// The owner's localized failure message.
        message: String,
    },
}

/// The state the detail document section shows for a read.
///
/// Oracle: `DetailDocumentState`.
#[derive(Clone, Debug, PartialEq)]
pub enum DetailDocumentState {
    /// Loading until the read settles.
    Loading,
    /// The document, once found.
    Found {
        /// The document's Markdown source.
        markdown: String,
    },
    /// The version has no document; nothing renders.
    None,
    /// The failure message with a retry.
    Error {
        /// The localized failure message.
        message: String,
    },
}

/**
 * The state the section shows for an owner's read: loading until it settles,
 * then the document, none, or the failure.
 *
 * Oracle: `detailDocumentState` of `DetailDocument.tsx`, byte-exact:
 * `undefined` and `loading` both show loading; `ready` without a Markdown
 * document shows none; `error` passes its message through.
 */
pub fn detail_document_state(read: Option<&DetailDocumentRead>) -> DetailDocumentState {
    match read {
        Some(DetailDocumentRead::Ready { markdown }) => match markdown {
            None => DetailDocumentState::None,
            Some(markdown) => DetailDocumentState::Found {
                markdown: markdown.clone(),
            },
        },
        Some(DetailDocumentRead::Error { message }) => DetailDocumentState::Error {
            message: message.clone(),
        },
        None | Some(DetailDocumentRead::Loading) => DetailDocumentState::Loading,
    }
}

/**
 * The read a market detail state carries, in the oracle's mapping of
 * `PluginDetailSection`: an error read localizes its failure kind through the
 * section's dictionary; a ready read carries the Markdown of a found document
 * or none.
 *
 * Oracle: the `shown` computation of `PluginDetailSection` —
 * `state?.status === 'error'` maps through `FAILURE_KEYS`, `undefined` or
 * `loading` pass through, and ready reads carry
 * `detail?.status === 'found' ? detail.markdown : undefined`.
 */
pub fn market_read(state: Option<&DetailState>, language: &str) -> DetailDocumentRead {
    match state {
        Some(DetailState::Error(failure)) => DetailDocumentRead::Error {
            message: locales::message(language, failure.key(), &[]),
        },
        Some(DetailState::Ready(detail)) => DetailDocumentRead::Ready {
            markdown: match detail {
                PluginDetail::Found { markdown, .. } => Some(markdown.clone()),
                PluginDetail::None => None,
            },
        },
        None | Some(DetailState::Loading) => DetailDocumentRead::Loading,
    }
}

/// The state a detail section shows for a market read, composed.
pub fn market_document_state(state: Option<&DetailState>, language: &str) -> DetailDocumentState {
    detail_document_state(Some(&market_read(state, language)))
}

/**
 * Whether the section starts the read itself: the controller forgot it —
 * after a connection reset, which clears every detail read — so the section
 * asks again on mount. A read present in any state does not restart.
 *
 * Oracle: the `useEffect` of `PluginDetailSection` keyed on the read's
 * identity, running only while `state === undefined`.
 */
pub fn should_load(state: Option<&DetailState>) -> bool {
    state.is_none()
}

// ---------------------------------------------------------------------------
// Copy assembly (oracle: useDetailDocumentLabels over PropsLocale<'pluginMarket'>).
// ---------------------------------------------------------------------------

/// Localized chrome of the Markdown body, as the shared renderer consumes it.
///
/// Oracle: `MarkdownLabels` narrowed to what `useDetailDocumentLabels`
/// assembles — the code-block toolbar labels and the footnote section title.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MarkdownChrome {
    /// Copy button label of a code block.
    pub copy_label: String,
    /// Copied confirmation label of a code block.
    pub copied_label: String,
    /// Accessible name of a code block.
    pub code_label: String,
    /// Wrap toggle label of a code block.
    pub wrap_label: String,
    /// Unwrap toggle label of a code block.
    pub unwrap_label: String,
    /// Title of the footnote section.
    pub footnotes: String,
}

/// Translated strings of a detail document's chrome.
///
/// Oracle: `DetailDocumentCopy`; `copy`, `copied`, and the `codeBlock.*`
/// keys are absent from the `pluginMarket` dictionaries, so they resolve to
/// their own key text, exactly as the framework's `t` leaves unknown keys.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DetailDocumentCopy {
    /// Accessible name of the scrollable document region.
    pub title: String,
    /// Accessible name of the loading placeholder.
    pub loading: String,
    /// Retry button text.
    pub retry: String,
    /// Markdown chrome.
    pub markdown: MarkdownChrome,
}

/// Assemble the copy of one language from the unit's dictionaries.
///
/// Oracle: the `useDetailDocumentLabels` call of `PluginDetailSection` over
/// `t` — reference stability is a React concern with no Rust analogue.
pub fn detail_copy(language: &str) -> DetailDocumentCopy {
    let t = |key: &str| locales::message(language, key, &[]);
    DetailDocumentCopy {
        title: t("detailTitle"),
        loading: t("detailLoading"),
        retry: t("retry"),
        markdown: MarkdownChrome {
            copy_label: t("copy"),
            copied_label: t("copied"),
            code_label: t("codeBlock.title"),
            wrap_label: t("codeBlock.wrap"),
            unwrap_label: t("codeBlock.unwrap"),
            footnotes: t("footnotes"),
        },
    }
}

// ---------------------------------------------------------------------------
// Image resolution (oracle: MarkdownText's image admission rule).
// ---------------------------------------------------------------------------

/// Resolves a detail document's relative image destinations to displayable
/// URLs; the oracle's `MarkdownPathImages.resolve`.
pub type ImageResolver = Rc<dyn Fn(&str) -> Option<String>>;

/**
 * The displayable URL of an image destination, or `None` when it must not
 * load: only images the owner's resolver accepts, or absolute HTTP(S)
 * images, load.
 *
 * Oracle: the admission rule documented on `DetailDocument`; the resolver
 * (`detailImage` of the store) already refuses absolute, protocol-relative,
 * and fragment destinations, so an absolute HTTP(S) destination reaching
 * this fallback is the document's own remote image.
 */
pub fn resolve_image_destination(resolver: &ImageResolver, destination: &str) -> Option<String> {
    if let Some(resolved) = resolver(destination) {
        return Some(resolved);
    }
    let lower = destination.to_ascii_lowercase();
    if lower.starts_with("https://") || lower.starts_with("http://") {
        return Some(destination.to_owned());
    }
    None
}

// ---------------------------------------------------------------------------
// Markdown render seat (cross-lane facade).
// ---------------------------------------------------------------------------

/**
 * The shared untrusted-Markdown renderer, narrowed to what a detail document
 * needs.
 *
 * Cross-lane facade: the ui-primitives migration lane owns the real port of
 * `MarkdownText` (code-block copy buttons and wrap toggles, footnote
 * navigation, reference links, tables). Inject it here when it lands; the
 * [`StructuralMarkdown`] fallback below already enforces the oracle's
 * security invariants — raw HTML omitted, relative links as text, and the
 * image admission rule of [`resolve_image_destination`].
 */
pub trait DetailMarkdown {
    /// Render one settled document.
    fn render(
        &self,
        markdown: &str,
        images: &ImageResolver,
        chrome: &MarkdownChrome,
        cx: &App,
    ) -> AnyElement;
}

/// Structural fallback renderer over the ui-prelude CommonMark parse.
pub struct StructuralMarkdown;

impl StructuralMarkdown {
    fn inline_text(node: &markdown::MarkdownNode, images: &ImageResolver, out: &mut String) {
        match &node.kind {
            MarkdownKind::Text(text) => out.push_str(text),
            MarkdownKind::InlineCode(text) => out.push_str(text),
            MarkdownKind::SoftBreak => out.push('\n'),
            MarkdownKind::HardBreak => out.push('\n'),
            MarkdownKind::TaskMarker(checked) => {
                out.push_str(if *checked { "☑ " } else { "☐ " })
            }
            MarkdownKind::FootnoteReference(name) => {
                out.push('[');
                out.push_str(name);
                out.push(']');
            }
            MarkdownKind::Rule | MarkdownKind::CodeBlock { .. } => {}
            MarkdownKind::Container(tag) => {
                // Images render as elements through `collect_images`; inline
                // they contribute their alt text, which is also what a refused
                // image falls back to. Links of every destination render
                // their text; relative links stay text exactly, and the
                // fallback does not wire absolute links to the browser (the
                // cross-lane seat's obligation, documented on
                // `DetailMarkdown`).
                let _ = tag;
                for child in &node.children {
                    Self::inline_text(child, images, out);
                }
            }
        }
    }

    /// The images a block carries: each admitted image beside its alt text.
    fn collect_images<'n>(
        node: &'n markdown::MarkdownNode,
        images: &ImageResolver,
        out: &mut Vec<(String, String)>,
    ) {
        if let MarkdownKind::Container(Tag::Image { dest_url, .. }) = &node.kind {
            if let Some(url) = resolve_image_destination(images, dest_url.as_ref()) {
                let mut alt = String::new();
                for child in &node.children {
                    if let MarkdownKind::Text(text) = &child.kind {
                        alt.push_str(text);
                    }
                }
                out.push((url, alt));
            }
        }
        if !matches!(&node.kind, MarkdownKind::Container(Tag::Image { .. })) {
            for child in &node.children {
                Self::collect_images(child, images, out);
            }
        }
    }

    fn block(
        node: &markdown::MarkdownNode,
        images: &ImageResolver,
        chrome: &MarkdownChrome,
        cx: &App,
    ) -> AnyElement {
        let p = cx.theme().palette;
        match &node.kind {
            MarkdownKind::Container(Tag::Heading { level, .. }) => {
                let mut text = String::new();
                for child in &node.children {
                    Self::inline_text(child, images, &mut text);
                }
                let size = match level {
                    markdown::HeadingLevel::H1 => 20.0,
                    markdown::HeadingLevel::H2 => 17.0,
                    _ => 15.0,
                };
                div()
                    .text_size(px(size))
                    .line_height(px(size + 8.0))
                    .font_weight(dsh_ui_prelude::gpui::FontWeight(500.0))
                    .child(text)
                    .into_any_element()
            }
            MarkdownKind::Container(Tag::BlockQuote(_)) => {
                let mut column = div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .pl(px(8.0))
                    .border_l(px(2.0))
                    .border_color(p.alias_border_l3)
                    .text_color(p.alias_label_secondary);
                for child in &node.children {
                    column = column.child(Self::block(child, images, chrome, cx));
                }
                column.into_any_element()
            }
            MarkdownKind::Container(Tag::List(first)) => {
                let mut column = div().flex().flex_col().gap(px(2.0));
                let mut index = first.unwrap_or(1);
                for child in &node.children {
                    let ordered = first.is_some();
                    let marker = if ordered {
                        let marker = format!("{index}.");
                        index += 1;
                        marker
                    } else {
                        "•".to_owned()
                    };
                    let mut text = String::new();
                    for inline in &child.children {
                        Self::inline_text(inline, images, &mut text);
                    }
                    column = column.child(
                        div()
                            .flex()
                            .gap(px(6.0))
                            .child(div().flex_none().w(px(18.0)).child(marker))
                            .child(div().min_w_0().child(text)),
                    );
                }
                column.into_any_element()
            }
            MarkdownKind::Container(Tag::FootnoteDefinition(_)) => {
                // Footnote definitions render in the document's order at the
                // position the parser emits them; the shared renderer's
                // numbered section and back-navigation are the cross-lane
                // seat's obligation.
                let mut text = String::new();
                for child in &node.children {
                    Self::inline_text(child, images, &mut text);
                }
                div()
                    .text_size(px(12.0))
                    .line_height(px(18.0))
                    .text_color(p.alias_label_secondary)
                    .child(text)
                    .into_any_element()
            }
            MarkdownKind::Container(_) => {
                let mut text = String::new();
                for child in &node.children {
                    Self::inline_text(child, images, &mut text);
                }
                let mut admitted = Vec::new();
                Self::collect_images(node, images, &mut admitted);
                if admitted.is_empty() {
                    return div()
                        .text_size(px(14.0))
                        .line_height(px(22.0))
                        .child(text)
                        .into_any_element();
                }
                let mut column = div().flex().flex_col().gap(px(8.0)).min_w_0();
                column = column.child(div().text_size(px(14.0)).line_height(px(22.0)).child(text));
                for (url, alt) in admitted {
                    column = column.child(
                        img(url)
                            .with_fallback(move || {
                                div()
                                    .text_size(px(12.0))
                                    .line_height(px(18.0))
                                    .child(alt.clone())
                                    .into_any_element()
                            })
                            .max_w_full(),
                    );
                }
                column.into_any_element()
            }
            MarkdownKind::CodeBlock { text, info } => {
                let mut block = div()
                    .flex()
                    .flex_col()
                    .rounded(px(radius::SM))
                    .bg(p.alias_bg_module_platform)
                    .overflow_hidden();
                let mut head = div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(px(10.0))
                    .h(px(28.0))
                    .text_size(px(11.0))
                    .line_height(px(16.0))
                    .text_color(p.alias_label_tertiary)
                    .child(info.clone().unwrap_or_else(|| chrome.code_label.clone()));
                head = head.child(SharedString::from(chrome.copy_label.clone()));
                block = block.child(head);
                block
                    .child(
                        div()
                            .p(px(10.0))
                            .pt(px(0.0))
                            .text_size(px(12.0))
                            .line_height(px(18.0))
                            .font_family(cx.theme().typography.code_family.clone())
                            .child(text.clone()),
                    )
                    .into_any_element()
            }
            MarkdownKind::Rule => div().h(px(0.5)).bg(p.alias_border_l1).into_any_element(),
            _ => {
                let mut text = String::new();
                Self::inline_text(node, images, &mut text);
                div().child(text).into_any_element()
            }
        }
    }
}

impl DetailMarkdown for StructuralMarkdown {
    fn render(
        &self,
        document: &str,
        images: &ImageResolver,
        chrome: &MarkdownChrome,
        cx: &App,
    ) -> AnyElement {
        let nodes = markdown::parse(document);
        let mut column = div().flex().flex_col().gap(px(8.0)).min_w_0();
        for node in &nodes {
            column = column.child(Self::block(node, images, chrome, cx));
        }
        column.into_any_element()
    }
}

// ---------------------------------------------------------------------------
// GPUI render adapter (oracle: DetailDocument.tsx + PluginDetailSection.tsx).
// ---------------------------------------------------------------------------

/// Injected environment of the section's rendering.
#[derive(Clone)]
pub struct DetailSectionSeams {
    /// The platform's reduced-motion preference, disabling the skeleton pulse.
    pub reduced_motion: Rc<dyn Fn() -> bool>,
    /// The shared Markdown renderer; see [`DetailMarkdown`].
    pub markdown: Rc<dyn DetailMarkdown>,
}

/// The skeleton pulse of `dsh-plugin-detail-skeleton`: 2s with the oracle's
/// opacity keys (`1` at 0%, `0.6` at 40%, `1` at 80% and 100%).
fn skeleton_bar(
    id: impl Into<ElementId>,
    width: dsh_ui_prelude::gpui::DefiniteLength,
    max_width: f32,
    reduced_motion: bool,
    cx: &App,
) -> AnyElement {
    let frame = div()
        .h(px(12.0))
        .w(width)
        .max_w(px(max_width))
        .rounded(px(radius::XS))
        .bg(cx.theme().palette.alias_bg_skeleton);
    if reduced_motion {
        return frame.into_any_element();
    }
    frame
        .with_animation(
            id,
            Animation::new(Duration::from_millis(2000)).repeat(),
            |element, progress| {
                // Piecewise-linear keys of the oracle's keyframes.
                let opacity = if progress < 0.4 {
                    1.0 - 0.4 * (progress / 0.4)
                } else {
                    0.6 + 0.4 * ((progress - 0.4) / 0.6)
                };
                element.opacity(opacity)
            },
        )
        .into_any_element()
}

/**
 * Render one version's detail document section.
 *
 * Oracle: `PluginDetailSection` — a read the controller forgot starts again
 * here (`should_load`, the oracle's mount effect); nothing renders for a
 * version without a document; a failure shows its localized message with a
 * retry that bypasses the Host's cached result.
 *
 * The image resolver is the oracle's `useMemo` composition: destinations
 * resolve through the controller's `detail_image` beside the document.
 */
pub fn render_detail_section<R: PluginMarketRemote + 'static, P: RegistryProbe + 'static>(
    controller: &Rc<DiscoverController<R, P>>,
    request: &DetailRequest,
    details: &DetailsState,
    language: &str,
    seams: &DetailSectionSeams,
    scroll: &ScrollHandle,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let key = detail_key(request, language);
    let state = details.get(&key);
    if should_load(state) {
        // The key names the request completely; a read the controller forgot,
        // after a connection reset, starts again.
        controller.load_detail(request.clone(), language);
    }
    let copy = detail_copy(language);
    let shown = market_document_state(state, language);
    let p = cx.theme().palette;

    let body = match &shown {
        DetailDocumentState::None => {
            // Nothing renders for `none` — the oracle returns null.
            return div().into_any_element();
        }
        DetailDocumentState::Loading => div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(skeleton_bar(
                "detail-skeleton-0",
                relative(0.9).into(),
                480.0,
                (seams.reduced_motion)(),
                cx,
            ))
            .child(skeleton_bar(
                "detail-skeleton-1",
                relative(0.9).into(),
                480.0,
                (seams.reduced_motion)(),
                cx,
            ))
            .child(skeleton_bar(
                "detail-skeleton-2",
                relative(0.5).into(),
                240.0,
                (seams.reduced_motion)(),
                cx,
            ))
            .into_any_element(),
        DetailDocumentState::Error { message } => {
            let controller = controller.clone();
            let request_retry = request.clone();
            let language_retry = language.to_owned();
            div()
                .flex()
                .items_center()
                .gap(px(10.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .text_size(px(13.0))
                        .line_height(px(20.0))
                        .text_color(p.alias_state_error_primary)
                        .child(state_dot(p.alias_state_error_primary.into()))
                        .child(message.clone()),
                )
                .child(small_button(
                    "plugin-detail-retry",
                    ButtonVariant::Outline,
                    true,
                    copy.retry.clone(),
                    move |_, _| controller.retry_detail(request_retry.clone(), &language_retry),
                    cx,
                ))
                .into_any_element()
        }
        DetailDocumentState::Found { markdown } => {
            let document = details
                .get(&key)
                .and_then(|state| match state {
                    DetailState::Ready(PluginDetail::Found { document, .. }) => {
                        Some(document.clone())
                    }
                    _ => None,
                })
                .unwrap_or_default();
            let controller = controller.clone();
            let images: ImageResolver =
                Rc::new(move |destination: &str| controller.detail_image(&document, destination));
            // `max-height: min(560px, 60vh)`.
            let viewport = window.viewport_size();
            let cap = px(560.0).min(viewport.height * 0.6);
            div()
                .id("plugin-detail-document")
                .min_w_0()
                .max_h(cap)
                .overflow_y_scroll()
                .track_scroll(scroll)
                .border_t(px(0.5))
                .border_b(px(0.5))
                .border_color(p.alias_border_l1)
                .py(px(12.0))
                .tab_index(0)
                .focus_ring(cx)
                .child(seams.markdown.render(markdown, &images, &copy.markdown, cx))
                .into_any_element()
        }
    };

    // `.section`: column, 12px gaps, min-width 0 (`data-detail-document`).
    div()
        .flex()
        .flex_col()
        .gap(px(12.0))
        .min_w_0()
        .child(body)
        .into_any_element()
}
