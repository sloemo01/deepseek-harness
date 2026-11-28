use crate::{
    Cancellation, ContentBlock, Failure, FinishReason, HeaderReason, LlmRetryEvent,
    LlmRetryStartedEvent, ModelRequest, ModelRoute, PreparedModel, RequestHeader, StepPosition,
    StepTools, StreamChunk, TOOL_ABORTED_BEFORE_DISPATCH, ToolError, ToolOutcome, ToolRequest,
    ToolResult, TurnEndReason, TurnError, TurnEvent, TurnInput, TurnSession, WorkStage,
    assistant_stream::Attempt,
    lifecycle::{Progress, Services},
    retry_policy_key,
};
use dsh_core::{SessionSeq, events::Message, events::MessageRole, ids::MAX_SAFE_INTEGER};
use dsh_prelude::{futures::StreamExt, tokio};
use std::collections::HashSet;

pub(crate) async fn run_turn(
    services: &Services,
    progress: &mut Progress,
    turn: u64,
    input: TurnInput,
    signal: &Cancellation,
) -> Result<TurnEndReason, TurnError> {
    if let Some(reason) = signal.cause() {
        return Ok(TurnEndReason::Aborted { reason });
    }

    commit(services.session.as_ref(), TurnEvent::TurnStart { turn }).await?;
    progress.last_turn = turn;
    let mut driver = Driver {
        services,
        progress,
        signal,
        route: input.route,
    };
    let result = driver.steps(turn, input.messages).await;
    if result.as_ref().is_err_and(|error| error.session_failed()) {
        return result;
    }
    let reason = if let Some(reason) = signal.cause() {
        TurnEndReason::Aborted { reason }
    } else {
        match &result {
            Ok(reason) => reason.clone(),
            Err(error) => TurnEndReason::Error {
                error: error.failure().clone(),
            },
        }
    };
    let closed = commit(
        services.session.as_ref(),
        TurnEvent::TurnEnd {
            turn,
            reason: reason.clone(),
        },
    )
    .await
    .map(drop);
    combine(result.map(|_| reason), closed)
}

struct Driver<'a> {
    services: &'a Services,
    progress: &'a mut Progress,
    signal: &'a Cancellation,
    route: ModelRoute,
}

enum StepOutcome {
    Complete,
    Continue,
    MaxTokens,
}

