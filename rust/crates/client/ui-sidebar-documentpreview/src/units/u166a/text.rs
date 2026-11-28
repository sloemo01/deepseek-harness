//! Plain/code source-line helpers independent of DOM scrolling adapters.

use crate::units::u164a::store::TextPage;

/// Loaded source page with its 1-based start position.
#[derive(Clone, Debug, PartialEq)]
pub struct LoadedPage {
    pub offset: usize,
    pub text: String,
    pub lines: usize,
}

/// Split one loaded page, preserving one empty line but excluding a zero-line page.
pub fn lines_of_page(page: &TextPage) -> Vec<&str> {
    if page.lines == 0 {
        Vec::new()
    } else {
        page.text.split('\n').collect()
    }
}

/// Order stored pages by source position.
pub fn loaded_pages<'a>(pages: impl IntoIterator<Item = (usize, &'a TextPage)>) -> Vec<LoadedPage> {
    let mut loaded: Vec<LoadedPage> = pages
        .into_iter()
        .map(|(offset, page)| LoadedPage {
            offset,
            text: page.text.clone(),
            lines: page.lines as usize,
        })
        .collect();
    loaded.sort_by_key(|page| page.offset);
    loaded
}

/// The end of the loaded source prefix, or zero for no pages.
pub fn last_line_loaded(pages: &[LoadedPage]) -> usize {
    pages
        .last()
        .map_or(0, |page| page.offset + page.lines.saturating_sub(1))
}

/// Pure scroll target decision shared by the plain body and highlighted code viewport.
/// A missing line leaves the scroll unchanged.
pub fn scroll_target_for_line(row_top: f32) -> f32 {
    row_top.max(0.0)
}

/// The band geometry created by `markLine`. Its width is the scrollport's full
/// scroll width because the mark is deliberately a scrollport child.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextLineMark {
    pub line: usize,
    pub top: f32,
    pub height: f32,
    pub width: f32,
}

pub fn mark_line_geometry(
    row_top: f32,
    row_height: f32,
    scroll_width: f32,
    line: usize,
) -> TextLineMark {
    TextLineMark {
        line,
        top: row_top.max(0.0),
        height: row_height.max(0.0),
        width: scroll_width.max(0.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(text: &str, lines: usize) -> TextPage {
        TextPage {
            text: text.into(),
            lines: lines as u32,
        }
    }

    #[test]
    fn line_helpers_preserve_empty_and_order_pages() {
        let zero = page("ignored", 0);
        assert!(lines_of_page(&zero).is_empty());
        let one = page("", 1);
        assert_eq!(lines_of_page(&one), vec![""]);
        let two = page("a\n", 2);
        assert_eq!(lines_of_page(&two), vec!["a", ""]);
        let loaded = loaded_pages([(4, &two), (1, &one)]);
        assert_eq!(
            loaded.iter().map(|page| page.offset).collect::<Vec<_>>(),
            vec![1, 4]
        );
        assert_eq!(last_line_loaded(&loaded), 5);
    }

    #[test]
    fn mark_uses_scrollport_width_and_clamps_negative_measurements() {
        assert_eq!(
            mark_line_geometry(10.0, 20.0, 300.0, 7),
            TextLineMark {
                line: 7,
                top: 10.0,
                height: 20.0,
                width: 300.0
            }
        );
        assert_eq!(scroll_target_for_line(-4.0), 0.0);
    }
}
