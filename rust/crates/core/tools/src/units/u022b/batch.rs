//! Model-ordered scheduling for one assistant step's tool calls.
//!
//! Ported from `packages/core/tools/src/batch.ts`: exclusive calls form
//! barriers, concurrency-safe calls use a bounded rolling pool, dispatch may
//! overlap, and policy/results/deferred context commit in model order. Abort
//! drains started calls and records synthetic skipped-call results.

use std::fmt;
use std::sync::Arc;

use dsh_core_agent::Agent;
use dsh_llm_llm::units::u085b::{ToolResultMessageInput, create_tool_result_message};
use dsh_prelude::anyhow;
use dsh_prelude::serde_json::{Value, json};
use dsh_prelude::tokio::task::JoinSet;

use super::contracts::{
    ResolvedToolSet, ToolCallBlock, ToolExecutionInput, ToolExecutionMode, ToolExecutionResult,
    ToolRunContext, ToolSignal, UserMessage,
};
use super::pipeline::{
    ScheduledToolDispatch, ScheduledToolPreparation, ToolExecutionPipeline,
    tool_aborted_before_dispatch_result,
};

/// Committed model step receiving root call/result events.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ToolBatchLog {
    pub turn: u64,
    pub step: u64,
}

/// Raw model calls with optional Agent ownership and model-step logging.
pub struct ToolBatchInput {
    pub calls: Vec<ToolCallBlock>,
    pub signal: ToolSignal,
    pub max_parallel_tool_calls: Option<usize>,
    pub agent: Option<Arc<Agent>>,
    pub tool_set: Option<ResolvedToolSet>,
    pub log: Option<ToolBatchLog>,
}

impl ToolBatchInput {
    pub fn new(calls: Vec<ToolCallBlock>, signal: ToolSignal) -> Self {
        Self {
            calls,
            signal,
            max_parallel_tool_calls: None,
            agent: None,
            tool_set: None,
            log: None,
        }
    }
}

/// One settled result correlated with its original model call.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolCallResult {
    pub call_id: String,
    pub result: ToolExecutionResult,
}

/// Model-ordered outcomes and context accepted for the next step.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolBatchResult {
    pub results: Vec<ToolCallResult>,
    pub additional_contexts: Vec<UserMessage>,
    pub concluded: bool,
}

/// A drained batch failed internally; only the included results committed.
pub struct ToolBatchExecutionError {
    pub cause: anyhow::Error,
    pub partial: ToolBatchResult,
}

impl fmt::Debug for ToolBatchExecutionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ToolBatchExecutionError")
            .field("cause", &self.cause)
            .field("partial", &self.partial)
            .finish()
    }
}

impl fmt::Display for ToolBatchExecutionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Tool batch execution failed")
    }
}

impl std::error::Error for ToolBatchExecutionError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(self.cause.as_ref())
    }
}

/// Complete batch execution failure surface. An invalid explicit concurrency
/// override rejects before any work, matching the oracle's RangeError path;
/// internal failures carry the drained partial settlement.
pub enum ToolBatchError {
    InvalidMaxParallelToolCalls,
    Execution(ToolBatchExecutionError),
}

impl fmt::Debug for ToolBatchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidMaxParallelToolCalls => f.write_str("InvalidMaxParallelToolCalls"),
            Self::Execution(error) => error.fmt(f),
        }
    }
}

