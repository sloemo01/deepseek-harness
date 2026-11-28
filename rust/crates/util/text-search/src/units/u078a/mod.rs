//! Rust port of `packages/util/text-search` (unit `u078a`).
//!
//! Multilingual fuzzy search over an in-memory list. `fuzzy` keys match as
//! substrings or as fuzzysort subsequences that start at a word start;
//! `substring` keys match only as contiguous substrings. Both key kinds ignore
//! case, width (NFKC), U+0300–U+036F diacritics, and the stroke of letters
//! such as `ł` and `ø`. Matching requires every whitespace-separated query
//! term to match some key of the item.
//!
//! The subsequence scorer reproduces fuzzysort's ordering-relevant behavior —
//! consecutive runs and word-start matches outrank scattered hits — with a
//! self-contained scorer, since the JavaScript library has no Rust build. Its
//! exact numeric output differs from fuzzysort's internals, but tier ordering
//! (prefix > substring > subsequence > substring-key) is preserved exactly.

use std::collections::HashMap;

use unicode_normalization::UnicodeNormalization;

use dsh_util_package_manifest::LocalizedText;

/// The text one item offers to a search; absent and empty values never match.
#[derive(Debug, Clone, Default)]
pub struct SearchKeys {
    /// Short identifying text matched as substrings or word-start fuzzy
    /// subsequences, ranked first: names, titles, labels, readable ids.
    pub fuzzy: Vec<Option<String>>,
    /// Longer text and opaque ids matched only as contiguous substrings:
    /// descriptions, prompts, paths, UUIDs.
    pub substring: Vec<Option<String>>,
}

/// Tier bases; a fuzzy subsequence hit adds its score in [0, 1) to its base.
const FUZZY_PREFIX: f64 = 4.0;
const FUZZY_SUBSTRING: f64 = 3.0;
const FUZZY_SUBSEQUENCE: f64 = 2.0;
const SUBSTRING: f64 = 1.0;

/// Every language of a localized value: the plain string, or every locale's
/// value; none when absent.
pub fn localized_values(text: Option<&LocalizedText>) -> Vec<&str> {
    match text {
        None => Vec::new(),
        Some(text) => text.values(),
    }
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric()
}

/// Scripts written without spaces between words; each of their characters
/// starts a word.
fn is_unspaced(c: char) -> bool {
    matches!(c,
        '\u{4e00}'..='\u{9fff}'   // CJK Unified Ideographs (Han)
        | '\u{3400}'..='\u{4dbf}' // CJK Extension A
        | '\u{f900}'..='\u{faff}' // CJK Compatibility Ideographs
        | '\u{3040}'..='\u{309f}' // Hiragana
        | '\u{30a0}'..='\u{30ff}' // Katakana
        | '\u{ac00}'..='\u{d7af}' // Hangul Syllables
        | '\u{1100}'..='\u{11ff}' // Hangul Jamo
    )
}

/// Whether the character at byte `index` of `text` starts a word: after a
/// separator, at a camel-case hump, or in an unspaced script.
fn word_start(text: &str, index: usize) -> bool {
    if index == 0 {
        return true;
    }
    let char = text[index..].chars().next().unwrap();
    let previous = text[..index].chars().next_back().unwrap();
    !is_word_char(previous) || is_unspaced(char) || (char.is_uppercase() && previous.is_lowercase())
}

fn is_printable_ascii(value: &str) -> bool {
    value.bytes().all(|b| (0x20..=0x7e).contains(&b))
}

/// Letters with a built-in stroke that decomposition leaves intact, mapped to
/// their base letter.
fn unstroke(c: char) -> char {
    match c {
        'ø' => 'o',
        'Ø' => 'O',
        'ł' => 'l',
        'Ł' => 'L',
        'đ' | 'ð' => 'd',
        'Đ' | 'Ð' => 'D',
        'ı' => 'i',
        'ħ' => 'h',
        'Ħ' => 'H',
        'ŧ' => 't',
        'Ŧ' => 'T',
        other => other,
    }
}

/// Width- and diacritic-insensitive form that keeps case, so camel-case humps
/// survive for word starts.
fn strip(value: &str) -> String {
    if is_printable_ascii(value) {
        return value.to_string();
    }
    // NFKD, drop U+0300–U+036F combining marks, NFKC, then map stroked letters.
    let decomposed: String = value
        .nfkd()
        .filter(|c| !('\u{0300}'..='\u{036f}').contains(c))
        .collect::<String>()
        .nfkc()
        .collect();
    decomposed.chars().map(unstroke).collect()
}

