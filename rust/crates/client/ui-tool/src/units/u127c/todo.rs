//! Todo baseline projection and exact todo-write diff derivation.

use std::collections::{BTreeMap, HashMap, HashSet};

use crate::units::u127a::{self, ToolCallBlock};
use crate::units::u127b::{
    ToolDetailItem, ToolDetailStatus, ToolDetailUnchanged, ToolDetailsModel, Translate,
    todos_detail, tr, tr_args,
};

/// One durable todo entry as projected from `todo/write` session events.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TodoItem {
    /// Visible todo content.
    pub content: String,
    /// Durable status value.
    pub status: String,
}

/// The durable list preceding one tool invocation; absent before the first loaded write.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TodoBaseline {
    /// Preceding todos, or absent when no write precedes this invocation in loaded history.
    pub todos: Option<Vec<TodoItem>>,
}

/// Session-owned call lookup, read only through the target's observable snapshot in TS.
/// In this pure Rust model it is the narrow facade a conversation assembler implements.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct TodoHistory {
    calls: HashMap<String, TodoBaseline>,
}

impl TodoHistory {
    /// Create an empty lookup.
    pub fn new() -> Self {
        Self::default()
    }

    /// Insert or replace a call baseline.
    pub fn set(&mut self, call_id: impl Into<String>, baseline: TodoBaseline) {
        self.calls.insert(call_id.into(), baseline);
    }

    /// Rebuild the lookup from nodes in loaded order.
    pub fn replace<'a>(&mut self, nodes: impl IntoIterator<Item = (&'a str, TodoBaseline)>) {
        self.calls = nodes
            .into_iter()
            .map(|(id, baseline)| (id.to_string(), baseline))
            .collect();
    }

    /// Read the recorded predecessor for a root or nested call identity.
    pub fn get(&self, call_id: &str) -> Option<&TodoBaseline> {
        self.calls.get(call_id)
    }

    /// Number of indexed invocations.
    pub fn len(&self) -> usize {
        self.calls.len()
    }

    /// Whether no invocation is indexed.
    pub fn is_empty(&self) -> bool {
        self.calls.is_empty()
    }
}

/// Minimal event stream abstraction mirroring the two conversation node definitions.
/// It is deliberately local to this lane: cross-lane GPUI conversation assembly can
/// feed already-decoded events here without this crate owning that registry.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TodoProjectionEvent {
    /// Durable todo/write event with sequence and full list.
    Write {
        /// Durable sequence.
        seq: u64,
        /// Written todos.
        todos: Vec<TodoItem>,
    },
    /// Root todo_write tool invocation.
    ToolCall {
        /// Tool call id.
        call_id: String,
        /// Tool name.
        name: String,
    },
    /// Nested PTC todo_write invocation.
    PtcDispatchStart {
        /// Nested sub-call id.
        sub_call_id: String,
        /// Tool name.
        name: String,
    },
}

/// Build baseline lookup by replaying events in durable order.
pub fn project_todo_history(events: &[TodoProjectionEvent]) -> TodoHistory {
    let mut history = TodoHistory::new();
    let mut previous: Option<Vec<TodoItem>> = None;
    for event in events {
        match event {
            TodoProjectionEvent::Write { todos, .. } => previous = Some(todos.clone()),
            TodoProjectionEvent::ToolCall { call_id, name }
            | TodoProjectionEvent::PtcDispatchStart {
                sub_call_id: call_id,
                name,
            } => {
                if name == "todo_write" {
                    history.set(
                        call_id.clone(),
                        TodoBaseline {
                            todos: previous.clone(),
                        },
                    );
                }
            }
        }
    }
    history
}

/// Result of comparing one todo write with its predecessor.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TodoDiffResult {
    /// Details ready for the shared card.
    pub details: ToolDetailsModel,
    /// Compact summary, absent when the baseline cannot be established.
    pub summary: Option<String>,
}

fn count_args(count: usize) -> BTreeMap<String, String> {
    BTreeMap::from([("count".into(), count.to_string())])
}

