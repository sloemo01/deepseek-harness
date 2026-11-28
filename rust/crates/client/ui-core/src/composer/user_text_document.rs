//! Per-document candidate reconciliation, query coverage, tracked facts, and
//! JSON identity reuse for user-text transforms.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::composer::draft::utf16_slice;

/// Caller-supplied readonly JSON facts. Missing keys are observable absence.
pub type UserTextFacts = BTreeMap<String, Value>;

/// Original UTF-16 text and readonly facts.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct UserTextDocumentInput {
    pub text: String,
    #[serde(default)]
    pub facts: UserTextFacts,
}

/// Discriminated JSON node over a nonempty half-open UTF-16 range.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UserTextNode {
    pub id: String,
    pub start: usize,
    pub end: usize,
    pub data: Value,
}

impl UserTextNode {
    pub fn text(text: &str, start: usize, end: usize) -> Self {
        Self {
            id: "text".into(),
            start,
            end,
            data: json!({ "text": utf16_slice(text, start, end).unwrap_or_default() }),
        }
    }
}

/// Facts reader valid only during its owning synchronous query.
pub struct UserTextTransformContext<'a> {
    facts: &'a UserTextFacts,
    reads: &'a RefCell<HashMap<String, Option<Value>>>,
    active: &'a Cell<bool>,
}

impl<'a> UserTextTransformContext<'a> {
    /// Record a field dependency, including absence.
    pub fn read(&self, key: &str) -> Option<Value> {
        if !self.active.get() {
            panic!("user-text transform context is closed; read is synchronous only");
        }
        let value = self.facts.get(key).cloned();
        self.reads
            .borrow_mut()
            .insert(key.to_owned(), value.clone());
        value
    }
}

/// One forward matcher for business references or text replacements.
pub struct UserTextRule {
    pub id: String,
    pub order: i32,
    matcher: Box<
        dyn Fn(&str, usize, &UserTextTransformContext<'_>) -> Result<Option<UserTextNode>, String>
            + Send
            + Sync,
    >,
}

impl UserTextRule {
    pub fn new(
        id: impl Into<String>,
        order: i32,
        matcher: impl Fn(
            &str,
            usize,
            &UserTextTransformContext<'_>,
        ) -> Result<Option<UserTextNode>, String>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            order,
            matcher: Box::new(matcher),
        }
    }
}

/// Transform failure carrying the rule id and original cause text.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("user-text rule \"{rule_id}\" failed to evaluate: {cause}")]
pub struct UserTextTransformError {
    pub rule_id: String,
    pub cause: String,
}

#[derive(Clone)]
struct Query {
    from: usize,
    node: Option<UserTextNode>,
    error: Option<UserTextTransformError>,
}

struct Matcher {
    definition: Arc<UserTextRule>,
    reads: HashMap<String, Option<Value>>,
    queries: Vec<Query>,
}

/// Data-layer cache owned by one caller; initialization and refresh share one reconciliation.
#[derive(Default)]
pub struct UserTextDocument {
    text: Option<String>,
    rules: Option<Vec<Arc<UserTextRule>>>,
    initial: Vec<UserTextNode>,
    output: Vec<UserTextNode>,
    matchers: HashMap<String, Matcher>,
    complete: bool,
    evaluating: bool,
}

impl UserTextDocument {
    /// Reconcile original text using current rule definitions and valid query records.
    /// Failures retain caches but publish no partial result.
    pub fn evaluate(
        &mut self,
        input: &UserTextDocumentInput,
        rules: &[Arc<UserTextRule>],
    ) -> Result<Vec<UserTextNode>, UserTextTransformError> {
        if self.evaluating {
            panic!("user-text document evaluation cannot be reentrant");
        }
        self.evaluating = true;
        let result = (|| {
            let (changed, matcher_order) = self.prepare(input, rules);
            if !changed && self.complete {
                return Ok(self.output.clone());
            }
            self.complete = false;
            let nodes = self.reconcile(input, &matcher_order)?;
            self.output = align_nodes(nodes, &self.output, &self.initial);
            self.complete = true;
            Ok(self.output.clone())
        })();
        self.evaluating = false;
        result
    }

