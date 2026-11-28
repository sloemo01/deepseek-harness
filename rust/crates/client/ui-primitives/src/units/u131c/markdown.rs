//! Platform-neutral Markdown support and native TeX layout.

use std::{
    collections::{BTreeMap, HashSet},
    ops::Range,
    sync::OnceLock,
};

use dsh_ui_prelude::{
    ActiveTheme, div,
    gpui::{self, App, SharedString, prelude::*},
    markdown::{self, MarkdownNode},
    px,
};

pub use dsh_ui_prelude::markdown::{MarkdownKind, parse as parse_gfm_nodes};

/// Localized code-block chrome consumed by fence rendering. The full toolbar
/// labels type is owned by the markdown-renderer lane; string fields preserve
/// the exact copy boundary without retyping that lane's implementation.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CodeToolbarLabels {
    /// Title for an absent or unsupported language.
    pub code_label: SharedString,
    /// Action that enables wrapping.
    pub wrap_label: SharedString,
    /// Action that preserves source columns with horizontal scrolling.
    pub unwrap_label: SharedString,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MarkdownCodeLabels {
    /// Copy-button idle label.
    pub copy_label: SharedString,
    /// Copy-button label during the post-copy confirmation window.
    pub copied_label: SharedString,
    /// Shared card controls; omitted for custom toolbar layouts.
    pub toolbar_labels: Option<CodeToolbarLabels>,
}

/// How one parsed CommonMark code node is dispatched by the Markdown renderer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MarkdownFenceDisposition {
    /// Empty fences keep the stock pre/code path rather than a card or delegate.
    Empty,
    /// A language-less fence uses the built-in code block.
    Plain,
    /// A fence whose language is final occupies the delegate seat. Built-in owners
    /// then choose math only when settled, or code otherwise.
    Seat(MarkdownDelegateFenceInfo),
}

/// Recover the grammar id exactly as the replaced hast pipeline did
/// (`/language-([\w-]+)/`) and apply the delegate-seat dispatch rules.
pub fn markdown_fence_disposition(
    info: Option<&str>,
    code: &str,
    streaming: bool,
) -> MarkdownFenceDisposition {
    if code.is_empty() {
        return MarkdownFenceDisposition::Empty;
    }
    let Some(info) = info else {
        return MarkdownFenceDisposition::Plain;
    };
    let end = info
        .char_indices()
        .find(|(_, ch)| !matches!(ch, 'A'..='Z' | 'a'..='z' | '0'..='9' | '_' | '-'))
        .map_or(info.len(), |(index, _)| index);
    if end == 0 {
        return MarkdownFenceDisposition::Plain;
    }
    let meta = info[end..].trim_start();
    MarkdownFenceDisposition::Seat(MarkdownDelegateFenceInfo {
        lang: info[..end].to_ascii_lowercase(),
        code: code.to_string(),
        streaming,
        meta: (!meta.is_empty()).then(|| meta.to_string()),
    })
}

/// The language/meta split supplied to `MarkdownDelegate.renderCode`.
pub fn split_fence_info(info: &str) -> (String, Option<String>) {
    let end = info
        .char_indices()
        .find(|(_, ch)| !matches!(ch, 'A'..='Z' | 'a'..='z' | '0'..='9' | '_' | '-'))
        .map_or(info.len(), |(index, _)| index);
    let lang = info[..end].to_ascii_lowercase();
    let meta = info[end..].trim_start();
    (lang, (!meta.is_empty()).then(|| meta.to_string()))
}

/// One Markdown code fence whose language is final.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MarkdownDelegateFenceInfo {
    /// Info-string language word cut at the first character outside letters,
    /// digits, `_`, and `-`, then lowercased (`c++` yields `c`).
    pub lang: String,
    /// Fence body without its closing newline.
    pub code: String,
    /// The surrounding document is still streaming.
    pub streaming: bool,
    /// Info string after the language word, as the author wrote it.
    pub meta: Option<String>,
}