impl Driver<'_> {
    async fn steps(
        &mut self,
        turn: u64,
        messages: Vec<Message>,
    ) -> Result<TurnEndReason, TurnError> {
        let mut messages = messages;
        let mut position = StepPosition { turn, step: 1 };
        if messages.is_empty() {
            messages = self
                .services
                .session
                .claim_step_input(position)
                .await
                .map_err(|failure| session_error("claim step input", failure))?;
            if messages.is_empty() {
                return Ok(TurnEndReason::Completed);
            }
        }
        let mut terminal = None;
        while self.signal.cause().is_none() {
            if messages.iter().any(|message| {
                !matches!(
                    message.role,
                    MessageRole::System | MessageRole::Developer | MessageRole::User
                )
            }) {
                return Err(work(
                    position,
                    WorkStage::StepAdmission,
                    Failure::new("INVALID_INPUT_ROLE", "invalid message role in turn input"),
                ));
            }
            let tools = self
                .services
                .tools
                .resolve(position, &self.route, self.signal)
                .await
                .map_err(|failure| work(position, WorkStage::ToolAdmission, failure))?;
            let result = self
                .enter_step(position, std::mem::take(&mut messages), tools.as_ref())
                .await;
            let disposal = tools
                .dispose()
                .await
                .map_err(|failure| work(position, WorkStage::ToolDisposal, failure));
            let outcome = combine(result, disposal)?;
            terminal = match outcome {
                StepOutcome::Complete if terminal != Some(TurnEndReason::MaxTokens) => {
                    Some(TurnEndReason::Completed)
                }
                StepOutcome::MaxTokens => Some(TurnEndReason::MaxTokens),
                StepOutcome::Continue if terminal != Some(TurnEndReason::MaxTokens) => None,
                _ => terminal,
            };
            if self.signal.cause().is_some() {
                return Ok(TurnEndReason::Completed);
            }
            if position.step == MAX_SAFE_INTEGER {
                return Err(work(
                    position,
                    WorkStage::StepAdmission,
                    Failure::new("STEP_LIMIT", "the next step exceeds the session limit"),
                ));
            }
            position.step += 1;
            messages = self
                .services
                .session
                .claim_step_input(position)
                .await
                .map_err(|failure| session_error("claim step input", failure))?;
            if terminal.is_some() && messages.is_empty() {
                return Ok(terminal.expect("terminal checked"));
            }
        }
        Ok(TurnEndReason::Completed)
    }

    async fn enter_step(
        &mut self,
        position: StepPosition,
        messages: Vec<Message>,
        tools: &dyn StepTools,
    ) -> Result<StepOutcome, TurnError> {
        if self.signal.cause().is_some() {
            return Ok(StepOutcome::Complete);
        }
        let session = self.services.session.as_ref();
        commit(session, TurnEvent::StepStart(position)).await?;
        let result = self.step(position, messages, tools).await;
        if result.as_ref().is_err_and(|error| error.session_failed()) {
            return result;
        }
        let closed = commit(session, TurnEvent::StepEnd(position))
            .await
            .map(drop);
        combine(result, closed)
    }

    async fn step(
        &mut self,
        position: StepPosition,
        messages: Vec<Message>,
        tools: &dyn StepTools,
    ) -> Result<StepOutcome, TurnError> {
        if self.signal.cause().is_some() {
            return Ok(StepOutcome::Complete);
        }
        let model = self
            .services
            .model
            .prepare(&self.route, self.signal)
            .await
            .map_err(|failure| work(position, WorkStage::Model, failure))?;
        if self.signal.cause().is_some() {
            return Ok(StepOutcome::Complete);
        }
        let effective = model.route();
        if effective.provider != self.route.provider
            || effective.model != self.route.model
            || (self.route.reasoning_effort.is_some()
                && effective.reasoning_effort != self.route.reasoning_effort)
        {
            return Err(work(
                position,
                WorkStage::Model,
                Failure::new(
                    "MODEL_ROUTE_CHANGED",
                    "model preparation changed the admitted route",
                ),
            ));
        }
        let session = self.services.session.as_ref();
        for message in messages {
            commit(session, TurnEvent::Input { position, message }).await?;
        }
        let header = RequestHeader {
            config: effective.clone(),
            tools: tools.definitions().to_vec(),
        };
        let previous = session
            .current_header()
            .await
            .map_err(|failure| session_error("current request header", failure))?;
        let reason = match previous {
            None => Some(HeaderReason::Initial),
            Some(_) if !self.progress.header_logged => Some(HeaderReason::Resume),
            Some(previous) if previous != header => Some(HeaderReason::Change),
            Some(_) => None,
        };
        if let Some(reason) = reason {
            commit(
                session,
                TurnEvent::RequestHeader {
                    header: header.clone(),
                    reason,
                },
            )
            .await?;
            self.progress.header_logged = true;
        }
        let messages = session
            .model_messages()
            .await
            .map_err(|failure| session_error("project model messages", failure))?;
        if self.signal.cause().is_some() {
            return Ok(StepOutcome::Complete);
        }
        self.model_step(
            ModelRequest {
                session_id: self.services.session_id.clone(),
                position,
                header,
                messages,
            },
            model,
            tools,
        )
        .await
    }

    async fn model_step(
        &mut self,
        request: ModelRequest,
        model: Box<dyn PreparedModel>,
        tools: &dyn StepTools,
    ) -> Result<StepOutcome, TurnError> {
        let session = self.services.session.as_ref();
        let position = request.position;
        let route = request.header.config.clone();
        let mut request = request;
        let mut prepared = Some(model);
        let mut previous_retries = 0_u64;
        let mut retry_id: Option<String> = None;
        loop {
            let model = match prepared.take() {
                Some(model) => model,
                None => self
                    .services
                    .model
                    .prepare(&route, self.signal)
                    .await
                    .map_err(|failure| work(position, WorkStage::Model, failure))?,
            };
            let mut stream = model
                .stream(request.clone(), self.signal.clone())
                .map_err(|failure| work(position, WorkStage::Model, failure))?;
            if self.signal.cause().is_some() {
                return Ok(StepOutcome::Complete);
            }
            let mut attempt =
                Attempt::start(&self.services.session_id, position, session, self.progress);
            let mut stream_failure = None;
            loop {
                let next = tokio::select! {
                    biased;
                    _ = self.signal.cancelled() => break,
                    next = stream.next() => next,
                };
                match next {
                    Some(Ok(chunk)) => {
                        if self.signal.cause().is_some() {
                            break;
                        }
                        let finished = matches!(chunk, StreamChunk::Finish { .. });
                        attempt.push(chunk, session, self.progress);
                        if finished {
                            break;
                        }
                    }
                    Some(Err(failure)) => {
                        stream_failure = Some(failure);
                        break;
                    }
                    None => break,
                }
            }
            drop(stream);
            let interrupted = self.signal.cause().is_some();
            let max_tokens = attempt.finish() == FinishReason::MaxTokens;
            let failure = stream_failure.or_else(|| match attempt.finish() {
                FinishReason::Aborted { ref failure } | FinishReason::Error { ref failure } => {
                    Some(failure.clone())
                }
                _ => None,
            });
            let provider_failure = failure.clone();
            let mut content = if interrupted || failure.is_none() {
                attempt.content(interrupted)
            } else {
                None
            };
            let mut calls = Vec::new();
            let mut ids = HashSet::new();
            if let Some(content) = &content {
                for block in &content.blocks {
                    if let ContentBlock::ToolCall(call) = block {
                        ids.insert(call.id.clone());
                        calls.push(call.clone());
                    }
                }
            }
            let duplicate_calls = ids.len() != calls.len();
            let result = if duplicate_calls {
                content = None;
                Err(work(
                    position,
                    WorkStage::Model,
                    Failure::new(
                        "DUPLICATE_TOOL_CALL_ID",
                        "the model reused a tool call identity",
                    ),
                ))
            } else {
                match failure {
                    Some(failure) => Err(work(position, WorkStage::Model, failure)),
                    None => Ok(()),
                }
            };
            let settlement = attempt
                .settle(session, self.progress, route.clone(), content)
                .await;
            if let Err(error) = combine(result, settlement) {
                let direct_provider_failure = match (&error, &provider_failure) {
                    (
                        TurnError::Work {
                            position: error_position,
                            stage: WorkStage::Model,
                            failure: actual,
                        },
                        Some(expected),
                    ) if *error_position == position && actual == expected && !duplicate_calls => {
                        Some(expected.clone())
                    }
                    _ => None,
                };
                if let Some(failure) = direct_provider_failure
                    && self.signal.cause().is_none()
                    && let Some(policy) = self.services.model.retry_policy(&route.provider)
                    && retry_permitted(&policy, &failure, previous_retries)
                    && let Some(delay_ms) = retry_delay(&policy, &failure, previous_retries + 1)
                {
                    previous_retries += 1;
                    let id = retry_id
                        .get_or_insert_with(|| dsh_prelude::uuid::Uuid::new_v4().to_string())
                        .clone();
                    let policy_key = retry_policy_key(&policy);
                    commit(
                        session,
                        TurnEvent::LlmRetry(LlmRetryEvent {
                            retry_id: id.clone(),
                            turn: position.turn,
                            step: position.step,
                            provider: route.provider.clone(),
                            mode: policy.mode().into(),
                            policy_key,
                            retry: previous_retries,
                            max_retries: policy.max_retries(),
                            delay_ms,
                            failure: failure.clone(),
                        }),
                    )
                    .await?;
                    if !cancellable_delay(delay_ms, self.signal).await {
                        return Ok(StepOutcome::Complete);
                    }
                    commit(
                        session,
                        TurnEvent::LlmRetryStarted(LlmRetryStartedEvent {
                            retry_id: id,
                            turn: position.turn,
                            step: position.step,
                            retry: previous_retries,
                        }),
                    )
                    .await?;
                    let messages = session
                        .model_messages()
                        .await
                        .map_err(|failure| session_error("project model messages", failure))?;
                    request = ModelRequest {
                        session_id: request.session_id.clone(),
                        position,
                        header: request.header.clone(),
                        messages,
                    };
                    continue;
                }
                return Err(error);
            }
            if max_tokens {
                return Ok(StepOutcome::MaxTokens);
            }
            if calls.is_empty() {
                return Ok(StepOutcome::Complete);
            }
            return self.run_tools(position, tools, &calls).await;
        }
    }

    async fn run_tools(
        &self,
        position: StepPosition,
        tools: &dyn StepTools,
        calls: &[ToolRequest],
    ) -> Result<StepOutcome, TurnError> {
        let session = self.services.session.as_ref();
        let mut concluded = false;
        for (index, call) in calls.iter().enumerate() {
            if self.signal.cause().is_some() {
                self.abort_before_dispatch(position, &calls[index..])
                    .await?;
                return Ok(StepOutcome::Complete);
            }
            let seq = commit(
                session,
                TurnEvent::ToolCall {
                    position,
                    call: call.clone(),
                },
            )
            .await?;
            let outcome = if self.signal.cause().is_some() {
                Ok(ToolOutcome::Failed(aborted_before_dispatch_error()))
            } else {
                tools.execute(call, self.signal).await
            };
            let result = match outcome {
                Ok(ToolOutcome::Success {
                    output,
                    concludes_turn,
                }) => {
                    concluded |= concludes_turn;
                    ToolResult::Output(output)
                }
                Ok(ToolOutcome::Failed(error)) => ToolResult::Error(error),
                Ok(ToolOutcome::Interrupted) if self.signal.cause().is_some() => {
                    self.recover_cancelled_tools(position, &calls[index..], Some(seq))
                        .await?;
                    return Ok(StepOutcome::Complete);
                }
                outcome => {
                    let failure = outcome.err().unwrap_or_else(unknown_tool_failure);
                    let error = work(position, WorkStage::ToolExecution, failure);
                    let recovery = self
                        .recover_tools(position, &calls[index..], Some(seq))
                        .await;
                    return combine(Err(error), recovery);
                }
            };
            commit(
                session,
                TurnEvent::ToolResult {
                    position,
                    call_id: call.id.clone(),
                    call_seq: Some(seq),
                    result,
                },
            )
            .await?;
        }
        Ok(if concluded {
            StepOutcome::Complete
        } else {
            StepOutcome::Continue
        })
    }

    async fn recover_cancelled_tools(
        &self,
        position: StepPosition,
        calls: &[ToolRequest],
        call_seq: Option<SessionSeq>,
    ) -> Result<(), TurnError> {
        let skip_from = if call_seq.is_some() { 1 } else { 0 };
        if let Some(call_seq) = call_seq {
            commit(
                self.services.session.as_ref(),
                TurnEvent::ToolResult {
                    position,
                    call_id: calls[0].id.clone(),
                    call_seq: Some(call_seq),
                    result: ToolResult::Error(unknown_tool_error()),
                },
            )
            .await?;
        }
        self.abort_before_dispatch(position, &calls[skip_from..])
            .await
    }

    async fn abort_before_dispatch(
        &self,
        position: StepPosition,
        calls: &[ToolRequest],
    ) -> Result<(), TurnError> {
        for call in calls {
            let call_seq = commit(
                self.services.session.as_ref(),
                TurnEvent::ToolCall {
                    position,
                    call: call.clone(),
                },
            )
            .await?;
            commit(
                self.services.session.as_ref(),
                TurnEvent::ToolResult {
                    position,
                    call_id: call.id.clone(),
                    call_seq: Some(call_seq),
                    result: ToolResult::Error(aborted_before_dispatch_error()),
                },
            )
            .await?;
        }
        Ok(())
    }

    async fn recover_tools(
        &self,
        position: StepPosition,
        calls: &[ToolRequest],
        mut call_seq: Option<SessionSeq>,
    ) -> Result<(), TurnError> {
        for call in calls {
            let call_seq = call_seq.take();
            let error = if call_seq.is_some() {
                unknown_tool_error()
            } else {
                tool_not_started_error()
            };
            commit(
                self.services.session.as_ref(),
                TurnEvent::ToolResult {
                    position,
                    call_id: call.id.clone(),
                    call_seq,
                    result: ToolResult::Error(error),
                },
            )
            .await?;
        }
        Ok(())
    }
}

