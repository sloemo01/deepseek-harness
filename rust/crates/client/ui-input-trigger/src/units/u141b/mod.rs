//! Input-trigger detection and generation-scoped candidate groups.

use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trigger {
    Slash,
    At,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Guard {
    Plain,
    Claimed,
    Frozen,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    pub trigger: Trigger,
    pub query: String,
    pub quoted: bool,
    pub leading: bool,
    pub span: Range<usize>,
    pub draft_revision: u64,
}

fn whitespace(ch: char) -> bool {
    matches!(ch, '\u{9}'..='\u{d}' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'..='\u{200a}'
        | '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' | '\u{3000}' | '\u{feff}')
}

pub fn detect(draft: &str, caret: usize, guard: Guard, draft_revision: u64) -> Option<Hit> {
    if guard == Guard::Frozen {
        return None;
    }
    let before = draft.get(..caret)?;
    let leading = draft.len() - draft.trim_start_matches(whitespace).len();
    let hit = |trigger, start, query: &str, quoted| Hit {
        trigger,
        query: query.into(),
        quoted,
        leading: start == leading,
        span: start..caret,
        draft_revision,
    };
    if let Some(quote) = before.rfind('"')
        && let Some(start) = quote.checked_sub(1)
        && before.as_bytes()[start] == b'@'
        && before[..start].chars().next_back().is_none_or(whitespace)
    {
        return Some(hit(Trigger::At, start, &before[quote + 1..], true));
    }
    let tail = before
        .rsplit_once(whitespace)
        .map_or(before, |(_, tail)| tail);
    let tail_start = caret - tail.len();
    if let Some(query) = tail.strip_prefix('@') {
        return Some(hit(Trigger::At, tail_start, query, false));
    }
    if guard == Guard::Claimed {
        return None;
    }
    for (index, _) in tail.rmatch_indices('/') {
        let start = tail_start + index;
        let mut prefix = before[..start].chars().rev();
        if let Some(previous) = prefix.next() {
            if previous == '_' || previous == '/' || previous.is_alphanumeric() {
                continue;
            }
            if previous == ':' && prefix.next().is_some_and(|ch| !whitespace(ch)) {
                continue;
            }
        }
        return Some(hit(Trigger::Slash, start, &before[start + 1..], false));
    }
    None
}

pub struct SourceSpec {
    pub name: String,
    pub show_title: bool,
}

pub struct Group<C> {
    pub source: SourceSpec,
    pub ready: bool,
    pub items: Vec<C>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Position {
    pub source: String,
    pub index: usize,
}

pub struct Menu<C> {
    generation: u64,
    hit: Option<Hit>,
    groups: Vec<Group<C>>,
    highlight: Option<Position>,
}

impl<C> Default for Menu<C> {
    fn default() -> Self {
        Self {
            generation: 0,
            hit: None,
            groups: vec![],
            highlight: None,
        }
    }
}

impl<C> Menu<C> {
    pub fn generation(&self) -> u64 {
        self.generation
    }
    pub fn hit(&self) -> Option<&Hit> {
        self.hit.as_ref()
    }
    pub fn groups(&self) -> &[Group<C>] {
        &self.groups
    }
    pub fn highlight(&self) -> Option<&Position> {
        self.highlight.as_ref()
    }

    pub fn open(&mut self, hit: Hit, sources: impl IntoIterator<Item = SourceSpec>) -> u64 {
        self.groups = sources
            .into_iter()
            .map(|source| Group {
                source,
                ready: false,
                items: vec![],
            })
            .collect();
        self.highlight = None;
        self.refine(hit)
    }

    pub fn refine(&mut self, hit: Hit) -> u64 {
        self.hit = Some(hit);
        self.generation += 1;
        for group in &mut self.groups {
            group.ready = false;
        }
        self.generation
    }

    pub fn close(&mut self) -> bool {
        let open = self.hit.take().is_some();
        self.groups.clear();
        self.highlight = None;
        open
    }

    pub fn settled(&mut self, generation: u64, source: &str, items: Vec<C>) -> bool {
        if generation != self.generation || self.hit.is_none() {
            return false;
        }
        let Some(group) = self
            .groups
            .iter_mut()
            .find(|group| group.source.name == source)
        else {
            return false;
        };
        group.items = items;
        group.ready = true;
        self.after_settlement();
        true
    }

    pub fn failed(&mut self, generation: u64, source: &str) -> bool {
        if generation != self.generation || self.hit.is_none() {
            return false;
        }
        let Some(index) = self
            .groups
            .iter()
            .position(|group| group.source.name == source)
        else {
            return false;
        };
        self.groups.remove(index);
        self.after_settlement();
        true
    }

    pub fn candidate(&self, source: &str, index: usize) -> Option<&C> {
        self.groups
            .iter()
            .find(|group| group.ready && group.source.name == source)?
            .items
            .get(index)
    }

    pub fn exact(
        &self,
        source: &str,
        name: &str,
        candidate_name: impl for<'a> Fn(&'a C) -> &'a str,
    ) -> Option<&C> {
        self.groups
            .iter()
            .find(|group| group.ready && group.source.name == source)?
            .items
            .iter()
            .find(|item| candidate_name(item) == name)
    }

    pub fn hover(&mut self, source: &str, index: usize) -> bool {
        if self.candidate(source, index).is_none() {
            return false;
        }
        self.set_highlight(Position {
            source: source.into(),
            index,
        })
    }

    pub fn navigate(&mut self, forward: bool) -> bool {
        let available: Vec<_> = self
            .groups
            .iter()
            .filter(|group| group.ready)
            .flat_map(|group| {
                (0..group.items.len()).map(|index| (group.source.name.as_str(), index))
            })
            .collect();
        if available.is_empty() {
            return false;
        }
        let current = self.highlight.as_ref().and_then(|current| {
            available
                .iter()
                .position(|&(name, index)| name == current.source && index == current.index)
        });
        let count = available.len();
        let next = match (current, forward) {
            (None, true) => 0,
            (None, false) => count - 1,
            (Some(index), true) => (index + 1) % count,
            (Some(index), false) => (index + count - 1) % count,
        };
        let (source, index) = available[next];
        self.set_highlight(Position {
            source: source.into(),
            index,
        })
    }

    fn set_highlight(&mut self, position: Position) -> bool {
        if self.highlight.as_ref() == Some(&position) {
            return false;
        }
        self.highlight = Some(position);
        true
    }

    fn after_settlement(&mut self) {
        if self
            .groups
            .iter()
            .all(|group| group.ready && group.items.is_empty())
        {
            self.close();
        } else if !self
            .highlight
            .as_ref()
            .is_some_and(|position| self.candidate(&position.source, position.index).is_some())
        {
            self.highlight = self
                .groups
                .iter()
                .find(|group| group.ready && !group.items.is_empty())
                .map(|group| Position {
                    source: group.source.name.clone(),
                    index: 0,
                });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trigger_guards_keep_urls_and_emails_inert_and_allow_quoted_at_mentions() {
        for text in ["https://site/a", "mail a@b.test", "prefix//command"] {
            assert_eq!(detect(text, text.len(), Guard::Plain, 0), None);
        }
        let text = "read @\"docs/design notes";
        let at = detect(text, text.len(), Guard::Claimed, 8).unwrap();
        assert_eq!(at.query, "docs/design notes");
        assert!(at.quoted && !at.leading);
        assert_eq!(at.draft_revision, 8);
        assert_eq!(detect(text, text.len(), Guard::Frozen, 0), None);
        let text = "你好 (/mode";
        assert_eq!(
            &text[detect(text, text.len(), Guard::Plain, 0).unwrap().span],
            "/mode"
        );
        assert_eq!(detect(text, text.len(), Guard::Claimed, 0), None);
    }

    #[test]
    fn refinement_shows_previous_rows_but_does_not_allow_stale_picks() {
        let mut menu = Menu::default();
        let source = || SourceSpec {
            name: "commands".into(),
            show_title: true,
        };
        let hit = |text: &str| detect(text, text.len(), Guard::Plain, 1).unwrap();
        let first = menu.open(hit("/"), [source()]);
        assert!(menu.settled(first, "commands", vec!["mode", "model"]));
        assert!(menu.navigate(false));
        assert_eq!(menu.highlight().unwrap().index, 1);
        let next = menu.refine(hit("/m"));
        assert_eq!(menu.groups()[0].items, ["mode", "model"]);
        assert_eq!(menu.candidate("commands", 0), None);
        assert!(!menu.settled(first, "commands", vec!["old"]));
        assert!(menu.settled(next, "commands", Vec::new()));
        assert!(menu.hit().is_none());
        assert!(!menu.settled(next, "commands", vec!["late"]));
    }
}