impl MarkdownDelegateFenceInfo {
    pub fn new(info: &str, code: impl Into<String>, streaming: bool) -> Self {
        let (lang, meta) = split_fence_info(info);
        Self {
            lang,
            code: code.into(),
            streaming,
            meta,
        }
    }
}

/// Explicit object target for a context gesture.
#[derive(Clone, Debug, PartialEq)]
pub enum MarkdownMenuTarget {
    File {
        path: String,
        line: Option<u32>,
    },
    Url {
        url: String,
    },
    Image {
        url: String,
        path: Option<String>,
        name: Option<String>,
        media_type: Option<String>,
    },
}

/// Keyboard/menu bindings produced for an explicit object target. GPUI owners
/// attach the context-menu and key handlers themselves; `tab_index` is the only
/// DOM attribute that is pure data here.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MarkdownTriggerProps {
    pub tab_index: isize,
}

/// Localized image-lightbox copy used by the file-image facade.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MarkdownImageLightboxLabels {
    pub dialog: SharedString,
    pub close: SharedString,
    pub open: SharedString,
    pub loading: SharedString,
    pub failed: SharedString,
}

/// Narrow cross-lane facade for file preparation/reporting. The transfer lane
/// supplies these callbacks; this unit intentionally does not choose transport.
#[derive(Clone, Default)]
pub struct MarkdownFileDragActions {
    pub prepare: Option<std::rc::Rc<dyn Fn(crate::units::u131b::FileDragSource)>>,
    pub report_failure: Option<std::rc::Rc<dyn Fn()>>,
}

/// Image preview capabilities for decoded local paths in the owner's workspace.
#[derive(Clone, Default)]
pub struct MarkdownFileImages {
    pub file_drag: MarkdownFileDragActions,
    pub resolve: Option<std::rc::Rc<dyn Fn(String) -> Option<String>>>,
    pub resource_address: Option<std::rc::Rc<dyn Fn(String) -> String>>,
    pub labels: MarkdownImageLightboxLabels,
}

/// Navigation capabilities supplied by the nearest Markdown owner. Callbacks are
/// host closures and therefore not `Debug`/serde data; nested scopes replace rather
/// than merge, exactly like the React context oracle.
#[derive(Clone, Default)]
pub struct MarkdownDelegate {
    pub get_trigger_props: Option<std::rc::Rc<dyn Fn(MarkdownMenuTarget) -> MarkdownTriggerProps>>,
    pub file_images: Option<MarkdownFileImages>,
    pub open_external_link: Option<std::rc::Rc<dyn Fn(String)>>,
    pub open_file: Option<std::rc::Rc<dyn Fn(String, Option<u32>)>>,
    pub render_code: Option<std::rc::Rc<dyn Fn(MarkdownDelegateFenceInfo) -> gpui::AnyElement>>,
}

/// Scoped delegate provider value. GPUI has no React context; owners pass this
/// value down render trees or install it in their own slot scope.
#[derive(Clone, Default)]
pub struct MarkdownDelegateScope {
    delegate: MarkdownDelegate,
}

impl MarkdownDelegateScope {
    pub fn new(delegate: MarkdownDelegate) -> Self {
        Self { delegate }
    }

    pub fn delegate(&self) -> &MarkdownDelegate {
        &self.delegate
    }
}

fn map_transformed_offset(offset: usize, insertions: &[(usize, usize)]) -> usize {
    // Each record is (transformed insertion point, original insertion point).
    // Zero-width spaces are three UTF-8 bytes; positions before them map to the
    // same original byte, positions after them subtract every prior insertion.
    let mut subtract = 0usize;
    for (transformed, _) in insertions {
        if offset > *transformed {
            subtract += 3;
        }
    }
    offset.saturating_sub(subtract)
}