fn retry_permitted(
    policy: &crate::RequestRetryPolicy,
    failure: &Failure,
    previous_retries: u64,
) -> bool {
    match policy {
        crate::RequestRetryPolicy::Always { .. } => true,
        crate::RequestRetryPolicy::Normal {
            max_retries,
            retryable_codes,
            ..
        } => {
            previous_retries < *max_retries
                && retryable_codes.iter().any(|code| code == &failure.code)
        }
    }
}

fn local_retry_delay(policy: &crate::RequestRetryPolicy, retry: u64) -> f64 {
    let (initial, max, jitter_ratio) = policy.backoff();
    let exponent = retry.saturating_sub(1).min(1024) as i32;
    let exponential = (initial * 2_f64.powi(exponent)).min(max);
    let jitter = 1.0 - jitter_ratio + 2.0 * jitter_ratio * rand::random::<f64>();
    (exponential * jitter).min(max)
}

fn retry_delay(policy: &crate::RequestRetryPolicy, failure: &Failure, retry: u64) -> Option<f64> {
    let (_, max_delay, _) = policy.backoff();
    let provider_delay = failure
        .provider
        .provider_retry_after_ms
        .map(|delay| delay as f64)
        .filter(|delay| delay.is_finite() && *delay > 0.0);
    match (policy, provider_delay) {
        (_, Some(delay)) if delay <= max_delay => Some(delay),
        (crate::RequestRetryPolicy::Normal { .. }, Some(_)) => None,
        _ => Some(local_retry_delay(policy, retry)),
    }
}

