//! Multilingual fuzzy candidate search, mirroring `dsh-util-text-search` for
//! the two key kinds session discovery uses.

/// The text one item offers to a search; absent and empty values never match.
#[derive(Debug, Clone, Default)]
pub struct SearchKeys {
    /// Short identifying text matched as substrings or word-start fuzzy subsequences.
    pub fuzzy: Vec<String>,
    /// Longer text and opaque ids matched only as contiguous substrings.
    pub substring: Vec<String>,
}

fn strip(value: &str) -> String {
    if value.is_ascii() {
        return value.to_owned();
    }
    // Width- and diacritic-insensitive form that keeps case, so camel-case
    // humps survive for word starts. This is the oracle's exact sequence:
    // NFKD, remove U+0300..U+036F, NFKC, then map stroked letters.
    let decomposed = super::unicode_normalization::nfkd(value);
    let without_marks: String = decomposed
        .chars()
        .filter(|char| !('\u{0300}'..='\u{036f}').contains(char))
        .collect();
    super::unicode_normalization::nfkc(&without_marks)
        .chars()
        .map(|char| match char {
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
            _ => char,
        })
        .collect()
}

/// JavaScript `\s`: Unicode White_Space plus U+FEFF.
fn javascript_whitespace(char: char) -> bool {
    char.is_whitespace() || char == '\u{feff}'
}

fn fold(value: &str) -> String {
    strip(value).to_lowercase()
}

fn word_char(char: char) -> bool {
    char.is_alphanumeric()
}

fn unspaced(char: char) -> bool {
    matches!(
        char,
        '\u{2e80}'..='\u{2eff}'
            | '\u{2f00}'..='\u{2fdf}'
            | '\u{3005}'..='\u{3007}'
            | '\u{3041}'..='\u{309f}'
            | '\u{30a0}'..='\u{30ff}'
            | '\u{31f0}'..='\u{31ff}'
            | '\u{3400}'..='\u{4dbf}'
            | '\u{4e00}'..='\u{9fff}'
            | '\u{f900}'..='\u{faff}'
            | '\u{1100}'..='\u{11ff}'
            | '\u{3130}'..='\u{318f}'
            | '\u{a960}'..='\u{a97c}'
            | '\u{ac00}'..='\u{d7a3}'
            | '\u{d7b0}'..='\u{d7c6}'
            | '\u{20000}'..='\u{2a6df}'
            | '\u{2a700}'..='\u{2b73f}'
            | '\u{2b740}'..='\u{2b81f}'
            | '\u{2b820}'..='\u{2ceaf}'
            | '\u{2ceb0}'..='\u{2ee5f}'
            | '\u{30000}'..='\u{323af}'
    )
}

fn word_start(utf16_index: usize, char: char, previous: Option<char>) -> bool {
    if utf16_index == 0 {
        return true;
    }
    let Some(previous) = previous else {
        return true;
    };
    !word_char(previous) || unspaced(char) || (char.is_uppercase() && previous.is_lowercase())
}

#[derive(Debug, Clone)]
struct PreparedName {
    stripped: String,
    folded: String,
}

#[derive(Debug, Clone, Default)]
struct PreparedKeys {
    fuzzy: Vec<PreparedName>,
    substring: Vec<String>,
}

fn prepare_keys(keys: SearchKeys) -> PreparedKeys {
    PreparedKeys {
        fuzzy: keys
            .fuzzy
            .into_iter()
            .filter(|value| !value.is_empty())
            .map(|value| {
                let stripped = strip(&value);
                PreparedName {
                    folded: stripped.to_lowercase(),
                    stripped,
                }
            })
            .collect(),
        substring: keys
            .substring
            .into_iter()
            .filter(|value| !value.is_empty())
            .map(|value| fold(&value))
            .collect(),
    }
}

/// Whether every character of `term` occurs in `text` in order; a cheap exact
/// prefilter before fuzzysort, as in the oracle.
fn in_order(term: &str, text: &str) -> bool {
    let mut search_from = 0usize;
    for char in term.chars() {
        let Some(relative) = text[search_from..].find(char) else {
            return false;
        };
        let at = search_from + relative;
        search_from = at + char.len_utf8();
    }
    true
}

