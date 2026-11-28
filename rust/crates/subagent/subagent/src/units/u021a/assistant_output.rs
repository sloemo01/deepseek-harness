//! Canonical selection of a child's final assistant output.

use dsh_core::events::EventEnvelope;
use dsh_llm_llm::units::u085a::assistant_stream::{
    AssistantStreamRecord, join_assistant_stream_text,
};
use dsh_llm_llm::units::u085a::types::ContentBlock;
use dsh_prelude::serde_json;

/// Incremental fold of the selection rule used by backends that observe a
/// child's output as it streams.
#[derive(Debug, Default)]
pub struct AssistantOutputFold {
    message: Option<Vec<ContentBlock>>,
    partial: Vec<String>,
}

impl AssistantOutputFold {
    pub fn new() -> Self {
        Self::default()
    }

    /// Fold one session event: a non-empty assistant message becomes the
    /// candidate final answer, while its embedded stream and any log-only attempt
    /// extend the streamed fallback.
    pub fn push(&mut self, event: &EventEnvelope) {
        if event.kind == "assistant/message" {
            if let Some(content_value) = event
                .data
                .get("message")
                .and_then(|message| message.get("content"))
                && let Ok(content) =
                    serde_json::from_value::<Vec<ContentBlock>>(content_value.clone())
                && !content.is_empty()
            {
                self.message = Some(content);
            }
        }
        if event.kind == "assistant/message" || event.kind == "assistant/attempt" {
            if let Some(stream_value) = event.data.get("stream")
                && let Ok(stream) =
                    serde_json::from_value::<Vec<AssistantStreamRecord>>(stream_value.clone())
            {
                self.push_text(&join_assistant_stream_text(&stream));
            }
        }
    }

    /// Extend the streamed fallback with text observed outside session events.
    pub fn push_text(&mut self, text: &str) {
        if !text.is_empty() {
            self.partial.push(text.to_owned());
        }
    }

    /// Select the final output folded so far.
    pub fn collect(&self) -> Option<Vec<ContentBlock>> {
        if let Some(message) = &self.message {
            return Some(message.clone());
        }
        let text = self.partial.concat();
        (!text.is_empty()).then(|| vec![ContentBlock::Text { text }])
    }
}

/// Apply the selection rule to one complete child-owned event suffix.
pub fn final_assistant_output(events: &[EventEnvelope]) -> Option<Vec<ContentBlock>> {
    let mut fold = AssistantOutputFold::new();
    for event in events {
        fold.push(event);
    }
    fold.collect()
}
