use std::num::NonZeroUsize;

#[derive(Debug, PartialEq, Eq)]
pub struct ScrollbackPage {
    pub text: String,
    pub total_lines: usize,
    pub line_begin: usize,
    pub line_end: usize,
    pub truncated: bool,
}

/// Bounded scrollback for already-decoded, sanitized terminal output.
pub struct Scrollback {
    text: String,
    max_bytes: usize,
    max_lines: NonZeroUsize,
    max_read_bytes: usize,
    truncated: bool,
}

impl Scrollback {
    pub fn new(max_bytes: usize, max_lines: NonZeroUsize, max_read_bytes: usize) -> Self {
        Self {
            text: String::new(),
            max_bytes,
            max_lines,
            max_read_bytes,
            truncated: false,
        }
    }

    pub fn push(&mut self, chunk: &str) {
        let chunk_start = utf8_tail_start(chunk, self.max_bytes);
        let chunk = &chunk[chunk_start..];
        let remove = utf8_tail_start(
            &self.text,
            if chunk_start == 0 {
                self.max_bytes - chunk.len()
            } else {
                0
            },
        );
        self.truncated |= remove != 0 || chunk_start != 0;
        self.text.drain(..remove);
        self.text.push_str(chunk);
        if let Some((index, _)) = self.text.rmatch_indices('\n').nth(self.max_lines.get() - 1) {
            self.text.drain(..=index);
            self.truncated = true;
        }
    }

    pub fn read(&self, offset: usize, count: NonZeroUsize) -> ScrollbackPage {
        let total_lines = line_count(&self.text);
        let mut page = ScrollbackPage {
            text: String::new(),
            total_lines,
            line_begin: offset,
            line_end: offset,
            truncated: self.truncated,
        };
        if offset >= total_lines {
            return page;
        }
        let end = if offset == 0 {
            self.text.len()
        } else {
            self.text
                .rmatch_indices('\n')
                .nth(offset - 1)
                .map(|(index, _)| index)
                .unwrap()
        };
        let before_end = &self.text[..end];
        let start = before_end
            .rmatch_indices('\n')
            .nth(count.get() - 1)
            .map_or(0, |(index, _)| index + 1);
        let requested = &before_end[start..];
        let clipped = utf8_tail_start(requested, self.max_read_bytes);
        page.text = requested[clipped..].to_owned();
        page.line_end += line_count(&page.text);
        page.truncated |= clipped != 0;
        page
    }
}

fn line_count(text: &str) -> usize {
    if text.is_empty() {
        0
    } else {
        text.bytes().filter(|byte| *byte == b'\n').count() + 1
    }
}

fn utf8_tail_start(text: &str, max_bytes: usize) -> usize {
    let mut start = text.len().saturating_sub(max_bytes);
    while !text.is_char_boundary(start) {
        start += 1;
    }
    start
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_from_newest_and_preserves_utf8_when_evicting() {
        let count = NonZeroUsize::new(3).unwrap();
        let mut scrollback = Scrollback::new(20, count, 6);
        scrollback.push("old\nfirst\n");
        scrollback.push("🦀🦀\nlast");
        assert_eq!(
            scrollback.read(1, count),
            ScrollbackPage {
                text: "🦀".into(),
                total_lines: 3,
                line_begin: 1,
                line_end: 2,
                truncated: true,
            }
        );
        assert_eq!(scrollback.read(0, NonZeroUsize::MIN).text, "last");
        assert_eq!(scrollback.read(2, NonZeroUsize::MIN).text, "first");
        assert_eq!(scrollback.read(3, count).line_end, 3);
        scrollback.push("🦀".repeat(30).as_str());
        assert_eq!(scrollback.read(0, count).text, "🦀");
    }
}
