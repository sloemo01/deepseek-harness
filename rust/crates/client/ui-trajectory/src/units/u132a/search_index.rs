//! Incremental full-text index for the trajectory ledger, ported from
//! `trajectory-search-index.ts`. Markdown is reparsed only when one record's
//! source changes.

use std::collections::{HashMap, HashSet};

use super::model::TrajectoryTurnModel;
use super::preview::trajectory_preview_text;
use super::types::{TrajectoryCellKind, TrajectoryCellProps, trajectory_record_id};

struct SearchEntry {
    sources: Vec<String>,
    text: String,
}

fn searchable_json(value: &Option<dsh_prelude::serde_json::Value>) -> String {
    match value {
        None => String::new(),
        Some(value) => dsh_prelude::serde_json::to_string(value).unwrap_or_default(),
    }
}

fn markdown_preview(cell: &TrajectoryCellProps) -> String {
    let Some(markdown) = &cell.preview_markdown else {
        return String::new();
    };
    let preview = trajectory_preview_text(markdown);
    if cell.text.is_empty() {
        return preview;
    }
    if preview.is_empty() {
        cell.text.clone()
    } else {
        format!("{} · {preview}", cell.text)
    }
}

fn result_preview(cell: &TrajectoryCellProps) -> String {
    match &cell.result_preview_markdown {
        None => cell.result.clone().unwrap_or_default(),
        Some(markdown) => trajectory_preview_text(markdown),
    }
}

fn record_sources(turn: Option<u32>, group: &str, cell: &TrajectoryCellProps) -> Vec<String> {
    let mut sources = vec![
        match turn {
            None => "between turns".to_string(),
            Some(turn) => format!("turn {turn}"),
        },
        group.to_string(),
        cell.kind.as_str().to_string(),
        if cell.kind == TrajectoryCellKind::Message {
            "assistant".to_string()
        } else {
            String::new()
        },
        cell.text.clone(),
        cell.preview_markdown.clone().unwrap_or_default(),
        cell.input_detail.clone().unwrap_or_default(),
        cell.output_detail.clone().unwrap_or_default(),
        cell.thinking_detail.clone().unwrap_or_default(),
        cell.schema_detail.clone().unwrap_or_default(),
        cell.result.clone().unwrap_or_default(),
        cell.result_preview_markdown.clone().unwrap_or_default(),
        cell.call_id.clone().unwrap_or_default(),
    ];
    for block in cell
        .source_blocks
        .iter()
        .flatten()
        .chain(cell.output_blocks.iter().flatten())
    {
        sources.push(block.block_type.clone());
        sources.push(block.content.clone());
        sources.push(block.call_id.clone().unwrap_or_default());
        sources.push(block.tool_name.clone().unwrap_or_default());
        sources.push(
            block
                .attachment
                .as_ref()
                .and_then(|attachment| attachment.get("name"))
                .and_then(|name| name.as_str())
                .unwrap_or_default()
                .to_string(),
        );
    }
    sources.push(searchable_json(&cell.message_source));
    sources.push(searchable_json(&cell.prompt_detail));
    sources.push(searchable_json(&cell.previous_prompt_detail));
    sources
}

/// Session-view-local index that reparses Markdown only when one record's
/// source changes.
#[derive(Default)]
pub struct TrajectorySearchIndex {
    entries: HashMap<String, SearchEntry>,
    /// Fingerprint of the layout slices the entries were built from. The
    /// TypeScript original compares the array by reference; the Rust port
    /// compares the model values, which is the same fact one level down.
    layouts: Option<Vec<TrajectoryTurnModel>>,
}

impl TrajectorySearchIndex {
    /// Incrementally synchronize one or more current trajectory layout slices
    /// (finalized plus optional streaming, concatenated). Returns whether the
    /// indexed layout version changed.
    pub fn update(&mut self, layouts: &[Vec<TrajectoryTurnModel>]) -> bool {
        let flattened: Vec<TrajectoryTurnModel> = layouts.iter().flatten().cloned().collect();
        if self.layouts.as_ref() == Some(&flattened) {
            return false;
        }
        self.layouts = Some(flattened);
        let mut seen: HashSet<String> = HashSet::new();
        for turns in layouts {
            for turn in turns {
                for group in &turn.groups {
                    for cell in &group.cells {
                        if cell.request_only {
                            continue;
                        }
                        let id = trajectory_record_id(cell);
                        let sources = record_sources(turn.turn, &group.title, cell);
                        let unchanged = self
                            .entries
                            .get(&id)
                            .is_some_and(|previous| previous.sources == sources);
                        if !unchanged {
                            let mut all = sources.clone();
                            all.push(markdown_preview(cell));
                            all.push(result_preview(cell));
                            self.entries.insert(
                                id.clone(),
                                SearchEntry {
                                    sources,
                                    text: all.join("\n").to_lowercase(),
                                },
                            );
                        }
                        seen.insert(id);
                    }
                }
            }
        }
        self.entries.retain(|id, _| seen.contains(id));
        true
    }

    /// Match a query against the latest committed index version. Returns
    /// matching stable record identities, or `None` without a query.
    pub fn search(&self, query: &str) -> Option<HashSet<String>> {
        let terms: Vec<String> = query
            .split_whitespace()
            .map(|term| term.to_lowercase())
            .filter(|term| !term.is_empty())
            .collect();
        if terms.is_empty() {
            return None;
        }
        let mut matches = HashSet::new();
        for (id, entry) in &self.entries {
            if terms.iter().all(|term| entry.text.contains(term)) {
                matches.insert(id.clone());
            }
        }
        Some(matches)
    }
}