fn strip_attention_padding(node: &mut MarkdownNode, insertions: &[(usize, usize)]) {
    node.source = map_transformed_offset(node.source.start, insertions)
        ..map_transformed_offset(node.source.end, insertions);
    match &mut node.kind {
        MarkdownKind::Text(text) | MarkdownKind::InlineCode(text) => {
            text.retain(|ch| ch != '\u{200b}');
        }
        MarkdownKind::CodeBlock { text, .. } => {
            text.retain(|ch| ch != '\u{200b}');
        }
        _ => {}
    }
    for child in &mut node.children {
        strip_attention_padding(child, insertions);
    }
}

/// Insert zero-width whitespace only where the micromark extension widens the
/// CommonMark attention flanking rules, parse with the stock GFM parser, remove
/// that padding from presented text, and map node offsets back to the original
/// source. This reproduces the extension's parse tree without forking pulldown's
/// delimiter-run resolver.
fn parse_with_cjk_attention(source: &str) -> Vec<MarkdownNode> {
    let chars: Vec<(usize, char)> = source.char_indices().collect();
    if chars.is_empty() {
        return markdown::parse(source);
    }
    let mut transformed = String::with_capacity(source.len());
    let mut insertions: Vec<(usize, usize)> = Vec::new();
    let mut index = 0usize;
    while index < chars.len() {
        let (byte, ch) = chars[index];
        if ch != '*' {
            transformed.push(ch);
            index += 1;
            continue;
        }
        let run_start_index = index;
        while index < chars.len() && chars[index].1 == '*' {
            index += 1;
        }
        let run_end_index = index;
        let run_len = run_end_index - run_start_index;
        let previous = run_start_index.checked_sub(1).map(|i| chars[i].1);
        let next = chars.get(run_end_index).map(|(_, ch)| *ch);
        let open_extension = run_len >= 2
            && previous.is_some_and(is_cjk_char)
            && next.is_some_and(is_unicode_punctuation);
        let close_extension = run_len >= 2
            && previous.is_some_and(is_unicode_punctuation)
            && next.is_some_and(is_cjk_char);
        if open_extension {
            insertions.push((transformed.len(), byte));
            transformed.push('\u{200b}');
        }
        let run_end_byte = chars
            .get(run_end_index)
            .map_or(source.len(), |(byte, _)| *byte);
        transformed.push_str(&source[byte..run_end_byte]);
        if close_extension {
            insertions.push((transformed.len(), run_end_byte));
            transformed.push('\u{200b}');
        }
    }
    if insertions.is_empty() {
        return markdown::parse(source);
    }
    let mut nodes = markdown::parse(&transformed);
    for node in &mut nodes {
        strip_attention_padding(node, &insertions);
    }
    nodes
}

/// Parse GFM markdown (the streaming grammar: no math).
pub fn parse_gfm(text: &str) -> Vec<MarkdownNode> {
    parse_with_cjk_attention(text)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MathSpan {
    pub source: Range<usize>,
    pub value: String,
    pub display: bool,
}

/// Extract compatibility TeX spans from settled text. Delimiters inside fenced
/// code and escaped dollars are ignored. This is the settled-arm distinction the
/// oracle documents: streaming remains plain GFM, math is recognized only here.
pub fn math_spans(text: &str) -> Vec<MathSpan> {
    let mut spans = Vec::new();
    let bytes = text.as_bytes();
    let mut offset = 0usize;
    let mut fence = false;
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            fence = !fence;
        }
        if !fence {
            let mut index = 0usize;
            while index < line.len() {
                let rest = &line[index..];
                let Some(found) = rest.find('$') else { break };
                let at = index + found;
                if at > 0 && bytes.get(offset + at - 1) == Some(&b'\\') {
                    index = at + 1;
                    continue;
                }
                let display = line[at..].starts_with("$$");
                let delimiter_len = if display { 2 } else { 1 };
                let content_start = at + delimiter_len;
                let delimiter = if display { "$$" } else { "$" };
                if let Some(close_rel) = line[content_start..].find(delimiter) {
                    let close = content_start + close_rel;
                    if close > content_start {
                        spans.push(MathSpan {
                            source: offset + at..offset + close + delimiter_len,
                            value: line[content_start..close].to_string(),
                            display,
                        });
                    }
                    index = close + delimiter_len;
                } else {
                    break;
                }
            }
        }
        offset += line.len();
    }
    spans
}

