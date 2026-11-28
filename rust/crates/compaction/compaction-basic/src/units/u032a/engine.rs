//! Dependency-light compaction backend policy and entry points.

use std::{collections::HashMap, future::Future, pin::Pin, sync::Arc};

use async_trait::async_trait;
use serde_json::Value;

use super::config::{
    TargetPressureConfigError, resolve_compact_spec, resolve_config, resolve_target_policy,
};
use super::region::{
    CompactionError, CompactionResult, CompactionSummarizer, CompactionTransactionOptions,
    CompactionTransactionResult, RegionDependencies, answered_route_apply,
    assert_no_active_compaction, compact_surface_region, select_compactable_range,
};
use super::session::{CommandId, EpochHeader, Session, TokenMeter};
use super::summarizer::{
    CancellationToken, HarnessError, LlmStreamProvider, SummarizationInput, SummaryResult,
    SummaryRoute, summarize_with_llm,
};
use super::types::{BasicCompactionConfig, ResolvedConfig, RouteTarget};

/// Why automatic policy is asking the backend to consider compaction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompactionTrigger {
    Pressure,
    ContextOverflow,
}

/// Adapter-declared context capacity and default output reservation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ModelContextInfo {
    pub context_window: Option<u64>,
    pub default_max_tokens: Option<u64>,
}

/// Narrow model-info seam owned by the llm integration crate.
#[async_trait]
pub trait ModelInfoProvider: Send + Sync {
    async fn resolve_model_info(
        &self,
        provider: &str,
        model: &str,
        signal: Option<&CancellationToken>,
    ) -> Result<ModelContextInfo, HarnessError>;
}

/// Simple synchronous catalog useful in tests and replay fixtures.
#[derive(Clone, Debug, Default)]
pub struct StaticModelInfoProvider {
    entries: HashMap<(String, String), ModelContextInfo>,
}

impl StaticModelInfoProvider {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(
        &mut self,
        provider: impl Into<String>,
        model: impl Into<String>,
        info: ModelContextInfo,
    ) {
        self.entries.insert((provider.into(), model.into()), info);
    }
}

#[async_trait]
impl ModelInfoProvider for StaticModelInfoProvider {
    async fn resolve_model_info(
        &self,
        provider: &str,
        model: &str,
        signal: Option<&CancellationToken>,
    ) -> Result<ModelContextInfo, HarnessError> {
        if let Some(signal) = signal {
            signal.throw_if_cancelled()?;
        }
        self.entries
            .get(&(provider.to_owned(), model.to_owned()))
            .copied()
            .ok_or_else(|| HarnessError::plain(format!("unknown model {provider}/{model}")))
    }
}

/// Optional sibling tool-result pruner seam.  Implementations make durable
/// progress synchronously; compaction remeasures through the same token meter.
pub trait ToolResultPruner: Send + Sync {
    fn prune_session(&self, session: &Session);
}

/// Default summarizer hook used by [`BasicCompactionEngine`].  The route that
/// last answered already accepted this history; the latest header may name a
/// route whose only request overflowed, so answer route wins, then header, then
/// the engine's agent-option fallback.
struct DefaultCompactionSummarizer {
    llm: Arc<dyn LlmStreamProvider>,
    config: ResolvedConfig,
    fallback_route: Option<SummaryRoute>,
}

#[async_trait]
impl CompactionSummarizer for DefaultCompactionSummarizer {
    async fn summarize(
        &self,
        input: SummarizationInput,
        session: Session,
        signal: Option<CancellationToken>,
    ) -> Result<SummaryResult, HarnessError> {
        let mut answered = None;
        for event in session.events() {
            answered = answered_route_apply(answered, &event);
        }
        let target = answered
            .filter(|route| !route.provider.is_empty() && !route.model.is_empty())
            .or_else(|| {
                session.request_header().and_then(|header| {
                    complete_route(Some(&RouteTarget {
                        provider: header.config.provider,
                        model: header.config.model,
                    }))
                })
            })
            .or_else(|| self.fallback_route.clone());
        let policy = target
            .as_ref()
            .map(|target| resolve_target_policy(&self.config, target))
            .map(|policy| {
                (
                    policy.summarization_provider,
                    policy.summarization_model,
                    policy.max_tokens,
                )
            })
            .unwrap_or((
                self.config.summarization_provider.clone(),
                self.config.summarization_model.clone(),
                self.config.max_tokens,
            ));
        summarize_with_llm(
            self.llm.as_ref(),
            &policy.0,
            &policy.1,
            policy.2,
            &input,
            session.tool_history(),
            Some(session.id()),
            target.as_ref(),
            signal,
        )
        .await
    }
}

