//! Display text preparation for model reasoning.

/// Prepare complete or streaming reasoning for display.
///
/// Exact oracle semantics: text not starting with `<` is unchanged; a partial
/// `<signature>` opening renders empty while streaming; a complete signature
/// without its closing tag renders empty; after the closing tag CR/LF and CRLF
/// line breaks are skipped before the visible suffix.
pub fn reasoning_text(text: &str) -> String {
    if !text.starts_with('<') {
        return text.to_owned();
    }
    const OPENING: &str = "<signature>";
    if OPENING.starts_with(text) {
        return String::new();
    }
    if !text.starts_with(OPENING) {
        return text.to_owned();
    }
    const CLOSING: &str = "</signature>";
    let Some(end) = text.find(CLOSING) else {
        return String::new();
    };
    let mut start = end + CLOSING.len();
    while start < text.len() {
        let rest = &text[start..];
        if rest.starts_with('\n') {
            start += 1;
        } else if rest.starts_with("\r\n") {
            start += 2;
        } else {
            break;
        }
    }
    text[start..].to_owned()
}

/// Collect visible prose from one Assistant lifecycle.
pub fn assistant_text(blocks: &[crate::units::u115a::model::AssistantBlock]) -> String {
    blocks
        .iter()
        .filter_map(|block| match block {
            crate::units::u115a::model::AssistantBlock::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u115a::model::AssistantBlock;

    #[test]
    fn reasoning_text_matches_streaming_signature_rules() {
        assert_eq!(reasoning_text("hello"), "hello");
        assert_eq!(reasoning_text("<"), "");
        assert_eq!(reasoning_text("<signature"), "");
        assert_eq!(reasoning_text("<other>x"), "<other>x");
        assert_eq!(reasoning_text("<signature>partial"), "");
        assert_eq!(reasoning_text("<signature>x</signature>\n\nbody"), "body");
        assert_eq!(reasoning_text("<signature>x</signature>\r\nbody"), "body");
        assert_eq!(reasoning_text("<signature>x</signature>body"), "body");
    }

    #[test]
    fn assistant_text_concatenates_only_text_blocks() {
        let blocks = vec![
            AssistantBlock::reasoning("think"),
            AssistantBlock::text("a"),
            AssistantBlock::text("b"),
        ];
        assert_eq!(assistant_text(&blocks), "ab");
    }
}