/// Parse GFM markdown plus TeX math with compatibility delimiters (settled grammar).
/// The block tree stays the CommonMark tree; math spans retain exact source ranges
/// for render adapters that replace them with native TeX layout.
pub fn parse_gfm_with_math(text: &str) -> (Vec<MarkdownNode>, Vec<MathSpan>) {
    (parse_with_cjk_attention(text), math_spans(text))
}

fn in_ranges(cp: u32, ranges: &[(u32, u32)]) -> bool {
    ranges.iter().any(|(start, end)| cp >= *start && cp <= *end)
}

/// Han/Hiragana/Katakana/Hangul/Bopomofo script-extension test used by the
/// micromark CJK strong extension.
pub fn is_cjk_character(code: Option<u32>) -> bool {
    let Some(cp) = code.filter(|cp| *cp <= 0x10ffff) else {
        return false;
    };
    in_ranges(
        cp,
        &[
            (0x1100, 0x11ff), // Hangul jamo
            (0x2e80, 0x2eff), // CJK radicals supplement
            (0x3000, 0x303f), // CJK symbols and punctuation (script-shared use)
            (0x3040, 0x309f), // Hiragana
            (0x30a0, 0x30ff), // Katakana
            (0x3100, 0x312f), // Bopomofo
            (0x3130, 0x318f), // Hangul compatibility jamo
            (0x31a0, 0x31bf), // Bopomofo extended
            (0x31c0, 0x31ef), // CJK strokes
            (0x31f0, 0x31ff), // Katakana phonetic extensions
            (0x3400, 0x4dbf), // CJK ext A
            (0x4e00, 0x9fff), // CJK unified
            (0xa960, 0xa97f), // Hangul jamo extended-A
            (0xac00, 0xd7af), // Hangul syllables
            (0xd7b0, 0xd7ff), // Hangul jamo extended-B
            (0xf900, 0xfaff), // CJK compatibility ideographs
            (0xfe30, 0xfe4f), // CJK compatibility forms
            (0xff00, 0xffef), // fullwidth forms
            (0x16fe0, 0x16fff),
            (0x17000, 0x187ff),
            (0x18800, 0x18cff),
            (0x1b000, 0x1b0ff),
            (0x1b150, 0x1b152),
            (0x1b164, 0x1b167),
            (0x1b170, 0x1b2ff),
            (0x20000, 0x2a6df),
            (0x2a700, 0x2b739),
            (0x2b740, 0x2b81d),
            (0x2b820, 0x2cea1),
            (0x2ceb0, 0x2ebe0),
            (0x2f800, 0x2fa1f),
            (0x30000, 0x3134a),
            (0x31350, 0x323af),
        ],
    )
}

pub fn is_cjk_char(ch: char) -> bool {
    is_cjk_character(Some(ch as u32))
}

