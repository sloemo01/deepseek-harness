//! Row identities, disclosure, filtering, and virtual table geometry.

use std::collections::{HashMap, HashSet};

/// One table position; children immediately follow their parent.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct InspectorRow {
    pub key: String,
    pub parent: Option<String>,
    pub depth: usize,
    /// Disclosure default; a block lifecycle transition resets any earlier user override.
    pub disclosure: Option<InspectorDisclosureState>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum InspectorDisclosureState {
    Open,
    Closed,
}

/// One user disclosure choice, valid only for the lifecycle state in which it was made.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InspectorDisclosure {
    pub state: Option<InspectorDisclosureState>,
    pub collapsed: bool,
}

/// Resolve a manual choice or the block lifecycle default.
pub fn inspector_row_collapsed(
    row: &InspectorRow,
    choices: &HashMap<String, InspectorDisclosure>,
) -> bool {
    match choices.get(&row.key) {
        Some(choice) if choice.state == row.disclosure => choice.collapsed,
        _ => row.disclosure == Some(InspectorDisclosureState::Closed),
    }
}

/// Table-local hierarchy index for disclosure and virtualized sticky ancestors.
#[derive(Clone, Debug)]
pub struct InspectorTableHierarchy {
    /// Depth-first row order with folded descendants omitted.
    pub rows: Vec<InspectorRow>,
    by_key: HashMap<String, usize>,
    branches: HashSet<String>,
}

impl InspectorTableHierarchy {
    pub fn new(rows: &[InspectorRow], choices: &HashMap<String, InspectorDisclosure>) -> Self {
        let mut visible = Vec::new();
        let mut hidden_depth: Option<usize> = None;
        let mut by_key = HashMap::new();
        let mut branches = HashSet::new();
        for row in rows {
            if let Some(parent) = &row.parent {
                branches.insert(parent.clone());
            }
            if row.disclosure.is_some() {
                branches.insert(row.key.clone());
            }
            if hidden_depth.is_some_and(|depth| row.depth > depth) {
                continue;
            }
            hidden_depth = inspector_row_collapsed(row, choices).then_some(row.depth);
            by_key.insert(row.key.clone(), visible.len());
            visible.push(row.clone());
        }
        Self {
            rows: visible,
            by_key,
            branches,
        }
    }

    /// Identify rows that own descendants or an explicit disclosure state.
    pub fn is_branch(&self, key: &str) -> bool {
        self.branches.contains(key)
    }

    /// Find the current row's visible parent headers, including itself when it is a header.
    pub fn sticky_indexes(&self, index: usize) -> Vec<usize> {
        let mut indexes = Vec::new();
        let mut row = self.rows.get(index);
        if row.is_some_and(|row| self.is_branch(&row.key)) {
            indexes.push(index);
        }
        while let Some(parent_key) = row.and_then(|row| row.parent.as_deref()) {
            let Some(parent) = self.by_key.get(parent_key).copied() else {
                break;
            };
            indexes.push(parent);
            row = self.rows.get(parent);
        }
        indexes.reverse();
        indexes
    }
}

/// Raw data and compact metadata for one independently updated row.
#[derive(Clone, Debug, PartialEq)]
pub struct InspectorRecord {
    pub kind: String,
    pub identity: String,
    pub location: String,
    /// Unix epoch milliseconds.
    pub time: Option<f64>,
    pub value: serde_json::Value,
    /// Owner-supplied preview for domain-specific field formatting.
    pub summary: Option<String>,
    /// Parent summary used only while its children are folded.
    pub collapsed_summary: Option<String>,
}

/// Filtered row order and the distinction between matches and contextual ancestors.
#[derive(Clone, Debug)]
pub struct InspectorTypeMatches {
    pub rows: Vec<InspectorRow>,
    pub matches: HashSet<String>,
}

/// Case-insensitive containment filter; optional surrounding stars have the same meaning as omission.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct InspectorTypeFilter {
    /// Trimmed type fragment without optional surrounding stars; preserves the entered case.
    pub query: String,
    needle: String,
}

impl InspectorTypeFilter {
    pub fn new(query: &str) -> Self {
        let trimmed = query
            .trim()
            .trim_start_matches('*')
            .trim_end_matches('*')
            .trim()
            .to_owned();
        Self {
            needle: trimmed.to_lowercase(),
            query: trimmed,
        }
    }

    pub fn active(&self) -> bool {
        !self.needle.is_empty()
    }

    /// Match a type by case-insensitive containment, accepting all types when inactive.
    pub fn matches(&self, kind: Option<&str>) -> bool {
        !self.active() || kind.is_some_and(|kind| kind.to_lowercase().contains(&self.needle))
    }