async fn cancellable_delay(delay_ms: f64, signal: &Cancellation) -> bool {
    if signal.cause().is_some() {
        return false;
    }
    let delay = if delay_ms <= 0.0 {
        std::time::Duration::ZERO
    } else {
        std::time::Duration::from_secs_f64(delay_ms / 1000.0)
    };
    tokio::select! {
        biased;
        _ = signal.cancelled() => false,
        _ = tokio::time::sleep(delay) => true,
    }
}

fn text_content(text: &str) -> Vec<dsh_prelude::serde_json::Value> {
    vec![dsh_prelude::serde_json::json!({ "type": "text", "text": text })]
}

fn recovery_error(name: &'static str, code: &'static str, text: &'static str) -> ToolError {
    ToolError::with_info(text, name, code, None, text_content(text))
}

fn aborted_before_dispatch_error() -> ToolError {
    ToolError::with_info(
        "tool call aborted before dispatch",
        "AbortError",
        TOOL_ABORTED_BEFORE_DISPATCH,
        None,
        text_content("Error: tool call aborted before dispatch"),
    )
}

fn unknown_tool_error() -> ToolError {
    recovery_error(
        "ToolOutcomeUnknownError",
        "TOOL_OUTCOME_UNKNOWN",
        "The tool call was interrupted after it was recorded, but no result was durably recorded. Its outcome is unknown. Decide whether to retry from the tool semantics: retry only if the operation is read-only or idempotent; if it may have side effects, first verify external state or ask the user. Do not retry blindly.",
    )
}