fn lowercase_char(char: char) -> String {
    char.to_lowercase().collect()
}

/// Return fuzzysort's best word-start subsequence score for one stripped
/// term and name. Indexes inside fuzzysort are UTF-16 positions, exactly as
/// they are in the JavaScript implementation.
fn fuzzy_word_start_match(term: &str, folded_term: &str, name: &PreparedName) -> Option<f64> {
    if !in_order(folded_term, &name.folded) {
        return None;
    }
    let Some(first_char) = term.chars().next() else {
        return None;
    };
    let first = lowercase_char(first_char);
    let mut starts = Vec::new();
    let mut utf16_index = 0usize;
    let mut previous = None;
    for (byte_index, char) in name.stripped.char_indices() {
        if word_start(utf16_index, char, previous) {
            starts.push((byte_index, utf16_index, char));
        }
        utf16_index += char.len_utf16();
        previous = Some(char);
    }

    let mut best: Option<f64> = None;
    for (byte_index, start_utf16, start_char) in starts.iter().copied() {
        if lowercase_char(start_char) != first {
            continue;
        }
        let tail = &name.stripped[byte_index..];
        let Some(result) = super::fuzzysort::fuzzysort_single_no_space(term, tail) else {
            continue;
        };
        let first_utf16 = start_utf16 + result.indexes[0];
        if starts
            .iter()
            .any(|(_, position, _)| *position == first_utf16)
        {
            best = Some(best.map_or(result.score, |old: f64| old.max(result.score)));
        }
    }
    best
}

fn term_score(term: &str, folded_term: &str, keys: &PreparedKeys) -> Option<f64> {
    let mut best: Option<f64> = None;
    let mut take = |score: f64| {
        best = Some(best.map_or(score, |old: f64| old.max(score)));
    };
    for name in &keys.fuzzy {
        if let Some(at) = name.folded.find(folded_term) {
            if at == 0 {
                take(4.0);
            } else {
                take(3.0);
            }
        } else if let Some(score) = fuzzy_word_start_match(term, folded_term, name) {
            take(2.0 + score.min(0.99));
        }
    }
    for text in &keys.substring {
        if text.contains(folded_term) {
            take(1.0);
        }
    }
    best
}

/// Immutable prepared search index over one candidate list.
pub struct TextSearchIndex<T> {
    items: Vec<T>,
    keys: Vec<PreparedKeys>,
}

impl<T: Clone> TextSearchIndex<T> {
    /// Prepare every key of every item.
    pub fn new(items: Vec<T>, keys: impl Fn(&T) -> SearchKeys) -> Self {
        let prepared = items
            .iter()
            .map(|item| keys(item))
            .map(prepare_keys)
            .collect();
        Self {
            items,
            keys: prepared,
        }
    }

    /// Build the index of a changed complete list. The TypeScript implementation
    /// reuses string preparation as a performance optimization only; equality of
    /// results is unaffected by rebuilding that cache here.
    pub fn update(&self, items: Vec<T>, keys: impl Fn(&T) -> SearchKeys) -> Self {
        Self::new(items, keys)
    }

    /// Filter and rank indexed items by a query. Blank queries return build order.
    pub fn search(&self, query: &str) -> Vec<T> {
        let terms: Vec<(String, String)> = query
            .trim_matches(javascript_whitespace)
            .split(javascript_whitespace)
            .map(|term| {
                let stripped = strip(term);
                let folded = stripped.to_lowercase();
                (stripped, folded)
            })
            .filter(|(_, folded)| !folded.is_empty())
            .collect();
        if terms.is_empty() {
            return self.items.clone();
        }
        let mut ranked = Vec::new();
        for (index, item_keys) in self.keys.iter().enumerate() {
            let mut score = 0.0;
            let mut matched = true;
            for (term, folded) in &terms {
                match term_score(term, folded, item_keys) {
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
        ranked.sort_by(|left, right| {
            right
                .1
                .total_cmp(&left.1)
                .then_with(|| left.0.cmp(&right.0))
        });
        ranked
            .into_iter()
            .map(|(index, _)| self.items[index].clone())
            .collect()
    }
}
