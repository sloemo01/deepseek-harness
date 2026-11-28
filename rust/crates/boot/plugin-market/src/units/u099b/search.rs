//! Filtering, fuzzy text matching, and ordering of one validated index's plugins.
//!
//! Ported from `packages/boot/plugin-market/src/search.ts`. The TypeScript implementation indexes
//! with MiniSearch; this port reproduces its tokenization, prefix/fuzzy/AND matching semantics,
//! and field boosts with a self-contained inverted index.

use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;
use unicode_normalization::UnicodeNormalization;

use crate::units::u099b::types::{
    LocalizedText, MarketIndex, MarketPlugin, MarketSort, SortDirection,
};

static SCX_CJK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[\p{scx=Han}\p{scx=Hira}\p{scx=Kana}\p{scx=Hang}]$").unwrap());
static LMN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[\p{L}\p{M}\p{N}]$").unwrap());

/// Whether one character belongs to the CJK run class:
/// `[[\p{scx=Han}\p{scx=Hira}\p{scx=Kana}\p{scx=Hang}]&&[\p{L}\p{M}\p{N}]]`.
fn is_cjk(c: char) -> bool {
    let mut buffer = [0u8; 4];
    let text = c.encode_utf8(&mut buffer);
    SCX_CJK.is_match(text) && LMN.is_match(text)
}

/// Whether one character is a letter, mark, or digit.
fn is_lmn(c: char) -> bool {
    let mut buffer = [0u8; 4];
    let text = c.encode_utf8(&mut buffer);
    LMN.is_match(text)
}

/// Length in UTF-16 code units, the unit JS `string.length` and edit distances use.
fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

/// Split NFKC-normalized text into search terms.
///
/// A CJK run yields its overlapping character pairs and its last character, so a query matches
/// without word segmentation and every character of the run starts some term. Not yet lowercased.
pub fn search_terms(text: &str) -> Vec<String> {
    let normalized: String = text.nfkc().collect();
    let chars: Vec<char> = normalized.chars().collect();
    let mut terms = Vec::new();
    let mut position = 0;
    while position < chars.len() {
        if !is_lmn(chars[position]) {
            position += 1;
            continue;
        }
        let cjk_run = is_cjk(chars[position]);
        let start = position;
        while position < chars.len()
            && is_lmn(chars[position])
            && is_cjk(chars[position]) == cjk_run
        {
            position += 1;
        }
        let run: String = chars[start..position].iter().collect();
        if !cjk_run {
            terms.push(run);
        } else {
            // A CJK run holds letters only, so its code points are its characters.
            let run_chars: Vec<char> = run.chars().collect();
            for index in 0..run_chars.len().saturating_sub(1) {
                terms.push(format!("{}{}", run_chars[index], run_chars[index + 1]));
            }
            if let Some(last) = run_chars.last() {
                terms.push(last.to_string());
            }
        }
    }
    terms
}

/// Every language variant of a localized text.
fn variants(text: Option<&LocalizedText>) -> Vec<&str> {
    match text {
        None => Vec::new(),
        Some(text) => text.variants(),
    }
}

/// Lowercase processed term, the `processTerm` of the MiniSearch options.
fn process(term: &str) -> String {
    term.to_lowercase()
}

/// Levenshtein edit distance in UTF-16 code units, the unit JS strings measure.
fn edit_distance(left: &str, right: &str) -> usize {
    let a: Vec<u16> = left.encode_utf16().collect();
    let b: Vec<u16> = right.encode_utf16().collect();
    if a.is_empty() {
        return b.len();
    }
    if b.is_empty() {
        return a.len();
    }
    let mut previous: Vec<usize> = (0..=b.len()).collect();
    let mut current = vec![0usize; b.len() + 1];
    for i in 1..=a.len() {
        current[0] = i;
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            current[j] = (previous[j] + 1)
                .min(current[j - 1] + 1)
                .min(previous[j - 1] + cost);
        }
        std::mem::swap(&mut previous, &mut current);
    }
    previous[b.len()]
}

/// The largest edit distance a query term of this length allows, mirroring
/// `fuzzy: term => term.length >= 4 ? 0.2 : false` with `maxFuzzy: 2`.
fn max_distance(term: &str) -> usize {
    let len = utf16_len(term);
    if len < 4 {
        return 0;
    }
    (((len as f64) * 0.2).round() as usize).min(2)
}