    fn prepare(
        &mut self,
        input: &UserTextDocumentInput,
        rules: &[Arc<UserTextRule>],
    ) -> (bool, Vec<String>) {
        let same_rules = self.rules.as_ref().is_some_and(|previous| {
            previous.len() == rules.len()
                && previous
                    .iter()
                    .zip(rules)
                    .all(|(left, right)| Arc::ptr_eq(left, right))
        });
        let mut changed = !same_rules;
        if self.text.as_deref() != Some(input.text.as_str()) {
            changed = true;
            self.text = Some(input.text.clone());
            self.matchers.clear();
            self.initial = if input.text.is_empty() {
                Vec::new()
            } else {
                vec![UserTextNode::text(
                    &input.text,
                    0,
                    crate::composer::draft::utf16_len(&input.text),
                )]
            };
            self.output = self.initial.clone();
        }
        let mut order = Vec::with_capacity(rules.len());
        for definition in rules {
            let recreate = match self.matchers.get(&definition.id) {
                None => true,
                Some(matcher) => {
                    !Arc::ptr_eq(&matcher.definition, definition)
                        || facts_changed(&matcher.reads, input)
                }
            };
            if recreate {
                self.matchers.insert(
                    definition.id.clone(),
                    Matcher {
                        definition: Arc::clone(definition),
                        reads: HashMap::new(),
                        queries: Vec::new(),
                    },
                );
                changed = true;
            }
            order.push(definition.id.clone());
        }
        let ids: std::collections::HashSet<_> = rules.iter().map(|rule| rule.id.as_str()).collect();
        self.matchers.retain(|id, _| ids.contains(id.as_str()));
        self.rules = Some(rules.to_vec());
        (changed, order)
    }

    fn reconcile(
        &mut self,
        input: &UserTextDocumentInput,
        matcher_order: &[String],
    ) -> Result<Vec<UserTextNode>, UserTextTransformError> {
        let mut nodes = Vec::new();
        let mut cursor = 0usize;
        let mut added: HashMap<String, Vec<Query>> = HashMap::new();
        let mut heads: HashMap<String, (isize, Option<Query>)> = matcher_order
            .iter()
            .map(|id| (id.clone(), (-1, None)))
            .collect();

        let mut failure = None;
        loop {
            let mut winner: Option<UserTextNode> = None;
            for id in matcher_order {
                let matcher = self.matchers.get_mut(id).expect("prepared matcher");
                let (index, head) = heads.entry(id.clone()).or_insert((-1, None));
                match next_candidate(matcher, index, head, input, cursor, &mut added) {
                    Ok(node) => {
                        if let Some(node) = node
                            && winner
                                .as_ref()
                                .is_none_or(|current| node.start < current.start)
                        {
                            winner = Some(node);
                        }
                    }
                    Err(error) => {
                        failure = Some(error);
                        break;
                    }
                }
            }
            if failure.is_some() {
                break;
            }
            let Some(winner) = winner else {
                if cursor < crate::composer::draft::utf16_len(&input.text) {
                    nodes.push(UserTextNode::text(
                        &input.text,
                        cursor,
                        crate::composer::draft::utf16_len(&input.text),
                    ));
                }
                break;
            };
            if cursor < winner.start {
                nodes.push(UserTextNode::text(&input.text, cursor, winner.start));
            }
            cursor = winner.end;
            nodes.push(winner);
        }

        for (id, queries) in added {
            if queries.is_empty() {
                continue;
            }
            if let Some(matcher) = self.matchers.get_mut(&id) {
                matcher.queries = merge_queries(&matcher.queries, &queries);
            }
        }
        if let Some(error) = failure {
            return Err(error);
        }
        Ok(nodes)
    }
}

fn facts_changed(reads: &HashMap<String, Option<Value>>, input: &UserTextDocumentInput) -> bool {
    reads
        .iter()
        .any(|(key, value)| input.facts.get(key).cloned() != *value)
}