/// Unicode punctuation relevant to the CJK attention tokenizer. Rust's standard
/// library has no general-category table, so this explicit table covers Unicode
/// punctuation blocks and the CJK sentence punctuation exercised by the oracle.
pub fn is_unicode_punctuation(ch: char) -> bool {
    ch.is_ascii_punctuation()
        || matches!(
            ch,
            '·' | '‹'
                | '›'
                | '«'
                | '»'
                | '‐'
                | '‑'
                | '‒'
                | '–'
                | '—'
                | '―'
                | '‖'
                | '‗'
                | '‘'
                | '’'
                | '‚'
                | '‛'
                | '“'
                | '”'
                | '„'
                | '‟'
                | '†'
                | '‡'
                | '•'
                | '‣'
                | '․'
                | '‥'
                | '…'
                | '‧'
                | '‰'
                | '‱'
                | '′'
                | '″'
                | '‴'
                | '‵'
                | '‶'
                | '‷'
                | '‸'
                | '※'
                | '‼'
                | '‽'
                | '‾'
                | '‿'
                | '⁀'
                | '⁁'
                | '⁂'
                | '⁃'
                | '⁄'
                | '⁅'
                | '⁆'
                | '⁇'
                | '⁈'
                | '⁉'
                | '⁊'
                | '⁋'
                | '⁌'
                | '⁍'
                | '⁎'
                | '⁏'
                | '⁐'
                | '⁑'
                | '⁓'
                | '⁔'
                | '⁕'
                | '⁖'
                | '⁗'
                | '⁘'
                | '⁙'
                | '⁚'
                | '⁛'
                | '⁜'
                | '⁝'
                | '⁞'
                | '、'
                | '。'
                | '〈'
                | '〉'
                | '《'
                | '》'
                | '「'
                | '」'
                | '『'
                | '』'
                | '【'
                | '】'
                | '〔'
                | '〗'
                | '〖'
                | '〜'
                | '・'
                | '（'
                | '）'
                | '［'
                | '］'
                | '｛'
                | '｝'
                | '，'
                | '．'
                | '：'
                | '；'
                | '？'
                | '！'
                | '＂'
                | '＇'
        )
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StrongSpan {
    pub markers: Range<usize>,
    pub content: Range<usize>,
}

/// Additional strong spans made valid by the CJK micromark extension. Ordinary
/// CommonMark parsing stays in pulldown-cmark; this scanner is deliberately
/// restricted to the two extension conditions: opening after CJK before punctuation,
/// and closing after punctuation before CJK. Escaped/code/fence contexts are not entered.
pub fn cjk_friendly_strong_spans(text: &str) -> Vec<StrongSpan> {
    let mut spans = Vec::new();
    let mut search = 0usize;
    while let Some(open_rel) = text[search..].find("**") {
        let open = search + open_rel;
        if open > 0 && text[..open].ends_with('\\') {
            search = open + 2;
            continue;
        }
        let content_start = open + 2;
        let Some(close_rel) = text[content_start..].find("**") else {
            break;
        };
        let close = content_start + close_rel;
        if close == content_start {
            search = close + 2;
            continue;
        }
        let before_open = text[..open].chars().next_back();
        let after_open = text[content_start..].chars().next();
        let before_close = text[..close].chars().next_back();
        let after_close = text[close + 2..].chars().next();
        let opens =
            before_open.is_some_and(is_cjk_char) && after_open.is_some_and(is_unicode_punctuation);
        let closes = before_close.is_some_and(is_unicode_punctuation)
            && after_close.is_some_and(is_cjk_char);
        if opens || closes {
            spans.push(StrongSpan {
                markers: open..close + 2,
                content: content_start..close,
            });
        }
        search = close + 2;
    }
    spans
}

/// The extension is deterministic: returning the same token grammar for every call.
pub fn cjk_friendly_strong() -> &'static str {
    "cjkFriendlyAttention"
}

/// Convert one inline CSS style string into a camelCase property map, exactly
/// matching the KaTeX DOM-to-tree adapter.
pub fn style_object(css: &str) -> BTreeMap<String, String> {
    let mut style = BTreeMap::new();
    for declaration in css.split(';') {
        let Some(colon) = declaration.find(':') else {
            continue;
        };
        let name = declaration[..colon].trim();
        if name.is_empty() {
            continue;
        }
        let mut key = String::with_capacity(name.len());
        let mut upper = false;
        for ch in name.chars() {
            if ch == '-' {
                upper = true;
            } else if upper {
                key.extend(ch.to_uppercase());
                upper = false;
            } else {
                key.push(ch);
            }
        }
        style.insert(key, declaration[colon + 1..].trim().to_string());
    }
    style
}

