//! Exact `plan-summary.ts` port: count a whole todo snapshot without hiding
//! parallel in-progress work.

use dsh_prelude::serde_json::Value;

/// One list item as unvalidated model JSON: either field may be absent or
/// mistyped because rejected calls retain their arguments verbatim.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PlanItemLike {
    /// Item content as raw JSON.
    pub content: Option<Value>,
    /// Item status as raw JSON.
    pub status: Option<Value>,
}

/// Counts plus the two halves of the one-line plan summary. They are kept
/// separate because the count suffix must not participate in row ellipsis.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PlanSummary {
    /// Completed items.
    pub done: usize,
    /// All items.
    pub total: usize,
    /// First usable in-progress content.
    pub active_content: Option<String>,
    /// Additional active items beyond the named first one.
    pub active_extra: usize,
}

/// Derive counts and the active summary exactly as the TypeScript row does.
pub fn plan_summary(todos: &[PlanItemLike]) -> PlanSummary {
    let active = todos
        .iter()
        .filter(|todo| todo.status.as_ref().and_then(Value::as_str) == Some("in_progress"))
        .collect::<Vec<_>>();
    let first = active.first().and_then(|todo| todo.content.as_ref());
    let named = first
        .and_then(Value::as_str)
        .filter(|content| !content.trim().is_empty());
    PlanSummary {
        done: todos
            .iter()
            .filter(|todo| todo.status.as_ref().and_then(Value::as_str) == Some("completed"))
            .count(),
        total: todos.len(),
        active_content: named.map(str::to_string),
        active_extra: if named.is_some() {
            active.len().saturating_sub(1)
        } else {
            0
        },
    }
}

impl PlanItemLike {
    /// Narrow one unvalidated JSON item. Objects of any shape are accepted;
    /// field semantics are handled by [`plan_summary`].
    pub fn from_value(value: &Value) -> Option<Self> {
        value.as_object()?;
        Some(Self {
            content: value.get("content").cloned(),
            status: value.get("status").cloned(),
        })
    }
}

#[cfg(test)]
mod tests {
    use dsh_prelude::serde_json::json;

    use super::*;

    fn item(content: Value, status: &str) -> PlanItemLike {
        PlanItemLike {
            content: Some(content),
            status: Some(Value::String(status.into())),
        }
    }

    #[test]
    fn counts_parallel_active_items_exactly() {
        let todos = vec![
            item(json!("搭骨架"), "completed"),
            item(json!("写组件"), "in_progress"),
            item(json!("跑后台构建"), "in_progress"),
            item(json!("读源码"), "in_progress"),
            item(json!("补测试"), "pending"),
        ];
        assert_eq!(
            plan_summary(&todos),
            PlanSummary {
                done: 1,
                total: 5,
                active_content: Some("写组件".into()),
                active_extra: 2,
            }
        );
    }

    #[test]
    fn unusable_first_active_content_drops_whole_active_clause() {
        let todos = vec![
            PlanItemLike {
                content: None,
                status: Some(Value::String("in_progress".into())),
            },
            item(json!("x"), "in_progress"),
        ];
        assert_eq!(
            plan_summary(&todos),
            PlanSummary {
                done: 0,
                total: 2,
                active_content: None,
                active_extra: 0,
            }
        );
    }
}
