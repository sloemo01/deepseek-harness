//! Turn-local deliverables projection and inline-file mention resolution,
//! ported from `turn-deliverables.ts`.

use std::collections::{HashMap, HashSet};

use dsh_prelude::serde_json::{self, Value};

use super::wire::{
    basename, is_absolute_workspace_path, is_changes_event, is_presented_data,
    presented_file_from_json,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PresentedPath {
    pub path: String,
    pub description: Option<String>,
    pub seq: i64,
    pub index: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProducedPath {
    pub path: String,
    /// Legacy argument spelling when the settled mutation recorded a canonical target.
    pub argument_path: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChangesTurnData {
    pub seq: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DeliverablesTurnData {
    pub produced: Vec<ProducedPath>,
    pub presented: Option<Vec<PresentedPath>>,
    pub changes: Option<ChangesTurnData>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DeliverablesState {
    pub turn: i64,
    pub calls: HashMap<String, Option<String>>,
    pub produced: Vec<ProducedPath>,
    pub presented: Option<Vec<PresentedPath>>,
    pub changes: Option<ChangesTurnData>,
}

impl DeliverablesState {
    pub fn start(turn: i64) -> Self {
        Self {
            turn,
            ..Self::default()
        }
    }

    /// Record one root `tool/call`; unsupported and malformed calls still occupy
    /// their call-id bucket so a later result cannot be mistaken for a mutation.
    pub fn tool_call(&mut self, call_id: impl Into<String>, name: &str, args_raw: &str) {
        self.calls
            .insert(call_id.into(), mutation_path(name, args_raw));
    }

    /// Apply a `deliverables/presented` event. Invalid file entries are ignored;
    /// an event with no valid file leaves the turn unchanged.
    pub fn presented(&mut self, data: &Value, seq: i64) {
        if !is_presented_data(data) {
            return;
        }
        let mut valid = Vec::new();
        if let Some(files) = data.get("files").and_then(Value::as_array) {
            for (index, file) in files.iter().enumerate() {
                if let Some(file) = presented_file_from_json(file) {
                    valid.push(PresentedPath {
                        path: file.path,
                        description: file.description,
                        seq,
                        index: index as i64,
                    });
                }
            }
        }
        if valid.is_empty() {
            return;
        }
        self.presented.get_or_insert_with(Vec::new).extend(valid);
    }

    pub fn workspace_changes(&mut self, data: &Value, seq: i64) {
        if is_changes_event(data) {
            self.changes = Some(ChangesTurnData { seq });
        }
    }

    /// Apply one append-surface `tool/result`. The caller owns the session-event
    /// surface classification because the native Conversation seam is a cross-lane dependency.
    pub fn tool_result(&mut self, call_id: &str, is_error: bool, meta: Option<&Value>) {
        if is_error {
            return;
        }
        let Some(Some(argument_path)) = self.calls.get(call_id).cloned() else {
            return;
        };
        let Some(path) = mutation_result_path(&argument_path, meta) else {
            return;
        };
        self.produced.push(ProducedPath {
            argument_path: (path != argument_path).then_some(argument_path),
            path,
        });
    }

    pub fn turn_data(&self) -> DeliverablesTurnData {
        DeliverablesTurnData {
            produced: self.produced.clone(),
            presented: self.presented.clone(),
            changes: self.changes,
        }
    }
}

fn mutation_path(name: &str, args_raw: &str) -> Option<String> {
    let args = serde_json::from_str::<Value>(args_raw).ok()?;
    let args = args.as_object()?;
    match name {
        "write" if args.get("content").is_some_and(Value::is_string) => {
            path_value(args.get("file_path"))
        }
        "edit" if valid_edit_args(args) => path_value(args.get("file_path")),
        "str_replace_editor" => editor_mutation_path(args),
        _ => None,
    }
}

fn valid_edit_args(args: &serde_json::Map<String, Value>) -> bool {
    let Some(old) = args.get("old_string").and_then(Value::as_str) else {
        return false;
    };
    let Some(new) = args.get("new_string").and_then(Value::as_str) else {
        return false;
    };
    !old.is_empty()
        && old != new
        && args
            .get("replace_all")
            .is_none_or(|value| value.is_boolean())
}

fn editor_mutation_path(args: &serde_json::Map<String, Value>) -> Option<String> {
    let path = path_value(args.get("path"))?;
    match args.get("command").and_then(Value::as_str)? {
        "create" if args.get("file_text").is_some_and(Value::is_string) => Some(path),
        "str_replace" => {
            let old = args.get("old_str").and_then(Value::as_str)?;
            (!old.is_empty() && args.get("new_str").is_none_or(|value| value.is_string()))
                .then_some(path)
        }
        "insert" => {
            let line = args.get("insert_line").and_then(Value::as_i64)?;
            (line >= 0 && args.get("new_str").is_some_and(Value::is_string)).then_some(path)
        }
        _ => None,
    }
}

fn path_value(value: Option<&Value>) -> Option<String> {
    value?
        .as_str()
        .filter(|path| !path.trim().is_empty())
        .map(str::to_owned)
}

fn mutation_result_path(argument_path: &str, meta: Option<&Value>) -> Option<String> {
    let Some(record) = meta.and_then(Value::as_object) else {
        return Some(argument_path.to_owned());
    };
    if !record.contains_key("path") {
        return Some(argument_path.to_owned());
    }
    if let Some(path) = record.get("path").and_then(Value::as_str) {
        if is_absolute_workspace_path(path) {
            return Some(path.to_owned());
        }
    }
    is_absolute_workspace_path(argument_path).then(|| argument_path.to_owned())
}

/// Produced paths in first-seen order, with duplicates suppressed.
pub fn produced_for_closing(data: Option<&DeliverablesTurnData>) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for produced in data.map_or(&[][..], |data| data.produced.as_slice()) {
        if seen.insert(produced.path.clone()) {
            out.push(produced.path.clone());
        }
    }
    out
}

/// Latest declaration of every path in first-seen path order (JavaScript `Map` order).
pub fn presented_for_closing(data: Option<&DeliverablesTurnData>) -> Vec<PresentedPath> {
    let mut order = Vec::<String>::new();
    let mut by_path = HashMap::<String, PresentedPath>::new();
    for file in data
        .and_then(|data| data.presented.as_deref())
        .unwrap_or(&[])
    {
        if !by_path.contains_key(&file.path) {
            order.push(file.path.clone());
        }
        by_path.insert(file.path.clone(), file.clone());
    }
    order
        .into_iter()
        .filter_map(|path| by_path.get(&path).cloned())
        .collect()
}

/// Exact/inline basename resolution. A token resolves only when every exact or
/// basename match identifies one canonical target; operation argument spellings
/// add their canonical target to the same match set.
pub fn resolve_file_mention<'a>(
    paths: &'a [String],
    operations: &'a [ProducedPath],
    value: &str,
) -> Option<&'a str> {
    let mut matches = HashSet::<&str>::new();
    for path in paths {
        if path == value || basename(path) == value {
            matches.insert(path);
        }
    }
    for operation in operations {
        if operation.argument_path.as_deref() == Some(value) {
            matches.insert(&operation.path);
        }
    }
    if matches.len() == 1 {
        matches.into_iter().next()
    } else {
        None
    }
}

/// Mention-resolution closure without the Markdown and context-menu framework types.
/// The integration adapter adds `open`, label, title, and context-menu gesture props
/// around this canonical target decision.
pub fn mention_target(
    paths: &[String],
    operations: &[ProducedPath],
    value: &str,
) -> Option<String> {
    resolve_file_mention(paths, operations, value).map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn mutation_accumulation_matches_successful_result_metadata() {
        let mut state = DeliverablesState::start(1);
        state.tool_call(
            "bad",
            "edit",
            r#"{"file_path":"x","old_string":"","new_string":"y"}"#,
        );
        state.tool_result("bad", false, None);
        assert!(state.produced.is_empty());
        state.tool_call(
            "ok",
            "str_replace_editor",
            r#"{"command":"insert","path":"rel","insert_line":0,"new_str":"x"}"#,
        );
        state.tool_result("ok", false, Some(&json!({"path":"/workspace/rel"})));
        assert_eq!(state.produced[0].path, "/workspace/rel");
        assert_eq!(state.produced[0].argument_path.as_deref(), Some("rel"));
        state.tool_call("legacy", "write", r#"{"file_path":"direct","content":"x"}"#);
        state.tool_result("legacy", false, Some(&json!({})));
        assert_eq!(state.produced[1].path, "direct");
        assert!(state.produced[1].argument_path.is_none());
    }

    #[test]
    fn closing_readers_deduplicate_and_preserve_order() {
        let data = DeliverablesTurnData {
            produced: vec![
                ProducedPath {
                    path: "a".into(),
                    argument_path: None,
                },
                ProducedPath {
                    path: "b".into(),
                    argument_path: None,
                },
                ProducedPath {
                    path: "a".into(),
                    argument_path: None,
                },
            ],
            presented: Some(vec![
                PresentedPath {
                    path: "x".into(),
                    description: None,
                    seq: 1,
                    index: 0,
                },
                PresentedPath {
                    path: "y".into(),
                    description: None,
                    seq: 2,
                    index: 0,
                },
                PresentedPath {
                    path: "x".into(),
                    description: Some("new".into()),
                    seq: 3,
                    index: 0,
                },
            ]),
            changes: None,
        };
        assert_eq!(produced_for_closing(Some(&data)), ["a", "b"]);
        let presented = presented_for_closing(Some(&data));
        assert_eq!(
            presented
                .iter()
                .map(|p| (p.path.as_str(), p.seq))
                .collect::<Vec<_>>(),
            [("x", 3), ("y", 2)]
        );
    }

    #[test]
    fn ambiguous_mentions_do_not_resolve() {
        let paths = vec!["/a/readme.md".to_owned(), "/b/readme.md".to_owned()];
        assert_eq!(
            resolve_file_mention(&paths, &[], "/a/readme.md"),
            Some("/a/readme.md")
        );
        assert_eq!(resolve_file_mention(&paths, &[], "readme.md"), None);
        let operations = vec![ProducedPath {
            path: "/canonical/x".into(),
            argument_path: Some("relative/x".into()),
        }];
        assert_eq!(
            resolve_file_mention(&[], &operations, "relative/x"),
            Some("/canonical/x")
        );
    }
}
