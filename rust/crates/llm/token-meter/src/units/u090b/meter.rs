//! Replay-aware token measurement service logic.
//!
//! Cordis service registration is outside this isolated migration unit; this
//! type implements the complete deterministic replay/measurement behavior and
//! exposes the two runtime hooks (`image pricing`, `file projection`) that the
//! host wiring must supply from the mounted LLM service.

use std::collections::HashMap;
use std::sync::Arc;

use dsh_llm_llm::units::u085a::{
    ContentBlock, FileAttachmentRef, LlmImageRequestPrice, Message, TokenUsage,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::estimate::{estimate_message, estimate_tools_tokens};
use super::event::{
    EpochHeader, SessionLogOffset, SessionSeq, TokenMeterEvent, canonical_header, json_safe_u64,
    optional_header_equals, parse_token_usage_value,
};
use super::measurement::{MeasurementState, advance_measurement, apply_measurement_projection};
use super::projections::{ContextPressureState, apply_context_pressure_projection};
use super::route::{FileTextProjection, ImagePricing, price_surface};
use super::surface::{
    MeterImageBlock, MeterSurfaceNode, TokenSurfaceNode, commit_surface_tokens, plan_surface_tokens,
};

/// Token-meter plugin configuration; no settings are supported.
pub type TokenMeterConfig = serde_json::Map<String, Value>;

/// Resolve route image pricing for an effective request header.
pub type ImagePricingResolver =
    Arc<dyn Fn(&EpochHeader) -> Option<Arc<ImagePricing>> + Send + Sync>;

/// Resolve exact request file-handle text for one durable file reference.
pub type FileTextResolver = Arc<FileTextProjection>;

/// Reject stale or misspelled keys before defaults can hide them.
pub fn validate_config_keys(config: &TokenMeterConfig) -> Result<(), String> {
    for key in config.keys() {
        return Err(format!(
            "TokenMeterConfig: unknown key \"{key}\" (no settings are supported)"
        ));
    }
    Ok(())
}

/// Sum disjoint provider usage buckets without double-counting reasoning output.
pub fn usage_tokens(usage: &TokenUsage) -> u64 {
    usage
        .input_tokens
        .saturating_add(usage.cache_read_tokens.unwrap_or(0))
        .saturating_add(usage.cache_write_tokens.unwrap_or(0))
        .saturating_add(usage.output_tokens)
}

fn parse_recorded_usage(value: &Value) -> Option<TokenUsage> {
    parse_token_usage_value(value)
}

/// The baseline from which a signed surface delta produces current pressure.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind")]
pub enum TokenMeasurementBaseline {
    #[serde(rename = "none")]
    None { tokens: u64 },
    #[serde(rename = "estimated")]
    Estimated { tokens: u64 },
    #[serde(rename = "usage")]
    Usage { tokens: u64, usage: Value },
}

impl TokenMeasurementBaseline {
    pub fn tokens(&self) -> u64 {
        match self {
            Self::None { tokens } | Self::Estimated { tokens } | Self::Usage { tokens, .. } => {
                *tokens
            }
        }
    }
}

/// Detached immutable request-pressure and surface snapshot at one consumed log revision.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TokenMeasurement {
    pub log_revision: SessionLogOffset,
    pub baseline: TokenMeasurementBaseline,
    pub surface_delta_tokens: i64,
    pub total_tokens: u64,
    pub surface_tokens: u64,
    pub nodes: Vec<TokenSurfaceNode>,
}

#[derive(Clone, Debug, PartialEq)]
struct CachedHeader {
    seq: SessionSeq,
    value: EpochHeader,
}

/// Latest provider pressure and capacity, without the derived next-request projection.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ContextPressureStatus {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pressure_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context_window: Option<u64>,
}

#[derive(Clone, Debug, PartialEq)]
struct PressureReplayState {
    consumed_events: SessionLogOffset,
    state: ContextPressureState,
}

impl Default for PressureReplayState {
    fn default() -> Self {
        Self {
            consumed_events: 0,
            state: ContextPressureState::init(),
        }
    }
}

