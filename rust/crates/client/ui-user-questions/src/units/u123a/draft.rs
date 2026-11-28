//! Question composer drafts (`draft-store.ts`, `QuestionComposer.tsx` draft rules).
//!
//! Progress persists per request key under `dsh.user-questions.drafts.v1`;
//! a stored entry is accepted only when it still matches the question batch.

use std::collections::BTreeMap;

use dsh_ui_prelude::serde::{Deserialize, Serialize};

pub const STORAGE_KEY: &str = "dsh.user-questions.drafts.v1";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_ui_prelude::serde")]
pub struct DraftAnswer {
    pub selected: Vec<String>,
    pub custom: String,
    pub skipped: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_ui_prelude::serde", rename_all = "lowercase")]
pub enum Wait {
    Editing,
    Waiting,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_ui_prelude::serde")]
pub struct DraftProgress {
    pub index: usize,
    pub drafts: Vec<DraftAnswer>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub wait: Option<Wait>,
}

impl DraftProgress {
    /// Persisted progress still describes a batch of `count` questions.
    pub fn fits(&self, count: usize) -> bool {
        self.index < count && self.drafts.len() == count
    }
}

/// One pending question as the composer reads it.
#[derive(Clone, Debug, PartialEq)]
pub struct PendingQuestion {
    pub id: String,
    pub question: String,
    pub header: Option<String>,
    pub options: Vec<String>,
    pub multi_select: bool,
}

/// Split a trailing `(recommended)` / `（推荐）` marker from an option label.
pub fn parse_recommended_label(label: &str) -> (String, bool) {
    let trimmed = label.trim_end();
    for (open, close) in [("(", ")"), ("（", "）")] {
        if let Some(body) = trimmed.strip_suffix(close) {
            if let Some(pos) = body.rfind(open) {
                let word = &body[pos + open.len()..];
                if word.eq_ignore_ascii_case("recommended") || word == "推荐" {
                    return (body[..pos].trim_end().to_string(), true);
                }
            }
        }
    }
    (label.to_string(), false)
}

/// Implicit selection: every marked choice of a multi-select, or a marked first choice.
pub fn recommended_options(q: &PendingQuestion) -> Vec<String> {
    let candidates = if q.multi_select {
        &q.options[..]
    } else {
        &q.options[..q.options.len().min(1)]
    };
    candidates
        .iter()
        .filter(|l| parse_recommended_label(l).1)
        .cloned()
        .collect()
}

/// Initial drafts: recorded review answers, else recommended options.
pub fn initial_drafts(
    questions: &[PendingQuestion],
    review: Option<&[(String, Vec<String>, Option<String>)]>,
) -> Vec<DraftAnswer> {
    questions
        .iter()
        .map(|q| {
            let recorded = review.and_then(|r| r.iter().find(|(id, ..)| *id == q.id));
            match recorded {
                Some((_, selected, custom)) => {
                    let custom = custom.clone().unwrap_or_default();
                    DraftAnswer {
                        skipped: selected.is_empty() && custom.is_empty(),
                        selected: selected.clone(),
                        custom,
                    }
                }
                None => DraftAnswer {
                    selected: if review.is_none() {
                        recommended_options(q)
                    } else {
                        vec![]
                    },
                    ..Default::default()
                },
            }
        })
        .collect()
}

/// Toggle an option: multi-select flips membership; single-select replaces.
pub fn toggle_option(draft: &mut DraftAnswer, label: &str, multi: bool) {
    draft.skipped = false;
    if multi {
        if let Some(i) = draft.selected.iter().position(|l| l == label) {
            draft.selected.remove(i);
        } else {
            draft.selected.push(label.to_string());
        }
    } else {
        draft.selected = vec![label.to_string()];
    }
}

/// Persisted per-request progress (`createQuestionDraftStore`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_ui_prelude::serde", rename_all = "camelCase")]
pub struct DraftStore {
    pub progress_by_request: BTreeMap<String, DraftProgress>,
}

impl DraftStore {
    pub fn replace(&mut self, key: &str, progress: DraftProgress) {
        self.progress_by_request.insert(key.to_string(), progress);
    }
    pub fn clear(&mut self, key: &str) {
        self.progress_by_request.remove(key);
    }
    pub fn prune(&mut self, keep: &[String]) {
        self.progress_by_request.retain(|k, _| keep.contains(k));
    }
    /// Stored progress valid for a batch of `count` questions.
    pub fn valid(&self, key: &str, count: usize) -> Option<&DraftProgress> {
        self.progress_by_request.get(key).filter(|p| p.fits(count))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recommended_labels_and_defaults() {
        assert_eq!(
            parse_recommended_label("Yes (Recommended)"),
            ("Yes".into(), true)
        );
        assert_eq!(parse_recommended_label("是（推荐）"), ("是".into(), true));
        assert_eq!(parse_recommended_label("No"), ("No".into(), false));
        let q = PendingQuestion {
            id: "a".into(),
            question: "?".into(),
            header: None,
            options: vec!["x".into(), "y (recommended)".into()],
            multi_select: false,
        };
        assert!(recommended_options(&q).is_empty());
        let mut d = initial_drafts(&[q], None).remove(0);
        toggle_option(&mut d, "x", false);
        assert_eq!(d.selected, vec!["x"]);
    }

    #[test]
    fn store_validates_batch_shape() {
        let mut s = DraftStore::default();
        s.replace(
            "k",
            DraftProgress {
                index: 1,
                drafts: vec![DraftAnswer::default(); 2],
                wait: Some(Wait::Editing),
            },
        );
        assert!(s.valid("k", 2).is_some());
        assert!(s.valid("k", 3).is_none());
        let json = dsh_ui_prelude::serde_json::to_string(&s).unwrap();
        assert!(json.contains("progressByRequest") && json.contains("\"editing\""));
        s.prune(&[]);
        assert!(s.progress_by_request.is_empty());
    }
}
