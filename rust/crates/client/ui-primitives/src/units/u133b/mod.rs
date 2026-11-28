//! Migration unit `u133b`: product icon exports, markdown stylesheet geometry,
//! and the streaming syntax-highlighting contract.

pub mod highlight;
pub mod icons;
pub mod markdown_styles;

pub use highlight::{
    BOOT_GRAMMARS, BuiltinTokenizer, HighlightLine, HighlightSpan, HighlightStyle, LANG_ALIASES,
    LAZY_GRAMMARS, LangModuleDefault, NativeTokenizer, StreamingHighlightFrame,
    StreamingHighlightSession, TOKENIZE_MAX_LINE_LENGTH, ensure_grammar, grammar_for_hint,
    grammar_load_count, highlight_lines, highlight_to_html, line_spans, patch_go_grammar,
    patch_perl_grammar, subscribe_grammar_loaded, supports_highlighting,
};
pub use icons::{AppsAddIconProps, IconProps, SHIELD_OUTLINE_PATH, product_icon};
pub use markdown_styles::{MarkdownColors, SHIKI_DARK, SHIKI_LIGHT, ShikiPalette};