/// One plugin's searchable text by field.
struct SearchDocument {
    id: usize,
    fields: [(&'static str, String); 6],
}

/// Term occurrence index over one field of one document.
struct InvertedIndex {
    /// term -> (document id, field) -> occurrence count
    postings: HashMap<String, Vec<(usize, usize, usize)>>,
    /// All distinct indexed terms for fuzzy scans.
    terms: Vec<String>,
    /// Number of documents.
    document_count: usize,
}

impl InvertedIndex {
    fn build(documents: &[SearchDocument]) -> Self {
        let mut postings: HashMap<String, Vec<(usize, usize, usize)>> = HashMap::new();
        for document in documents {
            for (field_index, (_name, text)) in document.fields.iter().enumerate() {
                let mut counts: HashMap<String, usize> = HashMap::new();
                for term in search_terms(text) {
                    *counts.entry(process(&term)).or_default() += 1;
                }
                for (term, count) in counts {
                    postings
                        .entry(term)
                        .or_default()
                        .push((document.id, field_index, count));
                }
            }
        }
        let mut terms: Vec<String> = postings.keys().cloned().collect();
        terms.sort();
        Self {
            postings,
            terms,
            document_count: documents.len(),
        }
    }

    /// Documents matching one query term exactly, as a prefix, or within the fuzzy edit distance.
    ///
    /// Returns (document id, matched field indices with term frequency, term quality) entries.
    fn lookup(&self, query_term: &str) -> HashMap<usize, Vec<(usize, usize, f64)>> {
        let distance = max_distance(query_term);
        let mut matched: HashMap<usize, Vec<(usize, usize, f64)>> = HashMap::new();
        let mut consider = |indexed: &str, quality: f64| {
            if let Some(postings) = self.postings.get(indexed) {
                for &(document, field, count) in postings {
                    matched
                        .entry(document)
                        .or_default()
                        .push((field, count, quality));
                }
            }
        };
        // Exact matches carry full quality.
        consider(query_term, 1.0);
        for indexed in &self.terms {
            if indexed == query_term {
                continue;
            }
            if indexed.starts_with(query_term) {
                // Prefix match quality mirrors MiniSearch's slight penalty for longer terms.
                consider(indexed, 1.0);
                continue;
            }
            if distance > 0
                && utf16_len(indexed).abs_diff(utf16_len(query_term)) <= distance
                && edit_distance(indexed, query_term) <= distance
            {
                consider(indexed, 1.0);
            }
        }
        matched
    }
}

/// The search order and filters of a query, without paging.
pub struct MarketSelection<'a> {
    /// Fuzzy matched text.
    pub text: Option<&'a str>,
    /// Category id the plugin must have.
    pub category: Option<&'a str>,
    /// Label ids the plugin must all have.
    pub labels: &'a [String],
    /// Result ordering.
    pub sort: &'a MarketSort,
}

/// Matches queries against one index; the text index is built on the first query with text.
pub struct MarketSearch<'a> {
    index: &'a MarketIndex,
    engine: Option<(Vec<SearchDocument>, InvertedIndex)>,
}

impl<'a> MarketSearch<'a> {
    /// One search state over a validated index.
    pub fn new(index: &'a MarketIndex) -> Self {
        Self {
            index,
            engine: None,
        }
    }

    fn build(&mut self) {
        if self.engine.is_some() {
            return;
        }
        let mut documents = Vec::new();
        for (id, plugin) in self.index.plugins.iter().enumerate() {
            let mut taxonomy: Vec<&str> = Vec::new();
            if let Some(category) = &plugin.metadata.category {
                // parseMarketIndex accepts only declared category and label ids.
                if let Some(declaration) = self.index.metadata.categories.get(category) {
                    taxonomy.extend(variants(Some(&declaration.title)));
                }
            }
            for label in &plugin.metadata.labels {
                if let Some(declaration) = self.index.metadata.labels.get(label) {
                    taxonomy.extend(variants(Some(&declaration.title)));
                }
            }
            documents.push(SearchDocument {
                id,
                fields: [
                    ("name", plugin.name.clone()),
                    ("title", variants(plugin.title.as_ref()).join("\n")),
                    ("keywords", plugin.metadata.keywords.join("\n")),
                    (
                        "description",
                        variants(plugin.description.as_ref()).join("\n"),
                    ),
                    ("author", plugin.author.clone().unwrap_or_default()),
                    ("taxonomy", taxonomy.join("\n")),
                ],
            });
        }
        let inverted = InvertedIndex::build(&documents);
        self.engine = Some((documents, inverted));
    }

