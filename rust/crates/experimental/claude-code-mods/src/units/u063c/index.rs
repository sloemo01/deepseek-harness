//! Host-facing bridge configuration, prompt rewriting, turn folding, and mod loading facade.
//!
//! Cordis service wiring and harness listeners are owned by the integration
//! layer. This module keeps every platform-neutral behavior of `index.ts`
//! exact and exposes the narrow native facade that wiring consumes.

use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use dsh_llm_llm::units::u085a::{
    ContentBlock, Message, MessageSource, TokenUsage, extract_text_content,
};
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;
use dsh_prelude::tokio;

use super::module::{HookRegistry, LoadedMod, NativeModDefinition, register_mod};
use super::types::{PromptSubmitResult, TurnUsage};

/// Plugin config: the limits mod hooks run under.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    /// A hook's own running-time limit in milliseconds (Claude Code: 10 seconds).
    pub hook_timeout_ms: Option<f64>,
    /// A `.catch` handler's running-time limit in milliseconds (Claude Code: 1 second).
    pub catch_timeout_ms: Option<f64>,
    /// Default `$.process.run` and `$.http.fetch` timeout in milliseconds (Claude Code: 30 seconds).
    pub process_timeout_ms: Option<f64>,
    /// Claude Code tool name → harness tool name entries added to the built-in table.
    pub tool_aliases: Option<indexmap::IndexMap<String, String>>,
    /// Columns the band above the prompt reports as `bodyColumns` and `viewport.columns`.
    pub band_columns: Option<f64>,
    /// Rows the band reports as `maxRows`.
    pub band_rows: Option<f64>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            hook_timeout_ms: Some(10_000.0),
            catch_timeout_ms: Some(1_000.0),
            process_timeout_ms: Some(30_000.0),
            tool_aliases: None,
            band_columns: Some(120.0),
            band_rows: Some(10.0),
        }
    }
}

impl Config {
    pub fn hook_timeout_ms(&self) -> f64 {
        self.hook_timeout_ms.unwrap_or(10_000.0)
    }
    pub fn catch_timeout_ms(&self) -> f64 {
        self.catch_timeout_ms.unwrap_or(1_000.0)
    }
    pub fn process_timeout_ms(&self) -> f64 {
        self.process_timeout_ms.unwrap_or(30_000.0)
    }
    pub fn band_columns(&self) -> f64 {
        self.band_columns.unwrap_or(120.0)
    }
    pub fn band_rows(&self) -> f64 {
        self.band_rows.unwrap_or(10.0)
    }

    /// Validate every positive numeric limit with the host's exact error wording.
    pub fn validate(&self) -> Result<(), String> {
        assert_positive("hookTimeoutMs", self.hook_timeout_ms())?;
        assert_positive("catchTimeoutMs", self.catch_timeout_ms())?;
        assert_positive("processTimeoutMs", self.process_timeout_ms())?;
        assert_positive("bandColumns", self.band_columns())?;
        assert_positive("bandRows", self.band_rows())?;
        Ok(())
    }
}

/// Engine events this host raises.
pub const SERVED_EVENTS: &[&str] = &[
    "session.start",
    "session.end",
    "prompt.submit",
    "turn.start",
    "turn.complete",
    "tool.call",
    "command.run",
    "ui.render",
];

pub fn served_events() -> HashSet<&'static str> {
    SERVED_EVENTS.iter().copied().collect()
}

/// Where the deferred argument-rewrite mechanism is specified.
pub const REWRITE_NOTE: &str =
    ".agents/notes/proposed/feature/2026-06-30-pre-tool-input-rewrite.md";

/// Validate one positive millisecond/geometry setting.
pub fn assert_positive(field: &str, value: f64) -> Result<(), String> {
    if !value.is_finite() || value <= 0.0 {
        return Err(format!(
            "claude-code-mods: {field} must be a positive number of milliseconds"
        ));
    }
    Ok(())
}

/// The human's own messages among a claim.
pub fn prompt_messages(claimed: &[Message]) -> Vec<Message> {
    claimed
        .iter()
        .filter(|message| matches!(message.source(), MessageSource::User))
        .cloned()
        .collect()
}