fn complete_route(route: Option<&RouteTarget>) -> Option<RouteTarget> {
    let route = route?;
    if route.provider.is_empty() || route.model.is_empty() {
        None
    } else {
        Some(route.clone())
    }
}

fn routed_target(session: &Session) -> Option<RouteTarget> {
    session.request_header().and_then(|header| {
        complete_route(Some(&RouteTarget {
            provider: header.config.provider,
            model: header.config.model,
        }))
    })
}

/// Output tokens the routed request reserves, charged to the same window as the prompt.
fn reserved_completion_tokens(header: &EpochHeader, default_max_tokens: Option<u64>) -> u64 {
    header.config.max_tokens.or(default_max_tokens).unwrap_or(0)
}

/// Dependency-light compaction backend using one token meter for pressure,
/// retention, cited source events, and summary-convergence pricing.
pub struct BasicCompactionEngine {
    /// Resolved and validated compaction configuration.
    pub config: ResolvedConfig,
    meter: Arc<dyn TokenMeter>,
    model_info: Arc<dyn ModelInfoProvider>,
    pruner: Option<Arc<dyn ToolResultPruner>>,
    dependencies: RegionDependencies,
    fallback_route: Option<SummaryRoute>,
}

impl BasicCompactionEngine {
    /// Construct an engine with the production-shaped summarization path.
    pub fn new(
        raw_config: &BasicCompactionConfig,
        meter: Arc<dyn TokenMeter>,
        llm: Arc<dyn LlmStreamProvider>,
        model_info: Arc<dyn ModelInfoProvider>,
        fallback_route: Option<SummaryRoute>,
    ) -> Result<Self, super::config::ConfigError> {
        let config = resolve_config(raw_config)?;
        let summarizer = Arc::new(DefaultCompactionSummarizer {
            llm,
            config: config.clone(),
            fallback_route: fallback_route.clone(),
        });
        Ok(Self {
            config,
            meter: meter.clone(),
            model_info,
            pruner: None,
            dependencies: RegionDependencies::new(meter, summarizer),
            fallback_route,
        })
    }

    /// Construct an engine around an explicitly supplied summarizer hook.  This
    /// is the Rust equivalent of the TypeScript subclass customization point.
    pub fn with_summarizer(
        raw_config: &BasicCompactionConfig,
        meter: Arc<dyn TokenMeter>,
        summarizer: Arc<dyn CompactionSummarizer>,
        model_info: Arc<dyn ModelInfoProvider>,
        fallback_route: Option<SummaryRoute>,
    ) -> Result<Self, super::config::ConfigError> {
        let config = resolve_config(raw_config)?;
        Ok(Self {
            config,
            meter: meter.clone(),
            model_info,
            pruner: None,
            dependencies: RegionDependencies::new(meter, summarizer),
            fallback_route,
        })
    }

    pub fn set_tool_result_pruner(&mut self, pruner: Arc<dyn ToolResultPruner>) {
        self.pruner = Some(pruner);
    }

    pub fn fallback_route(&self) -> Option<&SummaryRoute> {
        self.fallback_route.as_ref()
    }

    /// Compact for replayed step-boundary pressure or one provider-confirmed
    /// context overflow. Both triggers price the latest durable routed request
    /// envelope; overflow bypasses the normal threshold and retained-tail policy.
    pub async fn compact_if_needed(
        &self,
        session: &Session,
        trigger: CompactionTrigger,
        signal: CancellationToken,
    ) -> CompactionResult<Option<CompactionTransactionResult>> {
        let header = session.request_header();
        if header.is_none() || routed_target(session).is_none() {
            return Ok(None);
        }
        let header = header.expect("checked above");
        match trigger {
            CompactionTrigger::Pressure => {
                self.compact_pressure(session, &header, signal, false).await
            }
            CompactionTrigger::ContextOverflow => {
                if let Some(pruner) = &self.pruner {
                    pruner.prune_session(session);
                }
                let measurement = self.meter.measure(session, Some(&header));
                let range = select_compactable_range(session, &measurement, 0)?;
                match range {
                    None => Ok(None),
                    Some(range) => self
                        .compact_region(range.start, range.end, session, Some(signal))
                        .await
                        .map(Some),
                }
            }
        }
    }