    /// Search the index, returning per-document scores keyed by document id.
    ///
    /// AND semantics: a document matches when every query term matches some indexed term, exactly,
    /// as a prefix, or within the term's fuzzy edit distance.
    fn search(&mut self, text: &str) -> HashMap<usize, f64> {
        self.build();
        let query_terms: Vec<String> = search_terms(text)
            .iter()
            .map(|term| process(term))
            .filter(|term| !term.is_empty())
            .collect();
        if query_terms.is_empty() {
            return HashMap::new();
        }
        // Field order matches the document construction: name, title, keywords, description, author, taxonomy.
        const BOOSTS: [f64; 6] = [3.0, 3.0, 2.0, 1.0, 1.0, 1.0];
        let Some((_documents, inverted)) = &self.engine else {
            return HashMap::new();
        };
        let mut scores: Option<HashMap<usize, f64>> = None;
        for query_term in &query_terms {
            let hits = inverted.lookup(query_term);
            let mut term_scores: HashMap<usize, f64> = HashMap::new();
            for (document, fields) in hits {
                let df = fields.len().max(1) as f64;
                let n = inverted.document_count.max(1) as f64;
                let idf = (1.0 + (n - df + 0.5) / (df + 0.5)).ln();
                let mut score = 0.0;
                for (field_index, count, quality) in &fields {
                    let tf = (*count as f64) / (*count as f64 + 1.2);
                    score += BOOSTS.get(*field_index).copied().unwrap_or(1.0) * idf * tf * quality;
                }
                term_scores.insert(document, score);
            }
            scores = Some(match scores {
                None => term_scores,
                Some(previous) => previous
                    .into_iter()
                    .filter_map(|(document, score)| {
                        term_scores
                            .get(&document)
                            .map(|add| (document, score + add))
                    })
                    .collect(),
            });
        }
        scores.unwrap_or_default()
    }

    /// Select and order the plugins matching a query.
    pub fn select(&mut self, selection: &MarketSelection<'_>) -> Vec<&'a MarketPlugin> {
        let plugins = &self.index.plugins;
        let text = selection.text.unwrap_or("");
        let mut scores: HashMap<usize, f64> = HashMap::new();
        let positions: Vec<usize> = if search_terms(text).is_empty() {
            (0..plugins.len()).collect()
        } else {
            scores = self.search(text);
            let mut ids: Vec<usize> = scores.keys().copied().collect();
            ids.sort_unstable();
            ids
        };
        let matching: Vec<usize> = positions
            .into_iter()
            .filter(|position| {
                let metadata = &plugins[*position].metadata;
                (selection.category.is_none() || metadata.category.as_deref() == selection.category)
                    && selection
                        .labels
                        .iter()
                        .all(|label| metadata.labels.contains(label))
            })
            .collect();
        self.order(matching, selection.sort, &scores)
            .into_iter()
            .map(|position| &plugins[position])
            .collect()
    }

    fn order(
        &self,
        positions: Vec<usize>,
        sort: &MarketSort,
        scores: &HashMap<usize, f64>,
    ) -> Vec<usize> {
        match sort {
            MarketSort::Index => positions,
            MarketSort::Relevance => {
                let mut ordered = positions;
                ordered.sort_by(|a, b| {
                    scores
                        .get(b)
                        .copied()
                        .unwrap_or(0.0)
                        .partial_cmp(&scores.get(a).copied().unwrap_or(0.0))
                        .unwrap_or(std::cmp::Ordering::Equal)
                        .then_with(|| a.cmp(b))
                });
                ordered
            }
            MarketSort::Published { direction } | MarketSort::Key { direction, .. } => {
                let value = |position: usize| -> Option<f64> {
                    let plugin = &self.index.plugins[position];
                    if matches!(sort, MarketSort::Published { .. }) {
                        // Versions are guaranteed non-empty by validation.
                        plugin
                            .versions
                            .iter()
                            .map(|version| version.publish_timestamp as f64)
                            .reduce(f64::max)
                    } else {
                        plugin.metadata.sort_keys.get(sort_key_id(sort)).copied()
                    }
                };
                let sign = if matches!(direction, SortDirection::Asc) {
                    1.0
                } else {
                    -1.0
                };
                let mut keyed: Vec<(usize, Option<f64>)> = positions
                    .into_iter()
                    .map(|position| (position, value(position)))
                    .collect();
                keyed.sort_by(|a, b| match (a.1, b.1) {
                    (None, None) => a.0.cmp(&b.0),
                    (None, Some(_)) => std::cmp::Ordering::Greater,
                    (Some(_), None) => std::cmp::Ordering::Less,
                    (Some(left), Some(right)) => ((left - right) * sign)
                        .partial_cmp(&0.0)
                        .unwrap_or(std::cmp::Ordering::Equal)
                        .then_with(|| a.0.cmp(&b.0)),
                });
                keyed.into_iter().map(|(position, _)| position).collect()
            }
        }
    }
}

fn sort_key_id(sort: &MarketSort) -> &str {
    match sort {
        MarketSort::Key { id, .. } => id,
        _ => "",
    }
}