impl fmt::Display for ToolBatchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidMaxParallelToolCalls => {
                f.write_str("maxParallelToolCalls must be a positive integer")
            }
            Self::Execution(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for ToolBatchError {}

struct PlannedCall {
    block: ToolCallBlock,
    exec: ToolExecutionInput,
}

struct Slot {
    exec: ToolRunContext,
    outcome: ScheduledToolDispatch,
}

struct GroupOutcome {
    consumed: usize,
    aborted: bool,
    concluded: bool,
}

type DispatchJoinSet = JoinSet<(usize, ToolRunContext, ScheduledToolDispatch)>;

/// Execute raw calls with ordered policy and results around overlapping tool
/// bodies. `max_parallel` supplies the executor's current validated limit when
/// the input carries no override.
pub async fn execute_tool_batch(
    input: ToolBatchInput,
    pipeline: Arc<ToolExecutionPipeline>,
    max_parallel: impl Fn() -> usize,
) -> Result<ToolBatchResult, ToolBatchError> {
    if input.max_parallel_tool_calls == Some(0) {
        return Err(ToolBatchError::InvalidMaxParallelToolCalls);
    }

    let mut settlement = BatchSettlement::new(&input);
    let planned = input
        .calls
        .iter()
        .map(|block| PlannedCall {
            block: block.clone(),
            exec: ToolExecutionInput {
                call_id: block.id.clone(),
                root_call_id: None,
                name: block.name.clone(),
                schema: None,
                arguments: parse_arguments(&block.arguments),
                agent: input.agent.clone(),
                tool_set: input.tool_set.clone(),
                parent: None,
                signal: input.signal.clone(),
            },
        })
        .collect::<Vec<_>>();

    let mut next = 0;
    let mut concluded = false;
    while next < planned.len() {
        let first = &planned[next];
        let mode = pipeline.execution_mode(&first.exec);
        let end = if mode == ToolExecutionMode::Parallel {
            planned.len()
        } else {
            next + 1
        };
        let limit = input.max_parallel_tool_calls.unwrap_or_else(&max_parallel);
        let outcome = if limit == 0 {
            Err(anyhow::anyhow!(
                "tool executor maxParallel must be a positive integer"
            ))
        } else {
            run_group(
                pipeline.clone(),
                &mut settlement,
                limit,
                &planned[next..end],
                mode,
                &input.signal,
            )
            .await
        };
        let outcome = match outcome {
            Ok(outcome) => outcome,
            Err(cause) => {
                return Err(ToolBatchError::Execution(ToolBatchExecutionError {
                    cause,
                    partial: settlement.result(concluded),
                }));
            }
        };
        next += outcome.consumed;
        concluded |= outcome.concluded;
        if outcome.aborted {
            for call in &planned[next..] {
                if let Err(cause) = settlement.skip(&call.block) {
                    return Err(ToolBatchError::Execution(ToolBatchExecutionError {
                        cause,
                        partial: settlement.result(concluded),
                    }));
                }
            }
            return Ok(settlement.result(concluded));
        }
    }
    Ok(settlement.result(concluded))
}

/// Parse model arguments, preserving invalid JSON as text and mapping empty
/// input to `{}`, exactly as the oracle scheduler does before tool-owned
/// argument validation.
fn parse_arguments(raw: &str) -> Value {
    if raw.is_empty() {
        return json!({});
    }
    dsh_prelude::serde_json::from_str(raw).unwrap_or_else(|_| Value::String(raw.to_owned()))
}

async fn drain_join_set(in_flight: &mut DispatchJoinSet) {
    while in_flight.join_next().await.is_some() {}
}

async fn commit_ready(
    pipeline: &Arc<ToolExecutionPipeline>,
    settlement: &mut BatchSettlement<'_>,
    group: &[PlannedCall],
    slots: &mut [Option<Slot>],
    call_seqs: &[Option<u64>],
    committed: &mut usize,
    concluded: &mut bool,
) -> Result<(), anyhow::Error> {
    while *committed < group.len() {
        let Some(slot) = slots[*committed].take() else {
            break;
        };
        let call = &group[*committed];
        let result = pipeline.complete(slot.exec, slot.outcome).await;
        *concluded |= result.concludes_turn == Some(true);
        settlement.commit(&call.block, result, call_seqs[*committed])?;
        *committed += 1;
    }
    Ok(())
}

async fn start_call(
    pipeline: &Arc<ToolExecutionPipeline>,
    settlement: &mut BatchSettlement<'_>,
    group: &[PlannedCall],
    index: usize,
    slots: &mut [Option<Slot>],
    call_seqs: &mut [Option<u64>],
    started: &mut usize,
    in_flight: &mut DispatchJoinSet,
) -> Result<(), anyhow::Error> {
    let call = &group[index];
    call_seqs[index] = settlement.start(&call.block)?;
    *started += 1;
    match pipeline.prepare(call.exec.clone()).await {
        ScheduledToolPreparation::Dispatch { exec } => {
            let task_pipeline = pipeline.clone();
            let task_exec = exec.clone();
            in_flight.spawn(async move {
                let outcome = task_pipeline.dispatch(task_exec.clone()).await;
                (index, task_exec, outcome)
            });
        }
        ScheduledToolPreparation::PostResult { exec, result } => {
            slots[index] = Some(Slot {
                exec,
                outcome: ScheduledToolDispatch::PostResult { result },
            });
        }
        ScheduledToolPreparation::FinalResult { exec, result } => {
            slots[index] = Some(Slot {
                exec,
                outcome: ScheduledToolDispatch::FinalResult { result },
            });
        }
    }
    Ok(())
}

/// Run one exclusive barrier or parallel pool. Later calls are reclassified
/// before start; an exclusive reclassification waits for the pool to drain and
/// remains for the caller's next barrier.
async fn run_group(
    pipeline: Arc<ToolExecutionPipeline>,
    settlement: &mut BatchSettlement<'_>,
    max_parallel_tool_calls: usize,
    group: &[PlannedCall],
    mode: ToolExecutionMode,
    signal: &ToolSignal,
) -> Result<GroupOutcome, anyhow::Error> {
    let mut slots = Vec::new();
    slots.resize_with(group.len(), || None);
    let mut call_seqs = vec![None; group.len()];
    let mut next_to_start = 0;
    let mut committed = 0;
    let mut started = 0;
    let mut aborted = signal.aborted();
    let mut concluded = false;
    let mut in_flight = DispatchJoinSet::new();

    macro_rules! try_draining {
        ($operation:expr) => {
            match $operation {
                Ok(value) => value,
                Err(error) => {
                    drain_join_set(&mut in_flight).await;
                    return Err(error);
                }
            }
        };
    }

    macro_rules! fill_pool {
        () => {{
            while !aborted
                && next_to_start < group.len()
                && in_flight.len() < max_parallel_tool_calls
            {
                if next_to_start > 0
                    && mode == ToolExecutionMode::Parallel
                    && pipeline.execution_mode(&group[next_to_start].exec)
                        != ToolExecutionMode::Parallel
                {
                    break;
                }
                try_draining!(
                    start_call(
                        &pipeline,
                        settlement,
                        group,
                        next_to_start,
                        &mut slots,
                        &mut call_seqs,
                        &mut started,
                        &mut in_flight,
                    )
                    .await
                );
                next_to_start += 1;
                try_draining!(
                    commit_ready(
                        &pipeline,
                        settlement,
                        group,
                        &mut slots,
                        &call_seqs,
                        &mut committed,
                        &mut concluded,
                    )
                    .await
                );
                if signal.aborted() {
                    aborted = true;
                }
            }
        }};
    }

    fill_pool!();
    while !in_flight.is_empty() {
        let Some(joined) = in_flight.join_next().await else {
            break;
        };
        match joined {
            Ok((index, exec, outcome)) => {
                slots[index] = Some(Slot { exec, outcome });
            }
            Err(error) => {
                drain_join_set(&mut in_flight).await;
                return Err(anyhow::Error::new(error));
            }
        }
        try_draining!(
            commit_ready(
                &pipeline,
                settlement,
                group,
                &mut slots,
                &call_seqs,
                &mut committed,
                &mut concluded,
            )
            .await
        );
        if signal.aborted() {
            aborted = true;
        }
        fill_pool!();
    }

    if committed != started {
        return Err(anyhow::anyhow!(
            "tool-call scheduler: uncommitted settled calls"
        ));
    }
    if aborted {
        for call in &group[started.min(group.len())..] {
            try_draining!(settlement.skip(&call.block));
        }
        return Ok(GroupOutcome {
            consumed: group.len(),
            aborted: true,
            concluded,
        });
    }
    Ok(GroupOutcome {
        consumed: started,
        aborted: false,
        concluded,
    })
}

struct BatchSettlement<'a> {
    input: &'a ToolBatchInput,
    results: Vec<ToolCallResult>,
    contexts: Vec<UserMessage>,
}