    /// Retain matching rows and their ancestors; matching descendants start visible even under closed blocks.
    pub fn apply<F>(&self, rows: &[InspectorRow], mut type_of: F) -> InspectorTypeMatches
    where
        F: FnMut(&str) -> Option<String>,
    {
        if !self.active() {
            return InspectorTypeMatches {
                rows: rows.to_vec(),
                matches: rows.iter().map(|row| row.key.clone()).collect(),
            };
        }
        let matches: HashSet<String> = rows
            .iter()
            .filter(|row| self.matches(type_of(&row.key).as_deref()))
            .map(|row| row.key.clone())
            .collect();
        let by_key: HashMap<&str, &InspectorRow> =
            rows.iter().map(|row| (row.key.as_str(), row)).collect();
        let mut retained: HashSet<String> = matches.iter().cloned().collect();
        for key in &matches {
            let mut parent = by_key.get(key.as_str()).and_then(|row| row.parent.clone());
            while let Some(parent_key) = parent {
                if retained.contains(&parent_key) {
                    break;
                }
                retained.insert(parent_key.clone());
                parent = by_key
                    .get(parent_key.as_str())
                    .and_then(|row| row.parent.clone());
            }
        }
        let mut branches = HashSet::new();
        for key in &retained {
            if let Some(parent) = by_key.get(key.as_str()).and_then(|row| row.parent.as_ref()) {
                branches.insert(parent.clone());
            }
        }
        let rows = rows
            .iter()
            .filter(|row| retained.contains(&row.key))
            .map(|row| {
                let mut row = row.clone();
                if branches.contains(&row.key) {
                    row.disclosure = Some(InspectorDisclosureState::Open);
                } else {
                    row.disclosure = None;
                }
                row
            })
            .collect();
        InspectorTypeMatches { rows, matches }
    }

    /// Resolve candidates from all loaded rows in deterministic order.
    pub fn suggest<F>(&self, rows: &[InspectorRow], mut type_of: F) -> Vec<String>
    where
        F: FnMut(&str) -> Option<String>,
    {
        let mut types: Vec<String> = rows
            .iter()
            .filter_map(|row| type_of(&row.key))
            .filter(|kind| self.matches(Some(kind)))
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        types.sort();
        types
    }
}

/// Fixed table row and header height, in CSS pixels.
pub const INSPECTOR_ROW_HEIGHT: f32 = 30.0;

/// One data row in the virtual scroll layout.
#[derive(Clone, Debug, PartialEq)]
pub struct InspectorTableItem {
    pub key: String,
    pub row_index: usize,
    pub size: f32,
    pub row: InspectorRow,
}

/// Last committed scroll geometry, measured before a source update.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InspectorViewport {
    pub offset: f32,
    pub height: f32,
}

impl Default for InspectorViewport {
    fn default() -> Self {
        Self {
            offset: 0.0,
            height: 0.0,
        }
    }
}

/// A disclosure row's measured position relative to the scroll viewport.
#[derive(Clone, Debug, PartialEq)]
pub struct InspectorRowAnchor {
    pub key: String,
    pub top: f32,
}

/// View-local spacing; constructing without a predecessor resets retained blank areas.
#[derive(Clone, Debug)]
pub struct InspectorTableLayout {
    pub items: Vec<InspectorTableItem>,
    pub preserved_collapse: bool,
    pub bottom_padding: f32,
    pub scroll_offset: Option<f32>,
    minimum_extent: f32,
    hierarchy: InspectorTableHierarchy,
    row_indexes: HashMap<String, usize>,
}

impl InspectorTableLayout {
    pub fn new(
        hierarchy: InspectorTableHierarchy,
        previous: Option<&InspectorTableLayout>,
        viewport: InspectorViewport,
        anchor: Option<&InspectorRowAnchor>,
    ) -> Self {
        let mut row_indexes = HashMap::new();
        let mut items = Vec::with_capacity(hierarchy.rows.len());
        for (row_index, row) in hierarchy.rows.iter().enumerate() {
            row_indexes.insert(row.key.clone(), row_index);
            items.push(InspectorTableItem {
                key: row.key.clone(),
                row_index,
                row: row.clone(),
                size: INSPECTOR_ROW_HEIGHT,
            });
        }
        let preserved_collapse = previous.is_some_and(|previous| {
            hierarchy.rows.len() < previous.hierarchy.rows.len()
                && hierarchy.rows.iter().any(|row| {
                    row.disclosure == Some(InspectorDisclosureState::Closed)
                        && previous
                            .row_indexes
                            .get(&row.key)
                            .and_then(|index| previous.hierarchy.rows.get(*index))
                            .is_some_and(|old| {
                                old.disclosure == Some(InspectorDisclosureState::Open)
                            })
                })
        });
        let anchor_index = anchor.and_then(|anchor| row_indexes.get(&anchor.key).copied());
        let scroll_offset = match (anchor, anchor_index) {
            (Some(anchor), Some(anchor_index)) => {
                Some(((anchor_index + 1) as f32 * INSPECTOR_ROW_HEIGHT - anchor.top).max(0.0))
            }
            _ if preserved_collapse => {
                previous.map(|previous| anchor_offset(&row_indexes, previous, viewport.offset))
            }
            _ => None,
        };
        let natural = (items.len() + 1) as f32 * INSPECTOR_ROW_HEIGHT;
        let minimum = match scroll_offset {
            None => previous
                .map(|previous| previous.minimum_extent)
                .unwrap_or(0.0),
            Some(offset) => (offset + viewport.height).max(
                previous
                    .map(|previous| previous.minimum_extent + offset - viewport.offset)
                    .unwrap_or(0.0),
            ),
        };
        let minimum_extent = if minimum > natural { minimum } else { 0.0 };
        Self {
            items,
            preserved_collapse,
            bottom_padding: (minimum_extent - natural).max(0.0),
            scroll_offset,
            minimum_extent,
            hierarchy,
            row_indexes,
        }
    }

