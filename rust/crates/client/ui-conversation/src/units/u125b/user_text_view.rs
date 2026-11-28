//! User-text evaluation owner and native inline presentation.

use std::rc::Rc;
use std::sync::Arc;

use dsh_prelude::serde_json::Value;
use dsh_ui_prelude::gpui::{AnyElement, App, IntoElement, ParentElement, Styled, div, px};

use crate::units::u117a::draft::utf16_slice;
use crate::units::u117a::draft_editor::ReferenceAppearance;
use crate::units::u117a::user_text_document::{
    UserTextDocument, UserTextDocumentInput, UserTextFacts, UserTextNode, UserTextRule,
    UserTextTransformError,
};

use super::chips::{ReferenceChipProps, reference_chip};

/// Owner payload passed to one business node slot.
#[derive(Clone, Debug, PartialEq)]
pub struct UserTextNodeOwner {
    pub node: UserTextNode,
    pub raw: String,
    pub interactive: bool,
}

/// Node renderer seam for `conversation.user.text.node`. Returning `None`
/// selects the oracle fallback (`UserTextRun` over display-or-raw text).
pub type UserTextNodeRenderer = Rc<dyn Fn(&UserTextNodeOwner, &App) -> Option<AnyElement>>;

/// Per-document evaluator owner matching `createUserTextEvaluator`'s memoized
/// document: rule/query reuse and Facts invalidation live in `UserTextDocument`.
pub struct UserTextPresenter {
    document: UserTextDocument,
    rules: Vec<Arc<UserTextRule>>,
}

impl UserTextPresenter {
    pub fn new(mut rules: Vec<Arc<UserTextRule>>) -> Self {
        rules.sort_by_key(|rule| rule.order);
        Self {
            document: UserTextDocument::default(),
            rules,
        }
    }

    pub fn evaluate(
        &mut self,
        text: &str,
        facts: UserTextFacts,
    ) -> Result<Vec<UserTextNode>, UserTextTransformError> {
        self.document.evaluate(
            &UserTextDocumentInput {
                text: text.to_owned(),
                facts,
            },
            &self.rules,
        )
    }
}

/// Result of transform evaluation. A failure retains no partial node list;
/// presentation falls back to the entire original text.
#[derive(Clone, Debug)]
pub struct UserTextEvaluation {
    pub nodes: Option<Vec<UserTextNode>>,
    pub error: Option<UserTextTransformError>,
}

impl UserTextEvaluation {
    pub fn evaluate(presenter: &mut UserTextPresenter, text: &str, facts: UserTextFacts) -> Self {
        match presenter.evaluate(text, facts) {
            Ok(nodes) => Self {
                nodes: Some(nodes),
                error: None,
            },
            Err(error) => Self {
                nodes: None,
                error: Some(error),
            },
        }
    }
}

fn user_text_run(text: impl Into<String>, cx: &App) -> AnyElement {
    let _ = cx;
    div().child(text.into()).into_any_element()
}

/// Display an unmatched substring without business interpretation.
pub fn plain_user_text(node: &UserTextNode, cx: &App) -> AnyElement {
    let display = node
        .data
        .get("display")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .or_else(|| {
            node.data
                .get("text")
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .unwrap_or_default();
    user_text_run(display, cx)
}

/// Display a confirmed Session label without inventing navigation behavior.
pub fn session_reference(node: &UserTextNode, raw: &str, cx: &App) -> AnyElement {
    let _title = raw;
    reference_chip(
        &ReferenceChipProps {
            label: node
                .data
                .get("label")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            appearance: Some(ReferenceAppearance::Session),
            invalid: false,
        },
        cx,
    )
    .into_any_element()
}

/// Render original text through business node slots with raw-text fallbacks.
/// `ellipsis` selects the exact single-line truncating treatment; otherwise
/// the root is display-contents-like (a zero-impact native flow container).
pub fn user_text(
    original_text: &str,
    evaluation: &UserTextEvaluation,
    interactive: bool,
    ellipsis: bool,
    render_node: Option<&UserTextNodeRenderer>,
    cx: &App,
) -> impl IntoElement {
    let mut children: Vec<AnyElement> = Vec::new();
    if let Some(nodes) = &evaluation.nodes {
        for node in nodes {
            let raw = utf16_slice(original_text, node.start, node.end).unwrap_or_default();
            let owner = UserTextNodeOwner {
                node: node.clone(),
                raw: raw.clone(),
                interactive,
            };
            let rendered = render_node.and_then(|render| render(&owner, cx));
            children.push(rendered.unwrap_or_else(|| {
                if node.id == "text" {
                    plain_user_text(node, cx)
                } else {
                    user_text_run(raw, cx)
                }
            }));
        }
    } else {
        children.push(user_text_run(original_text.to_owned(), cx));
    }

    let root = div().min_w_0().max_w_full();
    if ellipsis {
        root.block()
            .overflow_hidden()
            .whitespace_nowrap()
            .children(children)
    } else {
        root.flex()
            .flex_wrap()
            .items_baseline()
            .gap(px(0.0))
            .children(children)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use dsh_prelude::serde_json::json;

    use super::*;
    use crate::units::u125b::user_text_rules::session_reference_rule;

    #[test]
    fn presenter_evaluates_and_reuses_document_rules() {
        let mut presenter = UserTextPresenter::new(vec![session_reference_rule()]);
        let facts = BTreeMap::from([("sessionLabels".into(), json!(["types"]))]);
        let nodes = presenter
            .evaluate("see @types", facts.clone())
            .expect("evaluate");
        assert!(nodes.iter().any(|node| node.id == "session"));
        let again = presenter.evaluate("see @types", facts).expect("evaluate");
        assert_eq!(nodes, again);
    }

    #[test]
    fn evaluation_failure_carries_error_and_no_nodes() {
        let failing = Arc::new(UserTextRule::new("broken", 0, |_text, _from, _context| {
            Err("boom".to_owned())
        }));
        let mut presenter = UserTextPresenter::new(vec![failing]);
        let evaluation = UserTextEvaluation::evaluate(&mut presenter, "abc", BTreeMap::new());
        assert!(evaluation.nodes.is_none());
        assert_eq!(
            evaluation.error.map(|error| error.rule_id),
            Some("broken".into())
        );
    }
}