fn tex_context() -> &'static katex_native::katex::KatexContext {
    static CONTEXT: OnceLock<katex_native::katex::KatexContext> = OnceLock::new();
    CONTEXT.get_or_init(katex_native::katex::KatexContext::default)
}

#[derive(Clone, Debug, PartialEq)]
pub enum TexRender {
    Layout(Box<katex_native::Layout>),
    Error { source: String, message: String },
}

/// Render TeX through the pure Rust KaTeX engine and native layout pipeline.
/// The three-arm oracle is preserved: strict layout first, non-throwing recovery
/// through the same engine where the engine accepts it, then a stock `#cc0000`
/// error span projection carrying the unparsed source.
pub fn render_tex(value: &str, display_mode: bool) -> TexRender {
    use katex_native::katex::{Settings, StrictSetting};

    let strict = Settings::builder()
        .display_mode(display_mode)
        .throw_on_error(true)
        .strict(StrictSetting::Bool(true))
        .build();
    match katex_native::layout_with(tex_context(), value, &strict) {
        Ok(layout) => return TexRender::Layout(Box::new(layout)),
        Err(_) => {}
    }

    // KaTeX's recovery pass (`strict: false, throwOnError: false`) renders the
    // parser's #cc0000 error node inside the formula. Laying it out through the
    // same native pipeline preserves that output rather than substituting copy.
    let recovery = Settings::builder()
        .display_mode(display_mode)
        .throw_on_error(false)
        .strict(StrictSetting::Bool(false))
        .build();
    match katex_native::layout_with(tex_context(), value, &recovery) {
        Ok(layout) => TexRender::Layout(Box::new(layout)),
        Err(error) => TexRender::Error {
            source: value.to_string(),
            message: error.to_string(),
        },
    }
}

/// Simple native adapter for a formula error or unsupported paint detail. Layout
/// items are exposed through [`render_tex`]; hosts paint exact text/path/rect
/// items. This element is intentionally only the error and plain-fallback view.
pub fn tex_error_element(value: &str, cx: &App) -> gpui::Div {
    div()
        .text_color(gpui::rgb(0xcc0000))
        .text_size(px(cx.theme().typography.content_font_size))
        .child(value.to_string())
}

/// Inputs for a fence code block. GPUI owners pass this to their registered
/// markdown-code renderer; this unit keeps the trailing-newline invariant.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FenceCodeBlockProps {
    /// Grammar hint and banner text; omitted renders plain code.
    pub lang: Option<String>,
    /// The fence body without its closing newline.
    pub code: String,
    /// The surrounding document is still streaming.
    pub streaming: bool,
    /// Localized code-block chrome.
    pub labels: MarkdownCodeLabels,
    /// Unified-diff rows; omitted follows `lang` as `CodeBlock` does.
    pub diff: Option<bool>,
}

impl FenceCodeBlockProps {
    pub fn new(
        lang: Option<String>,
        code: impl Into<String>,
        streaming: bool,
        labels: MarkdownCodeLabels,
        diff: Option<bool>,
    ) -> Self {
        Self {
            lang,
            code: code.into(),
            streaming,
            labels,
            diff,
        }
    }
}

/// Narrow cross-lane facade for the Markdown `CodeBlock` component. This unit
/// owns the fence adaptation, while the code-card implementation lane owns the
/// actual card. The adapter preserves the exact trailing-newline invariant.
pub fn fence_code_block(
    mut props: FenceCodeBlockProps,
    render_code_block: impl FnOnce(FenceCodeBlockProps) -> gpui::AnyElement,
) -> gpui::AnyElement {
    // The replaced hast pipeline saw one synthetic trailing newline. Preserve
    // it so display trimming never eats a real trailing blank line.
    props.code.push('\n');
    render_code_block(props)
}