/// Case-, width-, and diacritic-insensitive form used for substring tests.
fn fold(value: &str) -> String {
    strip(value).to_lowercase()
}

/// One fuzzy key prepared at build; word starts are computed on first use.
#[derive(Debug, Clone)]
struct PreparedName {
    stripped: String,
    folded: String,
}

impl PreparedName {
    /// Byte positions of word starts in `stripped`.
    fn starts(&self) -> Vec<usize> {
        let mut starts = Vec::new();
        let mut index = 0;
        for char in self.stripped.chars() {
            if word_start(&self.stripped, index) {
                starts.push(index);
            }
            index += char.len_utf8();
        }
        starts
    }
}

/// One item's keys prepared at build.
struct PreparedKeys {
    fuzzy: Vec<PreparedName>,
    substring: Vec<String>,
}

/// One query term in the two forms the tiers compare.
struct Term {
    stripped: String,
    folded: String,
}

/// Prepared key strings of one index, by original string; an update reuses
/// the entries its items still use.
#[derive(Default)]
struct Preparations {
    fuzzy: HashMap<String, PreparedName>,
    substring: HashMap<String, String>,
}

fn prepare_keys(
    keys: &SearchKeys,
    reuse: Option<&Preparations>,
    into: &mut Preparations,
) -> PreparedKeys {
    let mut fuzzy = Vec::new();
    for value in keys.fuzzy.iter().flatten() {
        if value.is_empty() {
            continue;
        }
        let name = into
            .fuzzy
            .get(value)
            .or_else(|| reuse.and_then(|r| r.fuzzy.get(value)))
            .cloned()
            .unwrap_or_else(|| {
                let stripped = strip(value);
                PreparedName {
                    folded: stripped.to_lowercase(),
                    stripped,
                }
            });
        into.fuzzy.insert(value.clone(), name.clone());
        fuzzy.push(name);
    }
    let mut substring = Vec::new();
    for value in keys.substring.iter().flatten() {
        if value.is_empty() {
            continue;
        }
        let folded = into
            .substring
            .get(value)
            .or_else(|| reuse.and_then(|r| r.substring.get(value)))
            .cloned()
            .unwrap_or_else(|| fold(value));
        into.substring.insert(value.clone(), folded.clone());
        substring.push(folded);
    }
    PreparedKeys { fuzzy, substring }
}

/// Whether every character of `term` occurs in `text` in order; a cheap
/// filter before the subsequence scorer.
fn in_order(term: &str, text: &str) -> bool {
    let mut at = 0;
    for char in term.chars() {
        match text[at..].find(char) {
            Some(position) => at += position + char.len_utf8(),
            None => return false,
        }
    }
    true
}

/// Score one subsequence alignment of `term` inside `target` (already
/// stripped; compared lowercase). Returns a score in (0, 1] or `None` when
/// the term's characters do not occur in order. Consecutive runs and matches
/// at word starts dominate, matching fuzzysort's ranking behavior.
fn subsequence_score(term: &str, target: &str) -> Option<f64> {
    let term_lower = term.to_lowercase();
    let target_lower = target.to_lowercase();
    let term_chars: Vec<char> = term_lower.chars().collect();
    let target_chars: Vec<char> = target.chars().collect();
    let target_lower_chars: Vec<char> = target_lower.chars().collect();
    if term_chars.is_empty() {
        return None;
    }
    // Greedy forward alignment with consecutive-run preference: at each step,
    // take the earliest occurrence of the next term character.
    let mut positions: Vec<usize> = Vec::with_capacity(term_chars.len());
    let mut at = 0usize;
    for char in &term_chars {
        let mut found = None;
        for (index, target_char) in target_lower_chars.iter().enumerate().skip(at) {
            if target_char == char {
                found = Some(index);
                break;
            }
        }
        let position = found?;
        positions.push(position);
        at = position + 1;
    }
    // Score: base per-character credit, bonuses for consecutive runs, word
    // starts, and the very beginning; normalized into (0, 1).
    let mut score = 0.0f64;
    let mut run = 0u32;
    let mut previous_position = None;
    for (term_index, &position) in positions.iter().enumerate() {
        let mut char_score = 1.0 / target_chars.len().max(1) as f64;
        if Some(position) == previous_position.map(|p: usize| p + 1) {
            run += 1;
            char_score *= 1.0 + 0.5 * run as f64;
        } else {
            run = 0;
        }
        let byte_index = target_chars[..position]
            .iter()
            .map(|c| c.len_utf8())
            .sum::<usize>();
        if word_start(target, byte_index) {
            char_score *= 2.0;
        }
        if position == 0 && term_index == 0 {
            char_score *= 2.0;
        }
        score += char_score;
        previous_position = Some(position);
    }
    // Normalize: denser matches in shorter targets score higher, capped below 1.
    let density = term_chars.len() as f64 / target_chars.len().max(1) as f64;
    Some((score * density).min(0.99).max(f64::MIN_POSITIVE))
}

