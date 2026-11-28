//! Migration unit `u133c` for `packages/client/ui-primitives`.
//!
//! The direct Markdown→GPUI renderer replacing the react-markdown /
//! remark-rehype pipeline: exact URL safety decisions, file links, image
//! vocabularies, footnotes, tables, lists, fences, and raw-HTML policy of
//! `markdown/render.tsx`, over a pulldown-cmark tree preserving everything
//! the renderer must decide itself.
//!
//! Cross-lane facades (documented at their declarations):
//! - [`render::MarkdownDelegate`] stands in for `MarkdownDelegate.tsx` (u131c).
//! - [`render::TexRenderer`] stands in for `katex.tsx` (u131c).
//! - [`fence::fence_code_block`] is the built-in default for `FenceBlocks.tsx`
//!   (u131c) when the owner seats no `render_code` delegate.

pub mod fence;
pub mod render;
pub mod tree;
pub mod uri;

pub use fence::{COPY_FEEDBACK_MS, fence_code_block, fence_math_block};
pub use render::{
    FenceRequest, FileMention, InlineImage, InlineMarkdown, LinkSpan, MarkdownCodeLabels,
    MarkdownDelegate, MarkdownLabels, MarkdownRenderContext, TexRenderer, image_load_key,
    inline_markdown, markdown_block, reference_suffix, render_blocks, render_document,
    render_footnote_section, styled_inline,
};
pub use tree::{
    MdAlign, MdKind, MdNode, collect_footnote_definitions, is_flow_renderable, parse_markdown,
};
pub use uri::{
    DESKTOP_MEDIA_ROUTES, fresh_image_url, image_source, inline_code_http_url, normalize_uri,
    remote_image_url, sanitize_url, vocabulary_image_url,
};