    /// Keep the enclosing headers visible above the first visible data row.
    pub fn sticky_indexes(&self, item_index: usize) -> Vec<usize> {
        self.hierarchy.sticky_indexes(item_index)
    }

    /// Resolve each sticky level below the table header and already occupied sticky rows.
    pub fn sticky_indexes_at_offset(&self, offset: f32) -> Vec<usize> {
        let mut indexes = Vec::new();
        if self.items.is_empty() {
            return indexes;
        }
        let first = (offset / INSPECTOR_ROW_HEIGHT).floor().max(0.0) as usize;
        while indexes.len() < self.items.len() {
            let candidate = (self.items.len() - 1).min(first + indexes.len());
            let ancestors = self.sticky_indexes(candidate);
            let Some(next) = ancestors.get(indexes.len()).copied() else {
                break;
            };
            if indexes
                .iter()
                .enumerate()
                .any(|(level, index)| ancestors.get(level) != Some(index))
            {
                break;
            }
            indexes.push(next);
        }
        indexes
    }
}

fn anchor_offset(
    row_indexes: &HashMap<String, usize>,
    previous: &InspectorTableLayout,
    offset: f32,
) -> f32 {
    if previous.items.is_empty() {
        return 0.0;
    }
    let first = (offset / INSPECTOR_ROW_HEIGHT)
        .floor()
        .max(0.0)
        .min((previous.items.len() - 1) as f32) as usize;
    let index =
        (previous.items.len() - 1).min(first + previous.sticky_indexes_at_offset(offset).len());
    let row = &previous.items[index].row;
    if let Some(retained) = row_indexes.get(&row.key) {
        return (offset + (*retained as f32 - index as f32) * INSPECTOR_ROW_HEIGHT).max(0.0);
    }
    let ancestors = previous.sticky_indexes(index);
    for level in (0..ancestors.len()).rev() {
        let parent = &previous.items[ancestors[level]].row;
        if let Some(next) = row_indexes.get(&parent.key) {
            return ((*next as f32 - level as f32) * INSPECTOR_ROW_HEIGHT).max(0.0);
        }
    }
    0.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(
        key: &str,
        parent: Option<&str>,
        depth: usize,
        disclosure: Option<InspectorDisclosureState>,
    ) -> InspectorRow {
        InspectorRow {
            key: key.to_owned(),
            parent: parent.map(str::to_owned),
            depth,
            disclosure,
        }
    }

    #[test]
    fn hierarchy_hides_folded_descendants() {
        let rows = vec![
            row("root", None, 0, Some(InspectorDisclosureState::Closed)),
            row("child", Some("root"), 1, None),
            row("next", None, 0, None),
        ];
        let hierarchy = InspectorTableHierarchy::new(&rows, &HashMap::new());
        assert_eq!(
            hierarchy
                .rows
                .iter()
                .map(|row| row.key.as_str())
                .collect::<Vec<_>>(),
            ["root", "next"]
        );
    }

    #[test]
    fn type_filter_retains_ancestors_and_opens_branches() {
        let rows = vec![
            row("root", None, 0, Some(InspectorDisclosureState::Closed)),
            row("child", Some("root"), 1, None),
        ];
        let filter = InspectorTypeFilter::new("*delta*");
        let result = filter.apply(&rows, |key| {
            (key == "child").then(|| "reasoning-delta".to_owned())
        });
        assert_eq!(result.rows.len(), 2);
        assert_eq!(
            result.rows[0].disclosure,
            Some(InspectorDisclosureState::Open)
        );
        assert!(result.matches.contains("child"));
        assert!(!result.matches.contains("root"));
    }
}
