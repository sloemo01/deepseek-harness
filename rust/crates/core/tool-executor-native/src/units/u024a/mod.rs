//! Native tool executor plugin for the mounting Agent, preset, or deployment scope.
//!
//! Ported from `packages/core/tool-executor-native/src/index.ts`.

use std::sync::Arc;

use dsh_prelude::async_trait;
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;

/// Cordis plugin name.
pub const PLUGIN_NAME: &str = "native-tool-executor";

/// Default maximum parallel tool calls per batch when no override is configured.
pub const DEFAULT_MAX_PARALLEL_TOOL_CALLS: usize = 10;

/// Minimal model-facing tool schema projected for native execution.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct ProjectedToolSchema {
    pub name: String,
    pub description: String,
    pub parameters: Value,
}

/// Model-visible tool input produced by `NativeToolExecutor::describe`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct NativeToolModelInput {
    pub schemas: Vec<ProjectedToolSchema>,
}

/// One pending model tool call submitted to the native executor.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct PendingToolCall {
    pub id: String,
    pub name: String,
    pub arguments: String,
    #[serde(default)]
    pub exclusive: bool,
}

/// One settled tool call outcome in model order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SettledToolCall {
    pub call_id: String,
    pub name: String,
    pub is_error: bool,
    pub content: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_code: Option<String>,
    #[serde(default)]
    pub conclude_turn: bool,
}

/// Narrow facade for executing a single tool call through the owning tool pipeline.
#[async_trait]
pub trait SingleToolRunner: Send + Sync {
    async fn run_call(&self, call: &PendingToolCall) -> SettledToolCall;
}

/// Executes visible capabilities directly and preserves model-order batch settlement
/// with parallel rolling pool and exclusive barrier semantics.
pub struct NativeToolExecutor {
    runner: Arc<dyn SingleToolRunner>,
    default_max_parallel: usize,
}

impl NativeToolExecutor {
    pub fn new(runner: Arc<dyn SingleToolRunner>, default_max_parallel: usize) -> Self {
        Self {
            runner,
            default_max_parallel: default_max_parallel.max(1),
        }
    }

    pub fn describe(&self, schemas: &[ProjectedToolSchema]) -> NativeToolModelInput {
        NativeToolModelInput {
            schemas: schemas.to_vec(),
        }
    }

    /// Execute a batch of tool calls with exclusive calls acting as barriers
    /// and parallel calls running in a bounded rolling pool, returning results
    /// in exact input (model) order.
    pub async fn execute_batch(
        &self,
        calls: &[PendingToolCall],
        max_parallel_override: Option<usize>,
    ) -> Vec<SettledToolCall> {
        let limit = max_parallel_override
            .unwrap_or(self.default_max_parallel)
            .max(1);
        let mut results: Vec<Option<SettledToolCall>> = vec![None; calls.len()];
        let mut idx = 0;

        while idx < calls.len() {
            if calls[idx].exclusive || limit == 1 {
                results[idx] = Some(self.runner.run_call(&calls[idx]).await);
                idx += 1;
                continue;
            }

            // Collect maximal contiguous run of parallel calls before next exclusive barrier.
            let start = idx;
            while idx < calls.len() && !calls[idx].exclusive {
                idx += 1;
            }
            let semaphore = Arc::new(dsh_prelude::tokio::sync::Semaphore::new(limit));
            let mut handles = Vec::with_capacity(idx - start);
            for pos in start..idx {
                let permit = semaphore
                    .clone()
                    .acquire_owned()
                    .await
                    .expect("semaphore closed");
                let runner = self.runner.clone();
                let call = calls[pos].clone();
                handles.push((
                    pos,
                    dsh_prelude::tokio::spawn(async move {
                        let _permit = permit;
                        runner.run_call(&call).await
                    }),
                ));
            }
            for (pos, handle) in handles {
                results[pos] = Some(handle.await.expect("tool call task panicked"));
            }
        }

        results
            .into_iter()
            .map(|r| r.expect("all calls settled"))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    struct EchoRunner;

    #[async_trait]
    impl SingleToolRunner for EchoRunner {
        async fn run_call(&self, call: &PendingToolCall) -> SettledToolCall {
            SettledToolCall {
                call_id: call.id.clone(),
                name: call.name.clone(),
                is_error: false,
                content: json!({ "echo": call.arguments }),
                error_code: None,
                conclude_turn: false,
            }
        }
    }

    #[test]
    fn preserves_model_order_across_parallel_and_exclusive_barriers() {
        let rt = dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let exec =
                NativeToolExecutor::new(Arc::new(EchoRunner), DEFAULT_MAX_PARALLEL_TOOL_CALLS);
            let calls = vec![
                PendingToolCall {
                    id: "c1".into(),
                    name: "read".into(),
                    arguments: "1".into(),
                    exclusive: false,
                },
                PendingToolCall {
                    id: "c2".into(),
                    name: "read".into(),
                    arguments: "2".into(),
                    exclusive: false,
                },
                PendingToolCall {
                    id: "c3".into(),
                    name: "write".into(),
                    arguments: "3".into(),
                    exclusive: true,
                },
                PendingToolCall {
                    id: "c4".into(),
                    name: "read".into(),
                    arguments: "4".into(),
                    exclusive: false,
                },
            ];
            let out = exec.execute_batch(&calls, Some(2)).await;
            let ids: Vec<&str> = out.iter().map(|r| r.call_id.as_str()).collect();
            assert_eq!(ids, vec!["c1", "c2", "c3", "c4"]);
        });
    }
}