/// Replace the prompt text across the human's messages with one rewritten text.
///
/// The first text block carries the rewrite, other text blocks are removed,
/// non-text blocks stay in place, and a prompt without any text block gains the
/// text after its blocks.
pub fn rewrite_prompt_text(prompt: &[Message], text: &str) -> Vec<Message> {
    let mut placed = false;
    let mut rewritten = prompt
        .iter()
        .map(|message| {
            if !message
                .content()
                .iter()
                .any(|block| matches!(block, ContentBlock::Text { .. }))
            {
                return message.clone();
            }
            let mut content = Vec::new();
            for block in message.content() {
                if !matches!(block, ContentBlock::Text { .. }) {
                    content.push(block.clone());
                } else if !placed {
                    placed = true;
                    content.push(ContentBlock::Text { text: text.into() });
                }
            }
            message.with_content(content)
        })
        .collect::<Vec<_>>();
    let Some(first) = rewritten.first().cloned() else {
        return rewritten;
    };
    if placed || text.is_empty() {
        return rewritten;
    }
    let mut content = first.content().to_vec();
    content.push(ContentBlock::Text { text: text.into() });
    rewritten[0] = first.with_content(content);
    rewritten
}

/// Append context blocks after the prompt as typed, on the last human message.
pub fn append_context(prompt: &[Message], context: &[String]) -> Vec<Message> {
    let Some(last) = prompt.last() else {
        return prompt.to_vec();
    };
    let mut output = prompt.to_vec();
    let mut content = last.content().to_vec();
    content.extend(
        context
            .iter()
            .map(|line| ContentBlock::Text { text: line.clone() }),
    );
    let len = output.len();
    output[len - 1] = last.with_content(content);
    output
}

