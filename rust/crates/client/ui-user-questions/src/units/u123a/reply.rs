//! Answered-question replies (`question-reply.ts`).

use dsh_ui_prelude::serde_json::{self, Value};

use super::l10n::t;

#[derive(Clone, Debug, PartialEq)]
pub struct ReplyQuestion {
    pub id: String,
    pub question: String,
    pub header: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ReplyAnswer {
    pub id: String,
    pub selected: Vec<String>,
    pub custom: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct QuestionReply {
    pub call_id: String,
    pub questions: Vec<ReplyQuestion>,
    pub answers: Vec<ReplyAnswer>,
    pub text: String,
    pub time: i64,
}

fn str_field(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(str::to_string)
}

/// Question/answer pairs from the reply's JSON text; malformed entries are skipped.
pub fn reply_pairs_of(text: &str) -> (Vec<ReplyQuestion>, Vec<ReplyAnswer>) {
    let Ok(value) = serde_json::from_str::<Value>(text) else {
        return (vec![], vec![]);
    };
    let Some(qs) = value.get("questions").and_then(Value::as_array) else {
        return (vec![], vec![]);
    };
    let questions = qs
        .iter()
        .filter_map(|q| {
            Some(ReplyQuestion {
                id: str_field(q, "id")?,
                question: str_field(q, "question")?,
                header: str_field(q, "header"),
            })
        })
        .collect();
    let answers = value
        .get("answers")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|x| {
                    let selected = x.get("selected")?.as_array()?;
                    Some(ReplyAnswer {
                        id: str_field(x, "id")?,
                        selected: selected
                            .iter()
                            .filter_map(Value::as_str)
                            .map(str::to_string)
                            .collect(),
                        custom: str_field(x, "custom"),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    (questions, answers)
}

/// Selected options followed by the trimmed custom answer, when non-empty.
pub fn reply_answer_values(data: &QuestionReply, id: &str) -> Vec<String> {
    let answer = data.answers.iter().find(|a| a.id == id);
    let mut values = answer.map(|a| a.selected.clone()).unwrap_or_default();
    if let Some(custom) = answer
        .and_then(|a| a.custom.as_deref())
        .map(str::trim)
        .filter(|c| !c.is_empty())
    {
        values.push(custom.to_string());
    }
    values
}

/// Clipboard projection: `header — question` then the answer line, blank-line separated.
pub fn reply_clipboard_text(data: &QuestionReply, lang: &str) -> String {
    if data.questions.is_empty() {
        return data.text.clone();
    }
    data.questions
        .iter()
        .map(|q| {
            let values = reply_answer_values(data, &q.id);
            let heading = match &q.header {
                Some(h) if !h.is_empty() && *h != q.question => format!("{h} — {}", q.question),
                _ => q.question.clone(),
            };
            let answer = if values.is_empty() {
                t(lang, "reply.skipped", &[])
            } else {
                format!("{}{}", t(lang, "reply.answerLabel", &[]), values.join(", "))
            };
            format!("{heading}\n{answer}")
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// `user/message` source of an answered reply: `(callId)` when `kind: 'user-question-reply'`.
pub fn reply_source(data: &Value) -> Option<String> {
    let s = data.get("source")?;
    (s.get("kind")?.as_str()? == "user-question-reply" && s.get("outcome")?.as_str()? == "answered")
        .then(|| str_field(s, "callId"))
        .flatten()
}

/// Build the reply node from a `user/message` event, or `None` for other messages.
pub fn reply_from_event(data: &Value, time: i64) -> Option<QuestionReply> {
    let call_id = reply_source(data)?;
    let text = data
        .get("content")
        .and_then(Value::as_array)
        .map(|c| {
            c.iter()
                .filter_map(|b| b.get("text").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join("")
        })
        .unwrap_or_default();
    let (questions, answers) = reply_pairs_of(&text);
    Some(QuestionReply {
        call_id,
        questions,
        answers,
        text,
        time,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_ui_prelude::serde_json::json;

    #[test]
    fn parses_and_projects_clipboard() {
        let text = json!({"questions":[{"id":"a","question":"Color?","header":"Pick"},{"id":"b","question":"Size?"}],"answers":[{"id":"a","selected":["red"],"custom":"  teal "}]}).to_string();
        let data = reply_from_event(&json!({"source":{"kind":"user-question-reply","callId":"c","outcome":"answered"},"content":[{"type":"text","text":text}]}), 0).unwrap();
        assert_eq!(reply_answer_values(&data, "a"), vec!["red", "teal"]);
        let clip = reply_clipboard_text(&data, "en");
        assert!(clip.starts_with("Pick — Color?\n"));
        assert!(clip.contains("red, teal"));
        assert!(reply_from_event(&json!({"source":{"kind":"user"}}), 0).is_none());
    }
}
