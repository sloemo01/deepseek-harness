//! System prompt and user-input framing, verbatim from the oracle.

use serde::Serialize;

use super::config::ResolvedConfig;
use super::types::SessionTitleUserMessage;

/// Language-aware system instruction, with stability rules when a provider
/// title is anchored. Exact port of `systemPrompt` in the oracle; every line
/// is model-visible text pinned verbatim.
pub fn system_prompt(config: &ResolvedConfig, has_current_title: bool) -> String {
    let mut lines = vec![
        "Create a concise title for an AI coding-assistant session from the supplied human messages.".to_string(),
        "Return only the title on one line, **in plain text of natural language**, with no quotes, prefix, explanation, Markdown, XML, or terminal control codes. No code is allowed.".to_string(),
        "Use the language of the messages.".to_string(),
        format!(
            "Aim for about {} words in non-CJK languages or {} CJK characters.",
            config.target_words, config.target_cjk_characters
        ),
        "If the messages give little to name, still return a short best-effort title, such as Greeting, instead of explaining.".to_string(),
    ];
    if has_current_title {
        lines.push(
            "An existing title is supplied as currentTitle. If it still accurately describes the main topic or task, return it exactly unchanged.".to_string(),
        );
        lines.push(
            "Follow-up questions, additional details within the same topic, acknowledgements such as \"thanks\", and requests to continue do not by themselves justify a title change.".to_string(),
        );
        lines.push(
            "Do not reword, polish, shorten, or replace synonyms in an adequate title. Keeping its exact wording takes priority over the target length.".to_string(),
        );
        lines.push(
            "Change the title only when the messages materially change or expand the main topic or task so that the existing title is no longer accurate.".to_string(),
        );
    }
    lines.join("\n")
}

/// One message as serialized into the model-visible JSON framing. Field
/// order is `seq` then `text`, matching the oracle's `SessionTitleUserMessage`
/// object shape under `JSON.stringify`.
#[derive(Serialize)]
struct FramedMessage<'a> {
    seq: u64,
    text: &'a str,
}

/// JSON object shape when an anchor title exists; field order matches the
/// oracle's `{ currentTitle, messages }` literal.
#[derive(Serialize)]
struct FramedUpdate<'a> {
    #[serde(rename = "currentTitle")]
    current_title: &'a str,
    messages: Vec<FramedMessage<'a>>,
}

/// Frame messages as JSON so user text cannot break structural delimiters.
/// Exact port of `frameMessages` in the oracle: compact `JSON.stringify`
/// output, keys in literal order.
pub fn frame_messages(messages: &[SessionTitleUserMessage], current_title: Option<&str>) -> String {
    let framed: Vec<FramedMessage<'_>> = messages
        .iter()
        .map(|m| FramedMessage {
            seq: m.seq,
            text: &m.text,
        })
        .collect();
    match current_title {
        Some(anchor) => {
            let update = FramedUpdate {
                current_title: anchor,
                messages: framed,
            };
            format!(
                "Update the session title from this JSON object:\n{}",
                serde_json::to_string(&update).expect("framed update serialization is infallible")
            )
        }
        None => format!(
            "Generate the session title from this JSON array of human messages:\n{}",
            serde_json::to_string(&framed).expect("framed messages serialization is infallible")
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> ResolvedConfig {
        ResolvedConfig {
            max_input_bytes: 8192,
            max_output_tokens: 64,
            timeout_ms: 15000,
            provider: None,
            model: None,
            target_words: 6,
            target_cjk_characters: 14,
        }
    }

    #[test]
    fn system_prompt_without_anchor() {
        let prompt = system_prompt(&config(), false);
        assert!(prompt.starts_with("Create a concise title for an AI coding-assistant session from the supplied human messages.\n"));
        assert!(
            prompt.contains("Aim for about 6 words in non-CJK languages or 14 CJK characters.")
        );
        assert!(!prompt.contains("currentTitle"));
        assert_eq!(prompt.lines().count(), 5);
    }

    #[test]
    fn system_prompt_with_anchor_appends_stability_rules() {
        let prompt = system_prompt(&config(), true);
        assert_eq!(prompt.lines().count(), 9);
        assert!(prompt.contains("return it exactly unchanged."));
        assert!(
            prompt.contains("Keeping its exact wording takes priority over the target length.")
        );
    }

    #[test]
    fn frames_messages_as_json_array() {
        let messages = vec![
            SessionTitleUserMessage {
                seq: 3,
                text: "hello \"world\"\nline".to_string(),
            },
            SessionTitleUserMessage {
                seq: 7,
                text: "second".to_string(),
            },
        ];
        assert_eq!(
            frame_messages(&messages, None),
            "Generate the session title from this JSON array of human messages:\n[{\"seq\":3,\"text\":\"hello \\\"world\\\"\\nline\"},{\"seq\":7,\"text\":\"second\"}]"
        );
    }

    #[test]
    fn frames_update_with_current_title() {
        let messages = vec![SessionTitleUserMessage {
            seq: 1,
            text: "hi".to_string(),
        }];
        assert_eq!(
            frame_messages(&messages, Some("Greeting")),
            "Update the session title from this JSON object:\n{\"currentTitle\":\"Greeting\",\"messages\":[{\"seq\":1,\"text\":\"hi\"}]}"
        );
    }
}