/// Keep only the fields of a `prompt.submit` result a mod may set, each with its declared type.
///
/// The input is JSON because hooks are a dynamically typed compatibility
/// boundary; malformed fields are dropped exactly as the TypeScript sanitizer drops them.
pub fn accept_prompt_submit(result: &Value, original: &str) -> PromptSubmitResult {
    if let Some(drop) = result.get("drop").and_then(Value::as_str) {
        return PromptSubmitResult::Drop { drop: drop.into() };
    }
    let context = result
        .get("context")
        .and_then(Value::as_array)
        .map(|lines| {
            lines
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let text = result
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or(original)
        .to_owned();
    PromptSubmitResult::Text {
        text,
        context: if context.is_empty() {
            None
        } else {
            Some(context)
        },
    }
}

/// What the bridge folds from one session's event stream about its open turn.
#[derive(Clone, Debug, PartialEq)]
pub struct TurnRecord {
    pub turn: u64,
    pub started_at: u64,
    /// The last committed assistant text of the turn.
    pub answer: String,
    pub usage: Option<TurnUsage>,
}

/// Fold one committed assistant message into the turn's answer and usage.
pub fn fold_assistant_message(
    turn_record: &mut TurnRecord,
    message: &Message,
    usage: Option<&TokenUsage>,
) {
    turn_record.answer = extract_text_content(message.content(), "", false);
    let Some(usage) = usage else { return };
    let MessageSource::Model { model, .. } = message.source() else {
        return;
    };
    let folded = turn_record.usage.get_or_insert_with(|| TurnUsage {
        input_tokens: 0,
        output_tokens: 0,
        cache_read_input_tokens: 0,
        cache_creation_input_tokens: 0,
        model: model.clone(),
    });
    folded.input_tokens += usage.input_tokens;
    folded.output_tokens += usage.output_tokens;
    folded.cache_read_input_tokens += usage.cache_read_tokens.unwrap_or(0);
    folded.cache_creation_input_tokens += usage.cache_write_tokens.unwrap_or(0);
    folded.model = model.clone();
}

/// Structured error identity inside a failed tool result.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolErrorInfo {
    pub name: String,
    pub code: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolFailure {
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub info: Option<ToolErrorInfo>,
}

/// The execution-local outcome shape needed by this bridge. Canonical harness
/// tool execution owns the complete type; this facade is deliberately limited
/// to the fields `modAnswered` constructs and the tool pipeline reads here.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ToolExecutionResult {
    Success {
        #[serde(rename = "isError")]
        is_error: bool,
        value: Value,
        content: Vec<ContentBlock>,
    },
    Failure {
        #[serde(rename = "isError")]
        is_error: bool,
        error: ToolFailure,
        content: Vec<ContentBlock>,
    },
}

/// An error-shaped tool result carrying a mod's text in place of the tool's own.
pub fn mod_answered(text: &str, code: &str, rendered: Option<&str>) -> ToolExecutionResult {
    debug_assert!(matches!(code, "MOD_DENIED" | "MOD_ANSWERED"));
    ToolExecutionResult::Failure {
        is_error: true,
        error: ToolFailure {
            message: text.into(),
            info: Some(ToolErrorInfo {
                name: if code == "MOD_DENIED" {
                    "ModDenied".into()
                } else {
                    "ModAnswered".into()
                },
                code: code.into(),
            }),
        },
        content: vec![ContentBlock::Text {
            text: rendered.unwrap_or(text).into(),
        }],
    }
}

/// The lossless-JSON copy of a mod's answer.
pub fn json_value_of(value: &Value) -> Option<Value> {
    super::super::u063d::json_value_of(value)
}

/// Detached mod runs tracked so disposal can await them; failures are reported,
/// never unhandled.
#[derive(Default)]
pub struct DetachedRuns {
    pending: Mutex<Vec<tokio::task::JoinHandle<()>>>,
    cancelled: std::sync::atomic::AtomicBool,
}

impl DetachedRuns {
    pub fn track(
        &self,
        label: &'static str,
        run: impl std::future::Future<Output = Result<(), String>> + Send + 'static,
        report: impl Fn(&str) + Send + Sync + 'static,
    ) {
        let handle = tokio::spawn(async move {
            if let Err(error) = run.await {
                report(&format!("{label} failed: {error}"));
            }
        });
        self.pending
            .lock()
            .expect("detached run state poisoned")
            .push(handle);
    }

    pub fn cancel(&self) {
        self.cancelled
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Cancel every run and wait for their tasks to settle.
    pub async fn drain(&self) {
        self.cancel();
        let handles =
            std::mem::take(&mut *self.pending.lock().expect("detached run state poisoned"));
        for handle in handles {
            handle.abort();
            let _ = handle.await;
        }
    }
}

/// Native loading facade for the bridge service.
///
/// Harness event listeners call into this registry through the integration
/// layer. The facade itself owns mod ordering, registration errors, unserved
/// event detection, and unload semantics.
pub struct ClaudeCodeMods {
    config: Config,
    registry: Arc<Mutex<HookRegistry>>,
    next_order: Mutex<u64>,
}

impl ClaudeCodeMods {
    pub fn new(config: Config) -> Result<Self, String> {
        config.validate()?;
        Ok(Self {
            config,
            registry: Arc::new(Mutex::new(HookRegistry::default())),
            next_order: Mutex::new(0),
        })
    }

    pub fn config(&self) -> &Config {
        &self.config
    }

    /// Load one mod beneath every mod loaded before it.
    pub async fn add(&self, definition: NativeModDefinition) -> Result<ModHandle, String> {
        let order = {
            let mut next = self.next_order.lock().expect("mod order state poisoned");
            let order = *next;
            *next += 1;
            order
        };
        let (mod_, hooks) = register_mod(definition, order).await?;
        self.registry
            .lock()
            .expect("mod registry poisoned")
            .add(mod_.clone(), hooks)?;
        Ok(ModHandle {
            name: mod_.name,
            registry: self.registry.clone(),
            disposed: false,
        })
    }

    /// The loaded mods in chain order.
    pub fn mods(&self) -> Vec<LoadedMod> {
        self.registry
            .lock()
            .expect("mod registry poisoned")
            .list()
            .to_vec()
    }

    pub fn registry_snapshot(&self) -> Vec<super::module::RegisteredHook> {
        self.registry
            .lock()
            .expect("mod registry poisoned")
            .hooks()
            .to_vec()
    }

    /// Exact host load line for a mod.
    pub fn load_report(&self, mod_: &LoadedMod) -> String {
        let registry = self.registry.lock().expect("mod registry poisoned");
        let events = registry.describe(mod_);
        format!(
            "claude-code-mods: hooks module {}@inline loaded (tier user); events: {}",
            mod_.name,
            if events.is_empty() {
                "(none)".into()
            } else {
                events
            }
        )
    }

    /// Exact warning for events this host never raises, or `None`.
    pub fn unserved_report(&self, mod_: &LoadedMod) -> Option<String> {
        let registry = self.registry.lock().expect("mod registry poisoned");
        let unserved = registry.unserved(mod_, &served_events());
        if unserved.is_empty() {
            return None;
        }
        let names = unserved
            .iter()
            .map(|event| format!("\"{event}\""))
            .collect::<Vec<_>>()
            .join(", ");
        Some(format!(
            "claude-code-mods: {}: on({}) registered, but this host never raises {}",
            mod_.name,
            names,
            if unserved.len() == 1 {
                "that event"
            } else {
                "those events"
            }
        ))
    }
}

/// Disposer returned by `add`; dropping without unloading matches the service
/// lifecycle, while `unload` removes hooks immediately.
pub struct ModHandle {
    name: String,
    registry: Arc<Mutex<HookRegistry>>,
    disposed: bool,
}

impl ModHandle {
    pub async fn unload(mut self) {
        self.registry
            .lock()
            .expect("mod registry poisoned")
            .remove(&self.name);
        self.disposed = true;
    }
}

// Unlike Rust destructor cleanup, Claude Code's disposer is explicit: dropping
// the handle without calling `unload` leaves the mod loaded for the service lifetime.

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_llm_llm::units::u085a::MessageId;
    use dsh_prelude::serde_json::json;

    fn user(id: &str, content: Vec<ContentBlock>) -> Message {
        Message::User {
            id: MessageId::from(id),
            content,
            source: MessageSource::User,
        }
    }

    #[test]
    fn rewrite_prompt_preserves_non_text_and_places_once() {
        let prompt = vec![
            user(
                "1",
                vec![
                    ContentBlock::Text { text: "old".into() },
                    ContentBlock::Reasoning {
                        text: "keep".into(),
                    },
                    ContentBlock::Text {
                        text: "drop".into(),
                    },
                ],
            ),
            user(
                "2",
                vec![ContentBlock::Text {
                    text: "later".into(),
                }],
            ),
        ];
        let rewritten = rewrite_prompt_text(&prompt, "new");
        assert_eq!(rewritten[0].content().len(), 2);
        assert_eq!(
            rewritten[0].content()[0],
            ContentBlock::Text { text: "new".into() }
        );
        // The placement flag is global across the prompt exactly as in the
        // TypeScript implementation: every later text block is removed.
        assert!(rewritten[1].content().is_empty());
    }

    #[test]
    fn append_context_goes_on_last_message() {
        let prompt = vec![user("1", vec![]), user("2", vec![])];
        let edited = append_context(&prompt, &["ctx".into()]);
        assert_eq!(
            edited[1].content()[0],
            ContentBlock::Text { text: "ctx".into() }
        );
    }

    #[test]
    fn accepts_only_declared_prompt_result_fields() {
        assert_eq!(
            accept_prompt_submit(&json!({"drop":"no"}), "orig"),
            PromptSubmitResult::Drop { drop: "no".into() }
        );
        assert_eq!(
            accept_prompt_submit(&json!({"text":1,"context":["a",2,"b"]}), "orig"),
            PromptSubmitResult::Text {
                text: "orig".into(),
                context: Some(vec!["a".into(), "b".into()])
            }
        );
    }

    #[test]
    fn config_validation_has_exact_wording() {
        assert_eq!(
            assert_positive("hookTimeoutMs", 0.0).unwrap_err(),
            "claude-code-mods: hookTimeoutMs must be a positive number of milliseconds"
        );
    }
}