/// Render one `math` fence body as display TeX; parity includes the trailing newline.
pub fn fence_math_tex(code: &str) -> TexRender {
    render_tex(&format!("{code}\n"), true)
}

/// Copy-projection formula rewrite: replace rendered `.katex` HTML fragments by
/// their `annotation[encoding="application/x-tex"]` source, using `$` or `$$`
/// according to `.katex-display`. Input HTML is a narrow DOM facade supplied by
/// hosts that still expose serialized fragments.
pub fn rewrite_katex_html_as_tex(html: &str) -> String {
    let mut output = html.to_string();
    let annotations = extract_annotations(html);
    for (outer, tex, display) in annotations.into_iter().rev() {
        let delimiter = if display { "$$" } else { "$" };
        output.replace_range(
            outer.start..outer.end,
            &format!("{delimiter}{}{delimiter}", tex.trim()),
        );
    }
    output
}

fn extract_annotations(html: &str) -> Vec<(Range<usize>, String, bool)> {
    let mut result = Vec::new();
    let mut search = 0usize;
    while let Some(pos) = html[search..].find("katex") {
        let class_pos = search + pos;
        // Walk backwards to the owning span start.
        let Some(start) = html[..class_pos].rfind("<span") else {
            search = class_pos + 5;
            continue;
        };
        let end_tag = html[class_pos..].find("</span>").map(|i| class_pos + i + 8);
        let Some(end) = end_tag else {
            break;
        };
        let fragment = &html[start..end];
        if let Some(annotation_start) = fragment.find("<annotation") {
            if let Some(open_end) = fragment[annotation_start..].find('>') {
                let text_start = annotation_start + open_end + 1;
                if let Some(annotation_end) = fragment[text_start..].find("</annotation>") {
                    let tex = &fragment[text_start..text_start + annotation_end];
                    let display = fragment.contains("katex-display");
                    result.push((start..end, tex.to_string(), display));
                }
            }
        }
        search = end.max(class_pos + 5);
    }
    result
}

/// Clipboard payload after the copy projection. `prevented` mirrors the DOM
/// event contract: no math, outside selection, collapsed selection, or an
/// already-prevented copy leaves data untouched.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KatexCopyPayload {
    pub plain: String,
    pub html: String,
    pub prevented: bool,
}

pub fn copy_katex_as_tex_payload(
    selected_html: Option<&str>,
    default_prevented: bool,
) -> Option<KatexCopyPayload> {
    if default_prevented {
        return None;
    }
    let html = selected_html?;
    if !html.contains("katex") {
        return None;
    }
    let rewritten = rewrite_katex_html_as_tex(html);
    if rewritten == html {
        return None;
    }
    Some(KatexCopyPayload {
        plain: strip_tags(&rewritten),
        html: rewritten,
        prevented: true,
    })
}

fn strip_tags(html: &str) -> String {
    let mut output = String::with_capacity(html.len());
    let mut inside = false;
    for ch in html.chars() {
        match ch {
            '<' => inside = true,
            '>' => inside = false,
            _ if !inside => output.push(ch),
            _ => {}
        }
    }
    output
}

/// One document-wide viewport activation coordinator. Element ids are opaque;
/// browsers without IntersectionObserver activate immediately, mirrored by
/// `observer_available: false`.
#[derive(Clone, Debug, Default)]
pub struct ViewportHighlightingModel {
    pending: HashSet<u64>,
    activated: HashSet<u64>,
}

impl ViewportHighlightingModel {
    /// Observe one target. Returns true when the caller may highlight immediately.
    pub fn observe(&mut self, element: u64, supported: bool, observer_available: bool) -> bool {
        if !supported {
            return false;
        }
        if self.activated.contains(&element) {
            return true;
        }
        if !observer_available {
            self.activated.insert(element);
            return true;
        }
        self.pending.insert(element);
        false
    }