impl<'a> BatchSettlement<'a> {
    fn new(input: &'a ToolBatchInput) -> Self {
        Self {
            input,
            results: Vec::new(),
            contexts: Vec::new(),
        }
    }

    fn start(&self, block: &ToolCallBlock) -> Result<Option<u64>, anyhow::Error> {
        let Some(log) = self.input.log else {
            return Ok(None);
        };
        let agent = self
            .input
            .agent
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("tool batch logging requires an owning agent"))?;
        let event = agent
            .append_event(
                "tool/call",
                json!({
                    "turn": log.turn,
                    "step": log.step,
                    "callId": block.id,
                    "name": block.name,
                    "arguments": block.arguments,
                }),
            )
            .map_err(|error| anyhow::anyhow!(error.to_string()))?;
        Ok(Some(event.seq.get()))
    }

    fn commit(
        &mut self,
        block: &ToolCallBlock,
        mut result: ToolExecutionResult,
        call_seq: Option<u64>,
    ) -> Result<(), anyhow::Error> {
        if let Some(log) = self.input.log {
            let agent =
                self.input.agent.as_ref().ok_or_else(|| {
                    anyhow::anyhow!("tool batch logging requires an owning agent")
                })?;
            let message = create_tool_result_message(ToolResultMessageInput {
                call_id: block.id.clone(),
                content: result.content.clone(),
                is_error: result.is_error,
            });
            let mut data = json!({
                "turn": log.turn,
                "step": log.step,
                "message": message,
            });
            if let Some(info) = result.error.as_ref().and_then(|error| error.info.as_ref()) {
                data["error"] = json!(info);
            }
            if let Some(meta) = &result.meta {
                data["meta"] = meta.clone();
            }
            agent
                .append_surface_event(
                    "tool/result",
                    data,
                    json!("append"),
                    Some(json!([call_seq.ok_or_else(|| {
                        anyhow::anyhow!("tool batch result logging requires a tool/call seq")
                    })?])),
                )
                .map_err(|error| anyhow::anyhow!(error.to_string()))?;
        }
        let additional_contexts = std::mem::take(&mut result.additional_contexts);
        self.results.push(ToolCallResult {
            call_id: block.id.clone(),
            result,
        });
        self.contexts.extend(additional_contexts);
        Ok(())
    }

    fn skip(&mut self, block: &ToolCallBlock) -> Result<(), anyhow::Error> {
        let call_seq = self.start(block)?;
        self.commit(block, tool_aborted_before_dispatch_result(None), call_seq)
    }

    fn result(&self, concluded: bool) -> ToolBatchResult {
        ToolBatchResult {
            results: self.results.clone(),
            additional_contexts: self.contexts.clone(),
            concluded: concluded
                || self
                    .results
                    .iter()
                    .any(|result| result.result.concludes_turn == Some(true)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u022b::{
        ContentBlock, DefineToolOptions, ExecuteFn, HarnessError, IsConcurrencySafeFn,
        TOOL_ABORTED_BEFORE_DISPATCH, define_tool,
    };
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    fn sleeping_tool(
        name: &str,
        delay_ms: u64,
        concurrency_safe: bool,
    ) -> (Arc<crate::units::u022b::ToolDefinition>, Arc<AtomicUsize>) {
        let active = Arc::new(AtomicUsize::new(0));
        let max_active = Arc::new(AtomicUsize::new(0));
        let execute_active = active.clone();
        let execute_max = max_active.clone();
        let execute_name = name.to_owned();
        let execute: Arc<ExecuteFn> = Arc::new(move |args, _exec| {
            let active = execute_active.clone();
            let max_active = execute_max.clone();
            let name = execute_name.clone();
            Box::pin(async move {
                let current = active.fetch_add(1, Ordering::SeqCst) + 1;
                max_active.fetch_max(current, Ordering::SeqCst);
                dsh_prelude::tokio::time::sleep(Duration::from_millis(delay_ms)).await;
                active.fetch_sub(1, Ordering::SeqCst);
                Ok(json!(format!("{}:{}", name, args)))
            })
        });
        let concurrency_check: Option<Arc<IsConcurrencySafeFn>> =
            concurrency_safe.then(|| Arc::new(|_: &Value| true) as Arc<IsConcurrencySafeFn>);
        let definition = define_tool(DefineToolOptions {
            name: name.into(),
            description: name.into(),
            parameters: json!({}),
            output_schema: json!({"type":"string"}),
            render: Arc::new(|_args, value| {
                Ok(vec![ContentBlock::text_block(
                    value.as_str().unwrap_or_default().to_owned(),
                )])
            }),
            presentation_meta: None,
            defer_loading: None,
            timeout_ms: None,
            is_concurrency_safe: concurrency_check,
            execute,
            project_content: None,
            finalize_content: None,
            present_call: None,
            present_result: None,
        })
        .expect("sleeping tool");
        (Arc::new(definition), max_active)
    }

    fn batch_pipeline(
        tool: Arc<crate::units::u022b::ToolDefinition>,
    ) -> Arc<ToolExecutionPipeline> {
        Arc::new(ToolExecutionPipeline::new(ResolvedToolSet::new([tool])))
    }

    #[dsh_prelude::tokio::test]
    async fn parallel_calls_overlap_but_results_stay_model_ordered() {
        let (tool, max_active) = sleeping_tool("sleep", 40, true);
        let pipeline = batch_pipeline(tool);
        let input = ToolBatchInput::new(
            vec![
                ToolCallBlock::new("first", "sleep", "{\"label\":\"first\"}"),
                ToolCallBlock::new("second", "sleep", "{\"label\":\"second\"}"),
            ],
            ToolSignal::new(),
        );

        let result = execute_tool_batch(input, pipeline, || 2)
            .await
            .expect("batch succeeds");

        assert_eq!(result.results.len(), 2);
        assert_eq!(result.results[0].call_id, "first");
        assert_eq!(result.results[1].call_id, "second");
        assert!(result.results.iter().all(|entry| !entry.result.is_error));
        assert_eq!(max_active.load(Ordering::SeqCst), 2);
    }

    #[dsh_prelude::tokio::test]
    async fn aborted_batch_records_skipped_calls_before_dispatch() {
        let (tool, _) = sleeping_tool("sleep", 1, true);
        let pipeline = batch_pipeline(tool);
        let signal = ToolSignal::new_aborted(HarnessError::abort("stop", "ABORTED"));
        let input = ToolBatchInput::new(
            vec![
                ToolCallBlock::new("first", "sleep", "{}"),
                ToolCallBlock::new("second", "sleep", "{}"),
            ],
            signal,
        );

        let result = execute_tool_batch(input, pipeline, || 2)
            .await
            .expect("abort still settles synthetic results");

        assert_eq!(result.results.len(), 2);
        assert!(result.results.iter().all(|entry| {
            entry
                .result
                .error
                .as_ref()
                .and_then(|error| error.info.as_ref())
                .map(|info| info.code.as_str())
                == Some(TOOL_ABORTED_BEFORE_DISPATCH)
        }));
    }

    #[dsh_prelude::tokio::test]
    async fn exclusive_call_waits_for_parallel_pool_before_starting() {
        let events = Arc::new(std::sync::Mutex::new(Vec::<(String, String)>::new()));
        let event_tool = |name: &str, safe: bool| {
            let tool_events = events.clone();
            let event_name = name.to_owned();
            let execute: Arc<ExecuteFn> = Arc::new(move |args, _exec| {
                let events = tool_events.clone();
                let fallback_name = event_name.clone();
                let name = args
                    .get("label")
                    .and_then(Value::as_str)
                    .unwrap_or(&fallback_name)
                    .to_owned();
                Box::pin(async move {
                    events
                        .lock()
                        .expect("events")
                        .push((name.clone(), "start".into()));
                    dsh_prelude::tokio::time::sleep(Duration::from_millis(10)).await;
                    events
                        .lock()
                        .expect("events")
                        .push((name.clone(), "end".into()));
                    Ok(json!(name))
                })
            });
            Arc::new(
                define_tool(DefineToolOptions {
                    name: name.into(),
                    description: name.into(),
                    parameters: json!({}),
                    output_schema: json!({"type":"string"}),
                    render: Arc::new(|_args, value| {
                        Ok(vec![ContentBlock::text_block(
                            value.as_str().unwrap_or_default().to_owned(),
                        )])
                    }),
                    presentation_meta: None,
                    defer_loading: None,
                    timeout_ms: None,
                    is_concurrency_safe: safe
                        .then(|| Arc::new(|_: &Value| true) as Arc<IsConcurrencySafeFn>),
                    execute,
                    project_content: None,
                    finalize_content: None,
                    present_call: None,
                    present_result: None,
                })
                .expect("event tool"),
            )
        };
        let parallel = event_tool("parallel", true);
        let exclusive = event_tool("exclusive", false);
        let pipeline = Arc::new(ToolExecutionPipeline::new(ResolvedToolSet::new([
            parallel, exclusive,
        ])));
        let input = ToolBatchInput::new(
            vec![
                ToolCallBlock::new("p1", "parallel", "{\"label\":\"p1\"}"),
                ToolCallBlock::new("p2", "parallel", "{\"label\":\"p2\"}"),
                ToolCallBlock::new("x", "exclusive", "{\"label\":\"x\"}"),
                ToolCallBlock::new("p3", "parallel", "{\"label\":\"p3\"}"),
            ],
            ToolSignal::new(),
        );

        execute_tool_batch(input, pipeline, || 2)
            .await
            .expect("barrier batch succeeds");
        let events = events.lock().expect("events").clone();
        let position = |name: &str, event: &str| {
            events
                .iter()
                .position(|entry| entry == &(name.to_owned(), event.to_owned()))
                .expect("event exists")
        };
        assert!(position("x", "start") > position("p1", "end"));
        assert!(position("x", "start") > position("p2", "end"));
        assert!(position("p3", "start") > position("x", "end"));
    }

    #[dsh_prelude::tokio::test]
    async fn abort_during_first_body_stops_replenishment_and_skips_unstarted_calls() {
        let trigger = ToolSignal::new();
        let execute_trigger = trigger.clone();
        let execute: Arc<ExecuteFn> = Arc::new(move |_args, _exec| {
            let trigger = execute_trigger.clone();
            Box::pin(async move {
                trigger.abort(HarnessError::abort("stop", "ABORTED"));
                Ok(json!("settled"))
            })
        });
        let tool = Arc::new(
            define_tool(DefineToolOptions {
                name: "aborting".into(),
                description: "aborting".into(),
                parameters: json!({}),
                output_schema: json!({"type":"string"}),
                render: Arc::new(|_args, value| {
                    Ok(vec![ContentBlock::text_block(
                        value.as_str().unwrap_or_default().to_owned(),
                    )])
                }),
                presentation_meta: None,
                defer_loading: None,
                timeout_ms: None,
                is_concurrency_safe: Some(Arc::new(|_: &Value| true)),
                execute,
                project_content: None,
                finalize_content: None,
                present_call: None,
                present_result: None,
            })
            .expect("aborting tool"),
        );
        let pipeline = batch_pipeline(tool);
        let input = ToolBatchInput::new(
            vec![
                ToolCallBlock::new("started", "aborting", "{}"),
                ToolCallBlock::new("skipped", "aborting", "{}"),
            ],
            trigger,
        );

        let result = execute_tool_batch(input, pipeline, || 1)
            .await
            .expect("abort settles started and skipped calls");
        let codes = result
            .results
            .iter()
            .map(|entry| {
                entry
                    .result
                    .error
                    .as_ref()
                    .and_then(|error| error.info.as_ref())
                    .map(|info| info.code.as_str())
            })
            .collect::<Vec<_>>();
        assert_eq!(
            codes,
            vec![
                Some(crate::units::u022b::TOOL_ABORTED),
                Some(TOOL_ABORTED_BEFORE_DISPATCH),
            ]
        );
    }

    #[dsh_prelude::tokio::test]
    async fn malformed_json_reaches_tool_argument_validation_as_text() {
        let (tool, _) = sleeping_tool("sleep", 1, true);
        let pipeline = batch_pipeline(tool);
        let input = ToolBatchInput::new(
            vec![ToolCallBlock::new("bad", "sleep", "not json")],
            ToolSignal::new(),
        );

        let result = execute_tool_batch(input, pipeline, || 1)
            .await
            .expect("tool failure is a result");
        let failure = result.results[0]
            .result
            .error
            .as_ref()
            .expect("invalid args failure");
        assert_eq!(
            failure.info.as_ref().map(|info| info.code.as_str()),
            Some("INVALID_ARGS")
        );
    }
}