/// Rebuildable positional prices, excluded from projection checkpoints.
#[derive(Clone, Debug, PartialEq)]
pub struct ReplayState {
    pub consumed_events: SessionLogOffset,
    pub surface: Vec<MeterSurfaceNode>,
    header: Option<CachedHeader>,
    anchor_header: Option<CachedHeader>,
    anchor_nodes: Vec<MeterSurfaceNode>,
    pending_measurement: MeasurementState,
}

impl Default for ReplayState {
    fn default() -> Self {
        Self {
            consumed_events: 0,
            surface: Vec::new(),
            header: None,
            anchor_header: None,
            anchor_nodes: Vec::new(),
            pending_measurement: MeasurementState::default(),
        }
    }
}

impl ReplayState {
    fn cached_header(&self, seq: Option<SessionSeq>) -> Option<&EpochHeader> {
        let seq = seq?;
        if self.header.as_ref().is_some_and(|header| header.seq == seq) {
            return self.header.as_ref().map(|header| &header.value);
        }
        if self
            .anchor_header
            .as_ref()
            .is_some_and(|header| header.seq == seq)
        {
            return self.anchor_header.as_ref().map(|header| &header.value);
        }
        None
    }
}

fn fold_event(state: &mut ReplayState, event: &TokenMeterEvent) -> Result<(), String> {
    if event.kind == "request/header" {
        let raw = event.data.get("header").ok_or_else(|| {
            format!(
                "token meter: request/header at seq {} requires header",
                event.seq
            )
        })?;
        let value = super::event::canonical_header_value(raw)?;
        state.header = Some(CachedHeader {
            seq: event.seq,
            value,
        });
    }
    if event.kind == "image/offload" {
        let mut targets: HashMap<u64, Vec<usize>> = HashMap::new();
        if let Some(entries) = event.data.get("targets").and_then(Value::as_array) {
            for target in entries {
                let Some(seq) = target.get("seq").and_then(json_safe_u64) else {
                    continue;
                };
                let indexes = target
                    .get("imageIndexes")
                    .and_then(Value::as_array)
                    .map(|indexes| {
                        indexes
                            .iter()
                            .filter_map(json_safe_u64)
                            .map(|index| index as usize)
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();
                targets.insert(seq, indexes);
            }
        }
        for node in &mut state.surface {
            let Some(indexes) = targets.get(&node.seq) else {
                continue;
            };
            for index in indexes {
                if let Some(ContentBlock::Image { offloaded, .. }) = node.images.get_mut(*index) {
                    *offloaded = Some(true);
                }
            }
        }
    }
    let plan = if super::event::is_surface_event(event) {
        Some(plan_surface_tokens(&state.surface, event)?)
    } else {
        None
    };
    if event.kind == "assistant/message" {
        state.anchor_nodes = state.surface.clone();
        state.anchor_header = state.header.clone();
    }
    if let Some(plan) = plan {
        commit_surface_tokens(&mut state.surface, plan);
    }
    Ok(())
}

/// Empty token-meter configuration value.
pub fn empty_config() -> TokenMeterConfig {
    TokenMeterConfig::new()
}

/// Deterministic replay owner for isolated per-session token measurement.
pub struct TokenMeter {
    states: HashMap<String, ReplayState>,
    pressure_states: HashMap<String, PressureReplayState>,
    image_pricing_resolver: Option<ImagePricingResolver>,
    file_text_resolver: Option<FileTextResolver>,
}

impl Default for TokenMeter {
    fn default() -> Self {
        Self::new(&empty_config()).expect("the empty configuration is valid")
    }
}

impl TokenMeter {
    /// Construct a meter after validating its intentionally empty configuration.
    pub fn new(config: &TokenMeterConfig) -> Result<Self, String> {
        validate_config_keys(config)?;
        Ok(Self {
            states: HashMap::new(),
            pressure_states: HashMap::new(),
            image_pricing_resolver: None,
            file_text_resolver: None,
        })
    }

    /// Construct with the runtime hooks the LLM service owns at integration time.
    pub fn with_resolvers(
        config: &TokenMeterConfig,
        image_pricing_resolver: Option<ImagePricingResolver>,
        file_text_resolver: Option<FileTextResolver>,
    ) -> Result<Self, String> {
        let mut meter = Self::new(config)?;
        meter.image_pricing_resolver = image_pricing_resolver;
        meter.file_text_resolver = file_text_resolver;
        Ok(meter)
    }

    pub fn set_image_pricing_resolver(&mut self, resolver: Option<ImagePricingResolver>) {
        self.image_pricing_resolver = resolver;
    }

    pub fn set_file_text_resolver(&mut self, resolver: Option<FileTextResolver>) {
        self.file_text_resolver = resolver;
    }

    /// Heuristically price one model-visible message.
    pub fn estimate_message(&self, message: &Message) -> u64 {
        estimate_message(message)
    }

    /// Catch rebuildable positional prices up to the current durable tail.
    fn sync<'a>(
        states: &'a mut HashMap<String, ReplayState>,
        session_key: &str,
        events: &[TokenMeterEvent],
    ) -> Result<(&'a mut ReplayState, MeasurementState), String> {
        if states
            .get(session_key)
            .is_some_and(|state| state.consumed_events as usize > events.len())
        {
            states.remove(session_key);
        }
        let state = states.entry(session_key.to_owned()).or_default();
        while (state.consumed_events as usize) < events.len() {
            let event = &events[state.consumed_events as usize];
            let next_measurement = apply_measurement_projection(&state.pending_measurement, event);
            if next_measurement.invalid_seq == Some(event.seq) {
                // Match assistant validation order before committing any prices.
                if event.kind == "assistant/message" {
                    drop(plan_surface_tokens(&state.surface, event)?);
                }
                // Recompute at the invalid position so the original error is reported.
                advance_measurement(&next_measurement, event)?;
            }
            fold_event(state, event)?;
            state.pending_measurement = next_measurement;
            state.consumed_events += 1;
        }
        let measurement = state.pending_measurement.clone();
        Ok((state, measurement))
    }

    /// Read the latest logged provider prompt size and route capacity.
    ///
    /// This projection has an independent cursor because shadow-price failures
    /// must not make unrelated positional measurement unreadable.
    pub fn context_pressure(
        &mut self,
        session_key: &str,
        events: &[TokenMeterEvent],
    ) -> Result<ContextPressureStatus, String> {
        if self
            .pressure_states
            .get(session_key)
            .is_some_and(|state| state.consumed_events as usize > events.len())
        {
            self.pressure_states.remove(session_key);
        }
        let state = self
            .pressure_states
            .entry(session_key.to_owned())
            .or_default();
        while (state.consumed_events as usize) < events.len() {
            let event = &events[state.consumed_events as usize];
            state.state = apply_context_pressure_projection(&state.state, event)?;
            state.consumed_events += 1;
        }
        Ok(ContextPressureStatus {
            pressure_tokens: state.state.pressure_tokens,
            context_window: state.state.context_window,
        })
    }

    /// Measure current request pressure and surface through the durable tail.
    ///
    /// `session_key` is the native owner supplied in place of JavaScript's
    /// WeakMap object identity; callers must use one stable key per session log.
    pub fn measure(
        &mut self,
        session_key: &str,
        events: &[TokenMeterEvent],
        request_header: Option<&EpochHeader>,
    ) -> Result<TokenMeasurement, String> {
        let image_resolver = self.image_pricing_resolver.clone();
        let file_resolver = self.file_text_resolver.clone();
        let (state, measurement) = Self::sync(&mut self.states, session_key, events)?;
        let header = match request_header {
            Some(header) => Some(canonical_header(header)),
            None => state.cached_header(measurement.header_seq).cloned(),
        };
        let pricing = header.as_ref().and_then(|header| {
            image_resolver
                .as_ref()
                .and_then(|resolver| resolver(header))
        });
        let pricing = pricing.as_deref();
        let file_text = file_resolver.as_deref();
        let surface = price_surface(&state.surface, pricing, file_text)?;

        let anchor = measurement.anchor.clone();
        let matching_anchor = anchor.as_ref().filter(|anchor| {
            optional_header_equals(state.cached_header(anchor.header_seq), header.as_ref())
        });

        let (baseline, surface_delta_tokens) = if let Some(anchor) = matching_anchor {
            let anchor_surface = price_surface(&state.anchor_nodes, pricing, file_text)?;
            let anchor_surface_tokens = anchor_surface
                .surface_tokens
                .saturating_add(anchor.assistant_tokens);
            let estimated_anchor_tokens =
                estimate_tools_tokens(header.as_ref()).saturating_add(anchor_surface_tokens);
            let usage = anchor
                .usage
                .as_ref()
                .and_then(|usage| parse_recorded_usage(usage));
            let baseline = match usage {
                Some(usage) if usage_tokens(&usage) >= estimated_anchor_tokens => {
                    let raw = anchor.usage.clone().unwrap_or(Value::Null);
                    TokenMeasurementBaseline::Usage {
                        tokens: usage_tokens(&usage),
                        usage: raw,
                    }
                }
                _ => TokenMeasurementBaseline::Estimated {
                    tokens: estimated_anchor_tokens,
                },
            };
            let delta = surface.surface_tokens as i128 - anchor_surface_tokens as i128;
            (
                baseline,
                delta.clamp(i64::MIN as i128, i64::MAX as i128) as i64,
            )
        } else if header.is_none() && surface.surface_tokens == 0 {
            (TokenMeasurementBaseline::None { tokens: 0 }, 0)
        } else {
            (
                TokenMeasurementBaseline::Estimated {
                    tokens: estimate_tools_tokens(header.as_ref())
                        .saturating_add(surface.surface_tokens),
                },
                0,
            )
        };

        let total = baseline.tokens() as i128 + surface_delta_tokens as i128;
        Ok(TokenMeasurement {
            log_revision: state.consumed_events,
            baseline,
            surface_delta_tokens,
            total_tokens: u64::try_from(total.clamp(0, u64::MAX as i128)).unwrap_or(u64::MAX),
            surface_tokens: surface.surface_tokens,
            nodes: surface.nodes,
        })
    }

    /// Measure without retaining replay state across calls.
    pub fn measure_once(
        events: &[TokenMeterEvent],
        request_header: Option<&EpochHeader>,
    ) -> Result<TokenMeasurement, String> {
        Self::new(&TokenMeterConfig::new())?.measure("__once", events, request_header)
    }
}

/// Helper for integrations that already hold one routed image-pricing callback.
pub fn fixed_image_pricing_resolver(pricing: Arc<ImagePricing>) -> ImagePricingResolver {
    Arc::new(move |_header| Some(pricing.clone()))
}

/// Helper constructing a file text resolver from an ordinary closure.
pub fn file_text_resolver(
    resolver: impl Fn(&FileAttachmentRef) -> String + Send + Sync + 'static,
) -> FileTextResolver {
    Arc::new(resolver)
}

/// Helper constructing an image-pricing callback from an ordinary closure.
pub fn image_pricing(
    pricing: impl Fn(&[MeterImageBlock]) -> Vec<LlmImageRequestPrice> + Send + Sync + 'static,
) -> Arc<ImagePricing> {
    Arc::new(pricing)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn user_event(seq: u64, text: &str) -> TokenMeterEvent {
        TokenMeterEvent::new(
            "user/message",
            seq,
            json!({
                "id": format!("u{seq}"),
                "role": "user",
                "content": [{"type":"text","text":text}],
                "source": {"kind":"user"}
            }),
        )
        .surface(super::super::event::SurfaceOp::Append)
    }

    #[test]
    fn empty_measurement_is_exactly_zero() {
        let measurement = TokenMeter::measure_once(&[], None).unwrap();
        assert_eq!(measurement.log_revision, 0);
        assert_eq!(
            measurement.baseline,
            TokenMeasurementBaseline::None { tokens: 0 }
        );
        assert_eq!(measurement.total_tokens, 0);
        assert!(measurement.nodes.is_empty());
    }

    #[test]
    fn measures_incrementally_and_detaches_snapshots() {
        let mut meter = TokenMeter::new(&TokenMeterConfig::new()).unwrap();
        let first = vec![user_event(0, "first")];
        let before = meter.measure("s", &first, None).unwrap();
        assert_eq!(before.log_revision, 1);
        assert_eq!(before.nodes.len(), 1);
        let second = vec![user_event(0, "first"), user_event(1, "second")];
        let after = meter.measure("s", &second, None).unwrap();
        assert_eq!(after.log_revision, 2);
        assert_eq!(after.nodes.len(), 2);
        assert_eq!(before.nodes.len(), 1);
    }
    fn header_event(seq: u64, model: &str) -> TokenMeterEvent {
        TokenMeterEvent::new(
            "request/header",
            seq,
            json!({
                "reason": "initial",
                "header": {"config": {"provider": "mock", "model": model}}
            }),
        )
    }

    fn successful_call_events(
        start_seq: u64,
        provider_text: &str,
        durable_text: &str,
        usage: Option<Value>,
    ) -> Vec<TokenMeterEvent> {
        let usage_fields = usage
            .as_ref()
            .map_or_else(|| json!({}), |usage| json!({"usage": usage}));
        let mut data = json!({
            "turn": 1,
            "step": 1,
            "stream": [
                {"type":"text-chunks","time0":0,"index":0,"dt":[],"texts":[provider_text]}
            ],
            "message": {
                "id": format!("a{start_seq}"),
                "role": "assistant",
                "content": if durable_text.is_empty() { Vec::<Value>::new() } else { vec![json!({"type":"text","text":durable_text})] },
                "source": {"kind":"model","provider":"mock","model":"mock"}
            }
        });
        if let (Some(object), Value::Object(extra)) = (data.as_object_mut(), usage_fields) {
            for (key, value) in extra {
                object.insert(key, value);
            }
        }
        vec![
            TokenMeterEvent::new("step/start", start_seq, json!({"turn":1,"step":1})),
            header_event(start_seq + 1, "mock"),
            TokenMeterEvent::new("assistant/message", start_seq + 2, data)
                .surface(super::super::event::SurfaceOp::Append),
            TokenMeterEvent::new("step/end", start_seq + 3, json!({"turn":1,"step":1})),
        ]
    }

    #[test]
    fn anchors_matching_provider_usage_and_prices_signed_durable_rewrites() {
        let usage = json!({
            "inputTokens": 20,
            "cacheReadTokens": 3,
            "cacheWriteTokens": 4,
            "outputTokens": 7,
            "reasoningTokens": 6
        });
        let mut events = vec![user_event(0, "before")];
        events.extend(successful_call_events(
            1,
            "short",
            "a much longer rewritten durable assistant answer",
            Some(usage.clone()),
        ));
        let measurement = TokenMeter::measure_once(&events, None).unwrap();
        assert_eq!(
            measurement.baseline,
            TokenMeasurementBaseline::Usage { tokens: 34, usage }
        );
        assert!(measurement.surface_delta_tokens > 0);
        assert_eq!(
            measurement.total_tokens,
            (34 + measurement.surface_delta_tokens) as u64
        );
    }

    #[test]
    fn missing_provider_usage_uses_a_zero_delta_estimated_anchor() {
        let mut events = Vec::new();
        events.extend(successful_call_events(0, "same", "same", None));
        let measurement = TokenMeter::measure_once(&events, None).unwrap();
        assert!(matches!(
            measurement.baseline,
            TokenMeasurementBaseline::Estimated { .. }
        ));
        assert_eq!(measurement.surface_delta_tokens, 0);
        assert_eq!(measurement.total_tokens, measurement.surface_tokens);
    }

    #[test]
    fn context_pressure_tracks_usage_and_latest_capacity_independently() {
        let events = vec![
            TokenMeterEvent::new(
                "request/context",
                0,
                json!({"provider":"mock","model":"small","contextWindow":64000}),
            ),
            TokenMeterEvent::new(
                "assistant/attempt",
                1,
                json!({
                    "turn":1,
                    "step":1,
                    "stream":[{"type":"chunk","time":0,"chunk":{"type":"usage","usage":{"inputTokens":100,"outputTokens":4000,"cacheReadTokens":20,"cacheWriteTokens":5}}}]
                }),
            ),
        ];
        let mut meter = TokenMeter::new(&TokenMeterConfig::new()).unwrap();
        let pressure = meter.context_pressure("pressure", &events).unwrap();
        assert_eq!(pressure.pressure_tokens, Some(125));
        assert_eq!(pressure.context_window, Some(64000));
    }
    #[test]
    fn routed_image_pricing_follows_logged_offload_marks() {
        let image_event = TokenMeterEvent::new(
            "user/message",
            0,
            json!({
                "id":"u0",
                "role":"user",
                "content":[{"type":"image","attachment":{
                    "attachmentId":"sha256:abcdefgh",
                    "mediaType":"image/png",
                    "bytes":10,
                    "width":10,
                    "height":10
                }}],
                "source":{"kind":"user"}
            }),
        )
        .surface(super::super::event::SurfaceOp::Append);
        let events = vec![image_event, header_event(1, "vision")];
        let pricing = image_pricing(|images| {
            images
                .iter()
                .map(|image| {
                    let offloaded = matches!(
                        image,
                        dsh_llm_llm::units::u085a::ContentBlock::Image {
                            offloaded: Some(true),
                            ..
                        }
                    );
                    LlmImageRequestPrice {
                        visual_tokens: if offloaded { 0 } else { 100 },
                        text: if offloaded {
                            "[offloaded]".into()
                        } else {
                            "image handle text".into()
                        },
                    }
                })
                .collect()
        });
        let mut meter = TokenMeter::with_resolvers(
            &TokenMeterConfig::new(),
            Some(fixed_image_pricing_resolver(pricing)),
            None,
        )
        .unwrap();
        let before = meter.measure("images", &events, None).unwrap();
        assert!(before.nodes[0].tokens > before.nodes[0].heuristic_tokens);
        let mut offloaded = events.clone();
        offloaded.push(TokenMeterEvent::new(
            "image/offload",
            2,
            json!({"targets":[{"seq":0,"imageIndexes":[0]}]}),
        ));
        let after = meter.measure("images", &offloaded, None).unwrap();
        assert!(after.nodes[0].tokens < before.nodes[0].tokens);
        assert_eq!(
            after.nodes[0].heuristic_tokens,
            before.nodes[0].heuristic_tokens
        );
        assert_eq!(after.nodes[0].seq, before.nodes[0].seq);
    }
    #[test]
    fn malformed_measurement_stream_fails_repeatably_before_surface_commit() {
        let events = vec![
            TokenMeterEvent::new("step/start", 0, json!({"turn":1,"step":1})),
            header_event(1, "mock"),
            TokenMeterEvent::new(
                "assistant/message",
                2,
                json!({
                    "turn":1,
                    "step":1,
                    "stream":[{"type":"unsupported"}],
                    "usage":{"inputTokens":10,"outputTokens":1},
                    "message":{
                        "id":"a2","role":"assistant","content":[],
                        "source":{"kind":"model","provider":"mock","model":"mock"}
                    }
                }),
            )
            .surface(super::super::event::SurfaceOp::Append),
        ];
        let mut meter = TokenMeter::new(&TokenMeterConfig::new()).unwrap();
        let first = meter.measure("bad", &events, None).unwrap_err();
        let second = meter.measure("bad", &events, None).unwrap_err();
        assert_eq!(first, second);
        assert!(first.contains(
            "unreachable variant in assembleAssistantStream: {\"type\":\"unsupported\"}"
        ));
    }
}