fn with_facts<T>(
    input: &UserTextDocumentInput,
    reads: &RefCell<HashMap<String, Option<Value>>>,
    run: impl FnOnce(&UserTextTransformContext<'_>) -> T,
) -> T {
    let active = Cell::new(true);
    let context = UserTextTransformContext {
        facts: &input.facts,
        reads,
        active: &active,
    };
    let result = run(&context);
    active.set(false);
    result
}

fn next_candidate(
    matcher: &mut Matcher,
    index: &mut isize,
    head: &mut Option<Query>,
    input: &UserTextDocumentInput,
    cursor: usize,
    added: &mut HashMap<String, Vec<Query>>,
) -> Result<Option<UserTextNode>, UserTextTransformError> {
    if head.is_none()
        || head
            .as_ref()
            .and_then(|query| query.node.as_ref())
            .is_some_and(|node| node.start < cursor)
    {
        let mut next_index = *index + 1;
        while matcher
            .queries
            .get(next_index as usize)
            .is_some_and(|query| query.from <= cursor)
        {
            next_index += 1;
        }
        *index = next_index - 1;
        let recorded = if *index >= 0 {
            matcher.queries.get(*index as usize).cloned()
        } else {
            None
        };
        let can_reuse = recorded.as_ref().is_some_and(|query| {
            if query.error.is_some() {
                query.from == cursor
            } else {
                query.node.as_ref().is_none_or(|node| node.start >= cursor)
            }
        });
        if can_reuse {
            *head = recorded;
        } else {
            let reads = RefCell::new(std::mem::take(&mut matcher.reads));
            let evaluated = with_facts(input, &reads, |context| {
                (matcher.definition.matcher)(&input.text, cursor, context)
            });
            matcher.reads = reads.into_inner();
            let query = match evaluated {
                Ok(node) => {
                    if let Some(node) = &node {
                        if let Err(cause) =
                            validate_candidate(&input.text, &matcher.definition.id, cursor, node)
                        {
                            Query {
                                from: cursor,
                                node: None,
                                error: Some(UserTextTransformError {
                                    rule_id: matcher.definition.id.clone(),
                                    cause,
                                }),
                            }
                        } else {
                            Query {
                                from: cursor,
                                node: Some(node.clone()),
                                error: None,
                            }
                        }
                    } else {
                        Query {
                            from: cursor,
                            node,
                            error: None,
                        }
                    }
                }
                Err(cause) => Query {
                    from: cursor,
                    node: None,
                    error: Some(UserTextTransformError {
                        rule_id: matcher.definition.id.clone(),
                        cause,
                    }),
                },
            };
            added
                .entry(matcher.definition.id.clone())
                .or_default()
                .push(query.clone());
            *head = Some(query);
        }
    }
    if let Some(error) = head.as_ref().and_then(|query| query.error.clone()) {
        return Err(error);
    }
    Ok(head.as_ref().and_then(|query| query.node.clone()))
}

fn validate_candidate(
    text: &str,
    rule_id: &str,
    from: usize,
    node: &UserTextNode,
) -> Result<(), String> {
    let text_len = crate::composer::draft::utf16_len(text);
    if node.start < from || node.end <= node.start || node.end > text_len {
        return Err(format!(
            "invalid candidate range [{}, {}); expected a nonempty range from {} to {}",
            node.start, node.end, from, text_len
        ));
    }
    if node.id == "text" {
        let expected = utf16_slice(text, node.start, node.end).unwrap_or_default();
        if node.data.get("text").and_then(Value::as_str) != Some(expected.as_str()) {
            return Err("text candidate must preserve its original substring".into());
        }
    } else if node.id != rule_id {
        return Err(format!("candidate must use rule ID \"{rule_id}\" or text"));
    }
    Ok(())
}

fn merge_queries(previous: &[Query], added: &[Query]) -> Vec<Query> {
    if previous.is_empty() {
        return added.to_vec();
    }
    let mut merged = Vec::new();
    let mut old_index = 0usize;
    for query in added {
        while old_index < previous.len() && previous[old_index].from < query.from {
            merged.push(previous[old_index].clone());
            old_index += 1;
        }
        merged.push(query.clone());
    }
    merged.extend_from_slice(&previous[old_index.min(previous.len())..]);
    merged
}

fn align_nodes(
    output: Vec<UserTextNode>,
    previous: &[UserTextNode],
    input: &[UserTextNode],
) -> Vec<UserTextNode> {
    // Rust values do not expose JavaScript object identity. Reusing logically
    // equal nodes still gives downstream equality and persistent ordering; the
    // input/previous fast paths preserve the exact vector when unchanged.
    if output == previous {
        return previous.to_vec();
    }
    if output == input {
        return input.to_vec();
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(text: &str) -> UserTextDocumentInput {
        UserTextDocumentInput {
            text: text.into(),
            facts: UserTextFacts::new(),
        }
    }

    #[test]
    fn empty_text_evaluates_to_empty_nodes() {
        let mut document = UserTextDocument::default();
        assert_eq!(document.evaluate(&input(""), &[]).unwrap(), vec![]);
    }

    #[test]
    fn unmatched_text_covers_the_complete_document() {
        let mut document = UserTextDocument::default();
        let nodes = document.evaluate(&input("hello"), &[]).unwrap();
        assert_eq!(nodes.len(), 1);
        assert_eq!(nodes[0].id, "text");
        assert_eq!(nodes[0].data["text"], "hello");
    }

    #[test]
    fn earliest_matching_rule_wins_and_text_fills_gaps() {
        let rule = Arc::new(UserTextRule::new("mention", 0, |text, from, _| {
            let bytes = text.as_bytes();
            let mut at = from.max(0);
            while at < text.len() && bytes[at] != b'@' {
                at += 1;
            }
            if at >= text.len() {
                return Ok(None);
            }
            Ok(Some(UserTextNode {
                id: "mention".into(),
                start: at,
                end: at + 2,
                data: json!({"name":"x"}),
            }))
        }));
        let mut document = UserTextDocument::default();
        let nodes = document.evaluate(&input("hi @x end"), &[rule]).unwrap();
        assert_eq!(
            nodes
                .iter()
                .map(|node| node.id.as_str())
                .collect::<Vec<_>>(),
            vec!["text", "mention", "text"]
        );
    }

    #[test]
    fn invalid_candidate_range_is_an_error_without_partial_output() {
        let rule = Arc::new(UserTextRule::new("bad", 0, |_, _, _| {
            Ok(Some(UserTextNode {
                id: "bad".into(),
                start: 0,
                end: 99,
                data: json!({}),
            }))
        }));
        let mut document = UserTextDocument::default();
        let error = document.evaluate(&input("x"), &[rule]).unwrap_err();
        assert_eq!(error.rule_id, "bad");
    }
}