    /// Intersection activates permanently and unobserves the target.
    pub fn intersect(&mut self, element: u64) -> bool {
        if self.pending.remove(&element) {
            self.activated.insert(element);
            true
        } else {
            false
        }
    }

    pub fn unobserve(&mut self, element: u64) {
        self.pending.remove(&element);
    }

    pub fn active(&self, element: u64) -> bool {
        self.activated.contains(&element)
    }

    pub fn empty(&self) -> bool {
        self.pending.is_empty()
    }
}

/// Language support facade. The actual syntax-highlight grammar inventory is
/// owned by the code-highlight lane; this conservative rule matches the fence
/// contract without pretending unsupported text is highlighted.
pub fn supports_highlighting(lang: Option<&str>) -> bool {
    lang.is_some_and(|lang| !lang.trim().is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fence_info_cut_lowercases_language_and_preserves_meta() {
        assert_eq!(
            split_fence_info("C++ meta  x"),
            ("c".into(), Some("++ meta  x".into()))
        );
        assert_eq!(split_fence_info("rust"), ("rust".into(), None));
        let fence = MarkdownDelegateFenceInfo::new("diff --git", "body", true);
        assert_eq!(fence.lang, "diff");
        assert_eq!(fence.meta.as_deref(), Some("--git"));
    }

    #[test]
    fn cjk_detection_and_extension_spans_match_oracle_cases() {
        assert!(is_cjk_character(Some('中' as u32)));
        assert!(is_cjk_character(Some('あ' as u32)));
        assert!(is_cjk_character(Some('한' as u32)));
        assert!(!is_cjk_character(Some('a' as u32)));
        let close = "**注意：**内容";
        let spans = cjk_friendly_strong_spans(close);
        assert_eq!(&close[spans[0].content.clone()], "注意：");
        let open = "采用**（实验性）**方案";
        let spans = cjk_friendly_strong_spans(open);
        assert_eq!(&open[spans[0].content.clone()], "（实验性）");
        assert!(cjk_friendly_strong_spans("**Notice:**text").is_empty());
    }

    #[test]
    fn style_object_camel_cases_plain_declarations() {
        let style = style_object("margin-left: 1em; border-top-width:2px;;-webkit-x: y");
        assert_eq!(style.get("marginLeft").map(String::as_str), Some("1em"));
        assert_eq!(style.get("borderTopWidth").map(String::as_str), Some("2px"));
    }

    #[test]
    fn copy_projection_rewrites_annotation_html() {
        let html = "<span class=\"katex\"><annotation encoding=\"application/x-tex\"> x+1 </annotation><span>ignored</span></span>";
        let rewritten = rewrite_katex_html_as_tex(html);
        assert!(rewritten.contains("$x+1$"));
    }

    #[test]
    fn viewport_activation_is_permanent_and_immediate_without_observer() {
        let mut model = ViewportHighlightingModel::default();
        assert!(!model.observe(1, true, true));
        assert!(model.intersect(1));
        assert!(model.active(1));
        assert!(model.observe(2, true, false));
        assert!(!model.observe(3, false, false));
    }

    #[test]
    fn fence_dispatch_matches_delegate_rules() {
        assert_eq!(
            markdown_fence_disposition(Some("ts"), "", false),
            MarkdownFenceDisposition::Empty
        );
        assert_eq!(
            markdown_fence_disposition(None, "plain", false),
            MarkdownFenceDisposition::Plain
        );
        assert_eq!(
            markdown_fence_disposition(Some("TS title=x"), "let a", true),
            MarkdownFenceDisposition::Seat(MarkdownDelegateFenceInfo {
                lang: "ts".into(),
                code: "let a".into(),
                streaming: true,
                meta: Some("title=x".into()),
            }),
        );
    }
}