fn status_item(content: &str, status: &str, t: &Translate) -> ToolDetailItem {
    ToolDetailItem {
        title: Some(content.to_string()),
        status: Some(ToolDetailStatus {
            value: status.to_string(),
            label: tr(t, &format!("detail.todo.{status}")),
        }),
        fields: Vec::new(),
        ..ToolDetailItem::new()
    }
}

/// Compare this write with its predecessor in loaded call history.
pub fn todo_diff_model(
    block: &ToolCallBlock,
    baseline: Option<&TodoBaseline>,
    has_more: bool,
    t: &Translate,
) -> Option<TodoDiffResult> {
    let ToolCallBlock::Result(result) = block else {
        return None;
    };
    if result.is_error {
        return None;
    }
    let call = u127a::parsed_tool_call(block)?;
    if call.name != "todo_write" {
        return None;
    }
    let current = todos_detail(&call.args, t)?;
    let previous: Option<ToolDetailsModel> = baseline
        .and_then(|baseline| baseline.todos.as_ref())
        .map(|todos| ToolDetailsModel {
            items: todos
                .iter()
                .map(|todo| status_item(&todo.content, &todo.status, t))
                .collect(),
            compact: false,
            summary: None,
            expanded_summary: None,
            empty: None,
            caption: None,
            unchanged: None,
        });
    if baseline.is_none() || (previous.is_none() && has_more) {
        let mut details = current;
        details.caption = Some(tr(t, "todo.diff.unavailable"));
        return Some(TodoDiffResult {
            details,
            summary: None,
        });
    }

    let mut previous_by_title: Vec<(String, ToolDetailItem)> = previous
        .as_ref()
        .map(|model| {
            model
                .items
                .iter()
                .filter_map(|item| item.title.clone().map(|title| (title, item.clone())))
                .collect()
        })
        .unwrap_or_default();
    let current_titles: HashSet<String> = current
        .items
        .iter()
        .filter_map(|item| item.title.clone())
        .collect();
    let retained_positions: HashMap<String, usize> = previous
        .as_ref()
        .map(|model| {
            model
                .items
                .iter()
                .filter(|item| {
                    item.title
                        .as_ref()
                        .is_some_and(|title| current_titles.contains(title))
                })
                .enumerate()
                .filter_map(|(index, item)| item.title.clone().map(|title| (title, index)))
                .collect()
        })
        .unwrap_or_default();
    let mut retained_index = 0usize;
    let mut items = Vec::<ToolDetailItem>::new();
    let mut unchanged_items = Vec::<ToolDetailItem>::new();
    let mut added = 0usize;
    let mut updated = 0usize;
    for item in current.items.clone() {
        let title = item.title.clone().unwrap_or_default();
        let position = previous_by_title
            .iter()
            .position(|(before_title, _)| *before_title == title);
        if let Some(position) = position {
            let (_, before) = previous_by_title.remove(position);
            let moved = retained_positions.get(&title).copied() != Some(retained_index);
            retained_index += 1;
            let status_changed = before.status.as_ref().map(|status| status.value.as_str())
                != item.status.as_ref().map(|status| status.value.as_str());
            if status_changed || moved {
                updated += 1;
                let mut changed = item;
                if status_changed && let Some(status) = before.status.as_ref() {
                    changed.previous_status = Some(status.label.clone());
                }
                changed.change = Some(crate::units::u127b::ToolDetailChange {
                    value: "updated".into(),
                    label: tr(
                        t,
                        if status_changed {
                            "todo.diff.updatedItem"
                        } else {
                            "todo.diff.movedItem"
                        },
                    ),
                });
                items.push(changed);
            } else {
                unchanged_items.push(item);
            }
        } else {
            added += 1;
            let mut changed = item;
            changed.change = Some(crate::units::u127b::ToolDetailChange {
                value: "added".into(),
                label: tr(t, "todo.diff.addedItem"),
            });
            items.push(changed);
        }
    }
    let removed_count = previous_by_title.len();
    for (_, item) in previous_by_title {
        let mut changed = item;
        changed.change = Some(crate::units::u127b::ToolDetailChange {
            value: "removed".into(),
            label: tr(t, "todo.diff.removedItem"),
        });
        items.push(changed);
    }
    let mut parts = Vec::new();
    if added > 0 {
        parts.push(t("todo.diff.added", &count_args(added)));
    }
    if updated > 0 {
        parts.push(t("todo.diff.updated", &count_args(updated)));
    }
    if removed_count > 0 {
        parts.push(t("todo.diff.removed", &count_args(removed_count)));
    }
    let summary = if parts.is_empty() {
        tr(t, "todo.diff.noChanges")
    } else {
        parts.join(" · ")
    };
    let initial = previous.is_none();
    Some(TodoDiffResult {
        summary: Some(summary),
        details: ToolDetailsModel {
            items,
            compact: false,
            summary: None,
            expanded_summary: None,
            empty: Some(if current.items.is_empty() && initial {
                tr(t, "detail.todo.empty")
            } else {
                tr(t, "todo.diff.noChanges")
            }),
            caption: Some(tr(
                t,
                if initial {
                    "todo.diff.initial"
                } else {
                    "todo.diff.compare"
                },
            )),
            unchanged: (!unchanged_items.is_empty()).then(|| ToolDetailUnchanged {
                label: tr_args(
                    t,
                    "todo.diff.unchanged",
                    &[("count", unchanged_items.len().to_string())],
                ),
                items: unchanged_items,
            }),
        },
    })
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use crate::units::u127a::{ContentBlock, ToolArgs, ToolCallHead, ToolResultNode};

    use super::*;

    fn translator() -> Translate {
        Rc::new(|key: &str, args: &BTreeMap<String, String>| {
            if args.is_empty() {
                key.into()
            } else {
                format!("{key}:{args:?}")
            }
        })
    }

    fn block(todos: &str) -> ToolCallBlock {
        let raw = format!(r#"{{"todos":{todos}}}"#);
        ToolCallBlock::Result(ToolResultNode {
            seq: 10,
            time: 2_000,
            call_id: "call".into(),
            parent_call_id: None,
            name: "todo_write".into(),
            args: ToolArgs::from_text(&raw),
            call: Some(ToolCallHead {
                name: "todo_write".into(),
                args_raw: raw,
            }),
            call_time: None,
            content: vec![ContentBlock::Text { text: "[]".into() }],
            is_error: false,
            error: None,
            meta: None,
            sub_calls: Vec::new(),
        })
    }

    #[test]
    fn projects_predecessors() {
        let events = vec![
            TodoProjectionEvent::Write {
                seq: 1,
                todos: vec![TodoItem {
                    content: "one".into(),
                    status: "pending".into(),
                }],
            },
            TodoProjectionEvent::ToolCall {
                call_id: "c1".into(),
                name: "todo_write".into(),
            },
            TodoProjectionEvent::Write {
                seq: 2,
                todos: vec![TodoItem {
                    content: "two".into(),
                    status: "completed".into(),
                }],
            },
            TodoProjectionEvent::PtcDispatchStart {
                sub_call_id: "c2".into(),
                name: "todo_write".into(),
            },
        ];
        let history = project_todo_history(&events);
        assert_eq!(
            history
                .get("c1")
                .and_then(|baseline| baseline.todos.as_ref())
                .expect("baseline")[0]
                .content,
            "one"
        );
        assert_eq!(
            history
                .get("c2")
                .and_then(|baseline| baseline.todos.as_ref())
                .expect("baseline")[0]
                .content,
            "two"
        );
    }

    #[test]
    fn reports_unavailable_baseline() {
        let model = todo_diff_model(
            &block(r#"[{"content":"task","status":"pending","activeForm":"working"}]"#),
            None,
            false,
            &translator(),
        )
        .expect("diff");
        assert_eq!(model.summary, None);
        assert_eq!(
            model.details.caption.as_deref(),
            Some("todo.diff.unavailable")
        );
    }
}