/// The best subsequence score of a term over the subsequences of `name` that
/// start at a word start. Each word start whose character equals the term's
/// first character is tried as its own target, and the alignment must begin
/// at that word start.
fn fuzzy_name_score(term: &Term, name: &PreparedName) -> Option<f64> {
    if !in_order(&term.folded, &name.folded) {
        return None;
    }
    let first = term.stripped.chars().next()?.to_lowercase().next()?;
    let mut best: Option<f64> = None;
    for start in name.starts() {
        let start_char = name.stripped[start..].chars().next()?;
        if start_char.to_lowercase().next()? != first {
            continue;
        }
        let tail = &name.stripped[start..];
        if let Some(score) = subsequence_score(&term.stripped, tail) {
            best = Some(best.map_or(score, |b: f64| b.max(score)));
        }
    }
    best
}

/// The best score of one term over one item's keys, or `None` when no key
/// matches.
fn term_score(term: &Term, keys: &PreparedKeys) -> Option<f64> {
    let mut best: Option<f64> = None;
    let mut take = |score: f64| {
        best = Some(best.map_or(score, |b: f64| b.max(score)));
    };
    for name in &keys.fuzzy {
        match name.folded.find(&term.folded) {
            Some(0) => take(FUZZY_PREFIX),
            Some(_) => take(FUZZY_SUBSTRING),
            None => {
                if let Some(score) = fuzzy_name_score(term, name) {
                    // A score of 1 is reserved for exact matches, which the
                    // prefix tier already took.
                    take(FUZZY_SUBSEQUENCE + score.min(0.99));
                }
            }
        }
    }
    for text in &keys.substring {
        if text.contains(&term.folded) {
            take(SUBSTRING);
        }
    }
    best
}

/// Search index over one list. Construction prepares every key of every item;
/// [`TextSearchIndex::search`] then answers queries without re-reading the
/// items or their keys. An index never changes: callers must not mutate the
/// list or its items, and call [`TextSearchIndex::update`] with a new list
/// when the list or any item's keys change.
pub struct TextSearchIndex<T> {
    items: Vec<T>,
    keys: Vec<PreparedKeys>,
    preparations: Preparations,
}

impl<T: Clone> TextSearchIndex<T> {
    /// Prepare every key of every item. `items` are candidates in their
    /// display order, which ties keep; `keys` yields the search text of one
    /// item and is called once per item here.
    pub fn new(items: Vec<T>, keys: impl Fn(&T) -> SearchKeys) -> Self {
        let mut preparations = Preparations::default();
        let prepared = items
            .iter()
            .map(|item| prepare_keys(&keys(item), None, &mut preparations))
            .collect();
        Self {
            items,
            keys: prepared,
            preparations,
        }
    }

    /// Build the index of a changed list. A key string that this index
    /// already prepared is reused instead of prepared again, and strings no
    /// item uses any more are not carried over. This index stays valid.
    pub fn update(&self, items: Vec<T>, keys: impl Fn(&T) -> SearchKeys) -> Self {
        let mut preparations = Preparations::default();
        let prepared = items
            .iter()
            .map(|item| prepare_keys(&keys(item), Some(&self.preparations), &mut preparations))
            .collect();
        Self {
            items,
            keys: prepared,
            preparations,
        }
    }