fn tool_not_started_error() -> ToolError {
    recovery_error(
        "ToolNotStartedError",
        "TOOL_NOT_STARTED",
        "The tool call was interrupted before the Harness recorded it as started. Retry it if it is still needed.",
    )
}

fn unknown_tool_failure() -> Failure {
    let mut failure = Failure::new(
        "TOOL_OUTCOME_UNKNOWN",
        "The tool call was interrupted after it was recorded, but no result was durably recorded. Its outcome is unknown. Decide whether to retry from the tool semantics: retry only if the operation is read-only or idempotent; if it may have side effects, first verify external state or ask the user. Do not retry blindly.",
    );
    failure.name = Some("ToolOutcomeUnknownError".into());
    failure
}

pub(crate) async fn commit(
    session: &dyn TurnSession,
    event: TurnEvent,
) -> Result<SessionSeq, TurnError> {
    let operation = event.kind();
    session
        .commit(event)
        .await
        .map_err(|failure| session_error(operation, failure))
}

fn session_error(operation: &'static str, failure: Failure) -> TurnError {
    TurnError::Session { operation, failure }
}

fn work(position: StepPosition, stage: WorkStage, failure: Failure) -> TurnError {
    TurnError::Work {
        position,
        stage,
        failure,
    }
}

fn combine<T>(
    primary: Result<T, TurnError>,
    settlement: Result<(), TurnError>,
) -> Result<T, TurnError> {
    match (primary, settlement) {
        (Err(primary), Err(settlement)) => Err(TurnError::Settlement {
            primary: Box::new(primary),
            settlement: Box::new(settlement),
        }),
        (primary, Ok(())) => primary,
        (Ok(_), Err(error)) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RequestRetryPolicy;

    fn normal_policy(max_retries: u64) -> RequestRetryPolicy {
        RequestRetryPolicy::Normal {
            max_retries,
            retryable_codes: vec!["RATE_LIMIT".into(), "SERVER".into()],
            initial_delay_ms: 500.0,
            max_delay_ms: 10_000.0,
            jitter_ratio: 0.0,
        }
    }

    #[test]
    fn policy_key_matches_oracle_normal_shape_and_sorted_codes() {
        assert_eq!(
            retry_policy_key(&normal_policy(2)),
            r#"["normal",2,["RATE_LIMIT","SERVER"],500,10000,0]"#
        );
        assert_eq!(
            retry_policy_key(&RequestRetryPolicy::Always {
                initial_delay_ms: 500.0,
                max_delay_ms: 10_000.0,
                jitter_ratio: 0.1,
            }),
            r#"["always",500,10000,0.1]"#
        );
    }

    #[test]
    fn normal_policy_enforces_retryable_codes_and_bounded_budget() {
        let policy = normal_policy(2);
        let retryable = Failure::new("RATE_LIMIT", "retryable");
        let permanent = Failure::new("AUTH", "permanent");
        assert!(retry_permitted(&policy, &retryable, 0));
        assert!(retry_permitted(&policy, &retryable, 1));
        assert!(!retry_permitted(&policy, &retryable, 2));
        assert!(!retry_permitted(&policy, &permanent, 0));
    }

    #[test]
    fn retry_after_matrix_matches_oracle_normal_and_always_modes() {
        let normal = normal_policy(2);
        let always = RequestRetryPolicy::Always {
            initial_delay_ms: 500.0,
            max_delay_ms: 10_000.0,
            jitter_ratio: 0.0,
        };
        let mut within = Failure::new("RATE_LIMIT", "retryable");
        within.provider.provider_retry_after_ms = Some(250);
        assert_eq!(retry_delay(&normal, &within, 1), Some(250.0));
        assert_eq!(retry_delay(&always, &within, 1), Some(250.0));

        let mut over_cap = Failure::new("RATE_LIMIT", "retryable");
        over_cap.provider.provider_retry_after_ms = Some(20_000);
        assert_eq!(retry_delay(&normal, &over_cap, 1), None);
        assert_eq!(retry_delay(&always, &over_cap, 1), Some(500.0));
    }

    #[test]
    fn retry_event_serializes_oracle_camel_case_shape() {
        let retry = crate::LlmRetryEvent {
            retry_id: "retry-id".into(),
            turn: 1,
            step: 2,
            provider: "fixture".into(),
            mode: "normal".into(),
            policy_key: "policy".into(),
            retry: 1,
            max_retries: Some(2),
            delay_ms: 1.5,
            failure: Failure::new("RATE_LIMIT", "slow down"),
        };
        let value = dsh_prelude::serde_json::to_value(&retry).unwrap();
        assert_eq!(value["retryId"], "retry-id");
        assert_eq!(value["policyKey"], "policy");
        assert_eq!(value["maxRetries"], 2);
        assert_eq!(value["delayMs"], 1.5);
        assert_eq!(value["failure"]["code"], "RATE_LIMIT");
    }
}
