//! Masked presentation for a recognized credential range.

pub const RULE: &str = "secret";
pub const SLOT: &str = "conversation.user.text.node";
pub const PRIORITY: i32 = 100;

#[derive(Clone, Copy)]
pub enum Format {
    Prefixed,
    AddressPassword,
    KeyBlock,
}

pub fn mask(raw: &str, format: Format) -> String {
    let mut output = String::with_capacity(raw.len());
    let (start, end) = match format {
        Format::Prefixed => (
            raw.char_indices().nth(8).map_or(raw.len(), |(i, _)| i),
            raw.len(),
        ),
        Format::AddressPassword => (0, raw.len()),
        Format::KeyBlock => {
            let start = raw.find('\n').map_or(0, |i| i + 1);
            let end = raw
                .rfind("\n-----END")
                .filter(|&i| i >= start.saturating_sub(1))
                .unwrap_or(raw.len())
                .max(start);
            (start, end)
        }
    };
    output.push_str(&raw[..start]);
    output.extend(raw[start..end].chars().map(|ch| match ch {
        '\r' | '\n' => ch,
        _ => '*',
    }));
    output.push_str(&raw[end..]);
    output
}

#[derive(Default)]
pub struct Reveal {
    revision: Option<u64>,
}

impl Reveal {
    pub fn is_revealed(&self, revision: u64, interactive: bool) -> bool {
        interactive && self.revision == Some(revision)
    }

    pub fn toggle(&mut self, revision: u64, interactive: bool) {
        if interactive {
            self.revision = (self.revision != Some(revision)).then_some(revision);
        }
    }

    pub fn display<'a>(
        &self,
        revision: u64,
        interactive: bool,
        raw: &'a str,
        masked: &'a str,
    ) -> &'a str {
        if self.is_revealed(revision, interactive) {
            raw
        } else {
            masked
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks_preserve_prefix_or_key_block_boundaries_and_line_breaks() {
        assert_eq!(mask("prefix00aaaa", Format::Prefixed), "prefix00****");
        assert_eq!(mask("a🐋\r\nb", Format::AddressPassword), "**\r\n*");
        assert_eq!(
            mask(
                "-----BEGIN EXAMPLE-----\r\nbody\r\n-----END EXAMPLE-----",
                Format::KeyBlock
            ),
            "-----BEGIN EXAMPLE-----\r\n****\r\n-----END EXAMPLE-----"
        );
        assert_eq!(mask("ABCDE", Format::KeyBlock), "*****");
    }

    #[test]
    fn reveal_is_scoped_to_interactive_rendering_and_the_current_value_revision() {
        let mut reveal = Reveal::default();
        assert_eq!(reveal.display(0, true, "value", "*****"), "*****");
        reveal.toggle(0, true);
        assert_eq!(reveal.display(0, true, "value", "*****"), "value");
        assert_eq!(reveal.display(0, false, "value", "*****"), "*****");
        assert_eq!(reveal.display(1, true, "other", "*****"), "*****");
    }
}
