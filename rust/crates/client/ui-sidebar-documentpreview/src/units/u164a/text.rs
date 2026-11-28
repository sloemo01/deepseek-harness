//! Plain-text page arithmetic shared by renderers and navigation.

use std::collections::BTreeMap;

use dsh_prelude::serde::{Deserialize, Serialize};

use crate::units::u164a::store::TextPage;

/// One loaded text window retaining source-line position.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(crate = "dsh_prelude::serde")]
pub struct DocumentTextPage {
    pub offset: u32,
    pub text: String,
    pub lines: u32,
}

/// Split a loaded page into source lines. A zero-line page is past EOF; a
/// trailing newline contributes the empty final line counted by the Host.
pub fn lines_of(page: &TextPage) -> Vec<&str> {
    if page.lines == 0 {
        Vec::new()
    } else {
        page.text.split('\n').collect()
    }
}

/// Order a stored page table by source position.
pub fn loaded_pages(pages: &BTreeMap<u32, TextPage>) -> Vec<DocumentTextPage> {
    pages
        .iter()
        .map(|(&offset, page)| DocumentTextPage {
            offset,
            text: page.text.clone(),
            lines: page.lines,
        })
        .collect()
}

/// Find the end of the loaded source prefix.
pub fn last_line_loaded(pages: &[DocumentTextPage]) -> u32 {
    pages
        .last()
        .map_or(0, |last| last.offset + last.lines.saturating_sub(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn held(text: &str, lines: u32) -> TextPage {
        TextPage {
            text: text.into(),
            lines,
        }
    }

    #[test]
    fn splitting_preserves_empty_and_trailing_lines() {
        assert_eq!(lines_of(&held("a\n", 2)), ["a", ""]);
        assert_eq!(lines_of(&held("", 1)), [""]);
        assert!(lines_of(&held("", 0)).is_empty());
    }

    #[test]
    fn pages_are_ordered_and_reach_the_host_counted_last_line() {
        let mut table = BTreeMap::new();
        table.insert(4, held("d\ne", 2));
        table.insert(1, held("a\nb\nc", 3));
        let pages = loaded_pages(&table);
        assert_eq!(pages[0].offset, 1);
        assert_eq!(pages[1].offset, 4);
        assert_eq!(last_line_loaded(&pages), 5);
    }
}