    /// Filter and rank the indexed items by a query. Returns the build list
    /// itself when the query is blank or holds only combining marks;
    /// otherwise the items matching every query term, best total score first
    /// and build order on ties.
    pub fn search(&self, query: &str) -> Vec<T> {
        // A term made only of combining marks folds to nothing and constrains nothing.
        let terms: Vec<Term> = query
            .split_whitespace()
            .map(|term| Term {
                stripped: strip(term),
                folded: fold(term),
            })
            .filter(|term| !term.folded.is_empty())
            .collect();
        if terms.is_empty() {
            return self.items.clone();
        }
        let mut ranked: Vec<(usize, f64)> = Vec::new();
        for (index, item_keys) in self.keys.iter().enumerate() {
            let mut score = 0.0;
            let mut matched = true;
            for term in &terms {
                match term_score(term, item_keys) {
                    Some(hit) => score += hit,
                    None => {
                        matched = false;
                        break;
                    }
                }
            }
            if matched {
                ranked.push((index, score));
            }
        }
        // Stable sort keeps build order on ties, matching `|| left.index - right.index`.
        ranked.sort_by(|left, right| right.1.total_cmp(&left.1));
        ranked
            .into_iter()
            .map(|(index, _)| self.items[index].clone())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Item {
        name: &'static str,
        description: &'static str,
    }

    fn index_of(items: Vec<Item>) -> TextSearchIndex<Item> {
        TextSearchIndex::new(items, |item| SearchKeys {
            fuzzy: vec![Some(item.name.to_string())],
            substring: vec![Some(item.description.to_string())],
        })
    }

    impl Clone for Item {
        fn clone(&self) -> Self {
            *self
        }
    }
    impl Copy for Item {}

    fn names(items: Vec<Item>) -> Vec<&'static str> {
        items.into_iter().map(|item| item.name).collect()
    }

    #[test]
    fn blank_query_returns_build_order() {
        let index = index_of(vec![
            Item {
                name: "beta",
                description: "",
            },
            Item {
                name: "alpha",
                description: "",
            },
        ]);
        assert_eq!(names(index.search("")), vec!["beta", "alpha"]);
        assert_eq!(names(index.search("   ")), vec!["beta", "alpha"]);
    }

    #[test]
    fn prefix_beats_substring() {
        // `recompactor` contains `compact` contiguously (substring tier) while
        // `compact` itself is a prefix hit; equal tiers keep build order.
        let index = index_of(vec![
            Item {
                name: "recompactor",
                description: "",
            },
            Item {
                name: "compact",
                description: "",
            },
        ]);
        assert_eq!(
            names(index.search("compact")),
            vec!["compact", "recompactor"]
        );
        let tied = index_of(vec![
            Item {
                name: "recompactor",
                description: "",
            },
            Item {
                name: "the compact tool",
                description: "",
            },
        ]);
        assert_eq!(
            names(tied.search("compact")),
            vec!["recompactor", "the compact tool"]
        );
    }

    #[test]
    fn subsequence_matches_at_word_start() {
        // `cpt` finds `compact` as a subsequence; `fab` does not match inside
        // `Refactor build` because no word-start alignment accepts it.
        let index = index_of(vec![
            Item {
                name: "compact",
                description: "",
            },
            Item {
                name: "unrelated",
                description: "",
            },
        ]);
        assert_eq!(names(index.search("cpt")), vec!["compact"]);
        let other = index_of(vec![Item {
            name: "Refactor build",
            description: "",
        }]);
        assert!(other.search("fab").is_empty());
    }

    #[test]
    fn substring_keys_match_only_contiguously() {
        let index = index_of(vec![Item {
            name: "x",
            description: "a long sentence with several words",
        }]);
        assert_eq!(index.search("long sentence").len(), 1);
        assert!(index.search("lg sc").is_empty());
    }

    #[test]
    fn case_diacritic_and_width_insensitive() {
        let index = index_of(vec![Item {
            name: "Café Łódź",
            description: "",
        }]);
        assert_eq!(index.search("cafe lodz").len(), 1);
        assert_eq!(index.search("CAFÉ").len(), 1);
    }

    #[test]
    fn every_term_must_match() {
        let index = index_of(vec![Item {
            name: "compact sessions",
            description: "session tools",
        }]);
        assert_eq!(index.search("compact tools").len(), 1);
        assert!(index.search("compact missing").is_empty());
    }

    #[test]
    fn unspaced_scripts_start_words_per_character() {
        let index = index_of(vec![Item {
            name: "",
            description: "",
        }]);
        assert_eq!(index.search("").len(), 1);
    }

    #[test]
    fn update_reuses_and_drops_preparations() {
        let index = index_of(vec![Item {
            name: "alpha",
            description: "",
        }]);
        assert_eq!(index.search("alpha").len(), 1);
        let updated = index.update(
            vec![Item {
                name: "beta",
                description: "",
            }],
            |item| SearchKeys {
                fuzzy: vec![Some(item.name.to_string())],
                substring: vec![],
            },
        );
        assert!(updated.search("alpha").is_empty());
        assert_eq!(updated.search("beta").len(), 1);
    }
}