    /// Price the supplied header and compact while it is above threshold.
    /// `require_below_threshold` is the model-switch admission rule.
    pub async fn compact_pressure(
        &self,
        session: &Session,
        header: &EpochHeader,
        signal: CancellationToken,
        require_below_threshold: bool,
    ) -> CompactionResult<Option<CompactionTransactionResult>> {
        let target = RouteTarget {
            provider: header.config.provider.clone(),
            model: header.config.model.clone(),
        };
        let policy = resolve_target_policy(&self.config, &target);
        let mut measurement = self.meter.measure(session, Some(header));
        let info = self
            .model_info
            .resolve_model_info(&target.provider, &target.model, Some(&signal))
            .await
            .map_err(CompactionError::Harness)?;
        assert_no_active_compaction(session, "automatic pressure compaction")?;
        let target_key = format!("{}/{}", target.provider, target.model);
        let context_window = info.context_window.ok_or_else(|| {
            CompactionError::from(TargetPressureConfigError::new(
                target_key.clone(),
                format!(
                    "compaction-basic: no context capacity for {target_key}; configure contextWindow on that adapter model"
                ),
            ))
        })?;
        let spec = resolve_compact_spec(
            &policy,
            context_window,
            reserved_completion_tokens(header, info.default_max_tokens),
        )
        .map_err(CompactionError::from)?;
        if measurement.total_tokens < spec.threshold_tokens {
            return Ok(None);
        }

        // Once pressure qualifies, land the model-free pass before choosing a
        // summary range, then remeasure through the same replay fold.
        if let Some(pruner) = &self.pruner {
            pruner.prune_session(session);
            measurement = self.meter.measure(session, Some(header));
        }
        if measurement.total_tokens < spec.threshold_tokens {
            return Ok(None);
        }

        let mut result = None;
        for _attempt in 0..=spec.compaction_retries {
            let Some(range) = select_compactable_range(session, &measurement, spec.retain_tokens)?
            else {
                if result.is_none() && !require_below_threshold {
                    return Ok(None);
                }
                return Err(CompactionError::invariant(format!(
                    "no safe compaction range can reduce context below threshold ({} estimated tokens >= threshold {})",
                    measurement.total_tokens, spec.threshold_tokens
                )));
            };
            result = Some(
                self.compact_region(range.start, range.end, session, Some(signal.clone()))
                    .await?,
            );
            measurement = self.meter.measure(session, Some(header));
            if measurement.total_tokens < spec.threshold_tokens {
                return Ok(result);
            }
        }

        Err(CompactionError::invariant(format!(
            "compaction still above threshold after {} compaction attempts ({} estimated tokens >= threshold {})",
            spec.compaction_retries + 1,
            measurement.total_tokens,
            spec.threshold_tokens
        )))
    }

    /// Compact one inclusive positional range from the agent-owned surface using
    /// whole-surface stability, matching in-turn automatic compaction.
    pub async fn compact_region(
        &self,
        start: super::session::SessionSeq,
        end: super::session::SessionSeq,
        session: &Session,
        signal: Option<CancellationToken>,
    ) -> CompactionResult<CompactionTransactionResult> {
        compact_surface_region(
            &self.dependencies,
            session,
            start,
            end,
            CompactionTransactionOptions::automatic(),
            signal,
        )
        .await
    }

    /// Force one useful idle-session compaction and resolve only after its
    /// standalone marker pair is durably checkpointed by the supplied flush seam.
    pub async fn compact_now<F, Fut>(
        &self,
        session: &Session,
        signal: CancellationToken,
        source_command_id: Option<CommandId>,
        flush: Option<F>,
    ) -> CompactionResult<Option<CompactionTransactionResult>>
    where
        F: Fn() -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<(), HarnessError>> + Send + 'static,
    {
        signal.throw_if_cancelled()?;
        let measurement = self
            .meter
            .measure(session, session.request_header().as_ref());
        let Some(range) = select_compactable_range(session, &measurement, 0)? else {
            return Ok(None);
        };
        let flush = flush.map(|flush| {
            Arc::new(
                move || -> Pin<Box<dyn Future<Output = Result<(), HarnessError>> + Send>> {
                    Box::pin(flush())
                },
            ) as super::region::FlushCallback
        });
        compact_surface_region(
            &self.dependencies,
            session,
            range.start,
            range.end,
            CompactionTransactionOptions::manual(source_command_id, flush),
            Some(signal),
        )
        .await
        .map(Some)
    }
}

impl From<TargetPressureConfigError> for CompactionError {
    fn from(value: TargetPressureConfigError) -> Self {
        CompactionError::Invariant(format!("{}: {}", value.target_key, value.message))
    }
}

/// Whether an overflow retry is permitted and whether durable surface progress
/// proves that retrying is useful.  Agent-loop integration supplies its retry
/// count; this pure decision preserves the externally visible cap semantics.
pub fn overflow_retry_decision(
    retries: u64,
    max_overflow_retries: u64,
    replace_generation_before: u64,
    replace_generation_after: u64,
) -> bool {
    retries < max_overflow_retries && replace_generation_after > replace_generation_before
}

#[allow(dead_code)]
fn _assert_json_value_send_sync(value: &Value) -> &Value {
    value
}
