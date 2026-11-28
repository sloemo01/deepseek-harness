//! Computer Use presentation over the pending-question answer channel
//! (`client/ApplicationApproval.tsx`). The selection predicate and answer-card
//! field assembly are exact; rendering is the integrator's GPUI adapter.

use dsh_prelude::serde::{Deserialize, Serialize};

pub const APP_ACCESS_QUESTION_ID: &str = "cua-app-access";
pub const SYSTEM_INPUT_QUESTION_ID: &str = "cua-system-input";

/// Minimal shape of a pending question relevant to selection.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PendingQuestion {
    pub id: String,
    pub question: String,
    pub detail: Option<String>,
    pub intent: Option<ApprovalIntent>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ApprovalIntent {
    pub kind: String,
    pub approve: String,
    pub reject: String,
    pub always: Option<String>,
    pub subject: Option<String>,
    pub display: Option<ApprovalDisplay>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ApprovalDisplay {
    pub question: LocalizedWire,
    pub detail: Option<LocalizedWire>,
    pub approve: Option<LocalizedWire>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LocalizedWire {
    pub en: String,
    #[serde(flatten)]
    pub others: std::collections::BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PendingInteraction {
    pub kind: String,
    pub key: String,
    pub channel_open: bool,
    pub closed: bool,
    pub questions: Vec<PendingQuestion>,
}

/// Select application access and system-input questions; other interactions keep
/// their renderer.
pub fn select_application_approval(pending: &PendingInteraction) -> bool {
    if pending.kind != "question" || pending.questions.len() != 1 {
        return false;
    }
    let item = &pending.questions[0];
    if item.id != APP_ACCESS_QUESTION_ID && item.id != SYSTEM_INPUT_QUESTION_ID {
        return false;
    }
    item.intent
        .as_ref()
        .is_some_and(|intent| intent.kind == "approval")
}

/// Fields passed to the shared `conversation.approval.card` render factory.
#[derive(Clone, Debug, PartialEq)]
pub struct ApprovalCard {
    pub request_key: String,
    pub warning: Option<ApprovalWarning>,
    pub title: String,
    pub description: Option<String>,
    pub subject: Option<String>,
    pub allow_label: String,
    pub can_answer: bool,
    pub answers: ApprovalAnswers,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ApprovalWarning {
    pub label: String,
    pub title: String,
    pub detail: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ApprovalAnswers {
    pub allow: String,
    pub reject: String,
    pub always: Option<String>,
}

/// Assemble the approval card exactly as `ApplicationApproval` does: risk copy only
/// for application access, display overrides before question fallback, and the
/// answer channel availability rule.
/// `t` resolves namespace copy; `resolve_text` resolves localized wire text in the
/// active Client locale.
pub fn assemble_approval_card(
    pending: &PendingInteraction,
    resolve_text: impl Fn(&LocalizedWire) -> String,
    risk_copy: Option<ApprovalWarning>,
) -> Option<ApprovalCard> {
    if !select_application_approval(pending) {
        return None;
    }
    let item = &pending.questions[0];
    let intent = item.intent.as_ref()?;
    let title = match &intent.display {
        Some(display) => resolve_text(&display.question),
        None => item.question.clone(),
    };
    let description = item.detail.as_ref().map(|detail| match &intent.display {
        Some(display) => match &display.detail {
            Some(localized) => resolve_text(localized),
            None => detail.clone(),
        },
        None => detail.clone(),
    });
    let allow_label = match &intent.display {
        Some(display) => match &display.approve {
            Some(localized) => resolve_text(localized),
            None => intent.approve.clone(),
        },
        None => intent.approve.clone(),
    };
    Some(ApprovalCard {
        request_key: pending.key.clone(),
        warning: if item.id == APP_ACCESS_QUESTION_ID {
            risk_copy
        } else {
            None
        },
        title,
        description,
        subject: intent.subject.clone(),
        allow_label,
        can_answer: pending.channel_open && !pending.closed,
        answers: ApprovalAnswers {
            allow: intent.approve.clone(),
            reject: intent.reject.clone(),
            always: intent.always.clone(),
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pending(id: &str) -> PendingInteraction {
        PendingInteraction {
            kind: "question".into(),
            key: "k".into(),
            channel_open: true,
            closed: false,
            questions: vec![PendingQuestion {
                id: id.into(),
                question: "Q".into(),
                detail: Some("D".into()),
                intent: Some(ApprovalIntent {
                    kind: "approval".into(),
                    approve: "A".into(),
                    reject: "R".into(),
                    always: None,
                    subject: None,
                    display: None,
                }),
            }],
        }
    }

    fn english_only() -> impl Fn(&LocalizedWire) -> String {
        |wire: &LocalizedWire| wire.en.clone()
    }

    #[test]
    fn selection_requires_single_cua_approval_question() {
        assert!(select_application_approval(&pending("cua-app-access")));
        assert!(select_application_approval(&pending("cua-system-input")));
        assert!(!select_application_approval(&pending("other")));
        let mut multi = pending("cua-app-access");
        multi.questions.push(multi.questions[0].clone());
        assert!(!select_application_approval(&multi));
        let mut wrong_kind = pending("cua-app-access");
        wrong_kind.kind = "input".into();
        assert!(!select_application_approval(&wrong_kind));
    }

    #[test]
    fn warning_only_attaches_to_application_access() {
        let risk = Some(ApprovalWarning {
            label: "Risks".into(),
            title: "Computer use risks".into(),
            detail: "detail".into(),
        });
        let card = assemble_approval_card(&pending("cua-app-access"), english_only(), risk.clone())
            .unwrap();
        assert_eq!(card.warning, risk);
        let system =
            assemble_approval_card(&pending("cua-system-input"), english_only(), risk).unwrap();
        assert_eq!(system.warning, None);
    }

    #[test]
    fn display_overrides_question_copy() {
        let mut item = pending("cua-system-input");
        item.questions[0].intent.as_mut().unwrap().display = Some(ApprovalDisplay {
            question: LocalizedWire {
                en: "DISPLAY-Q".into(),
                others: Default::default(),
            },
            detail: Some(LocalizedWire {
                en: "DISPLAY-D".into(),
                others: Default::default(),
            }),
            approve: Some(LocalizedWire {
                en: "DISPLAY-A".into(),
                others: Default::default(),
            }),
        });
        let card = assemble_approval_card(&item, english_only(), None).unwrap();
        assert_eq!(card.title, "DISPLAY-Q");
        assert_eq!(card.description.as_deref(), Some("DISPLAY-D"));
        assert_eq!(card.allow_label, "DISPLAY-A");
    }

    #[test]
    fn answer_availability_follows_channel_and_closure() {
        let mut closed = pending("cua-app-access");
        closed.closed = true;
        assert!(
            !assemble_approval_card(&closed, english_only(), None)
                .unwrap()
                .can_answer
        );
        let mut no_channel = pending("cua-app-access");
        no_channel.channel_open = false;
        assert!(
            !assemble_approval_card(&no_channel, english_only(), None)
                .unwrap()
                .can_answer
        );
    }
}
