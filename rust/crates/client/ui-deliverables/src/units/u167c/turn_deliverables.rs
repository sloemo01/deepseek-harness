//! Turn-scoped produced-file projection and inline-file mention resolution,
//! ported from `client/turn-deliverables.ts`.
//!
//! The oracle is a Conversation Node Definition: `match` classifies session
//! events into one turn-keyed Node, `start`/`update` fold them into immutable
//! state, and `buildLocationData` publishes the turn data value the closing
//! readers consume. The native port keeps the same fold as an explicit state
//! machine; the conversation engine seam that drives it is a cross-lane
//! dependency, so event classification stays with the composition adapter
//! while every produced/presented/changes rule lives here.
//!
//! Client-only and model-free: produced paths come from successful
//! first-party mutation calls and their recorded file targets, changed files
//! from the Host's recorded git summary, and deliveries from `present`; never
//! from presentation data or the closing prose.

use std::collections::{HashMap, HashSet};

use dsh_prelude::serde_json::{self, Value};

use crate::units::u167a::wire::{
    basename, is_absolute_workspace_path, is_changes_event, is_presented_data,
    presented_file_from_json,
};

/// A declared file with its authorized open coordinates.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PresentedPath {
    pub path: String,
    pub description: Option<String>,
    /// Durable delivery event sequence.
    pub seq: i64,
    /// Original file index within that event.
    pub index: i64,
}

/// One successful mutation's canonical target plus its legacy argument spelling.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProducedPath {
    pub path: String,
    /// The literal argument spelling when the settled mutation recorded a
    /// different canonical target.
    pub argument_path: Option<String>,
}

/// The latest `workspace/changes` announcement of one Turn; the Host serves
/// its summary by this sequence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChangesTurnData {
    pub seq: i64,
}

/// Immutable produced-file facts published against one Turn.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DeliverablesTurnData {
    pub produced: Vec<ProducedPath>,
    pub presented: Option<Vec<PresentedPath>>,
    pub changes: Option<ChangesTurnData>,
}

/// Turn-local successful mutation accumulator; it publishes no view Node.
///
/// `calls` maps the stringified call id to the mutation path extracted at
/// call time — `None` for unsupported or malformed calls, so a later result
/// cannot be mistaken for a mutation.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DeliverablesState {
    pub turn: i64,
    pub calls: HashMap<String, Option<String>>,
    pub produced: Vec<ProducedPath>,
    pub presented: Option<Vec<PresentedPath>>,
    pub changes: Option<ChangesTurnData>,
}

impl DeliverablesState {
    /// The Definition's `start`: one accumulator per turn, keyed by the
    /// `turn/start` event's turn number.
    pub fn start(turn: i64) -> Self {
        Self {
            turn,
            ..Self::default()
        }
    }

    /// Fold one root `tool/call`. Session `tool/call` events are root calls;
    /// PTC dispatch children do not enter this Definition independently.
    pub fn tool_call(&mut self, call_id: impl Into<String>, name: &str, args_raw: &str) {
        self.calls
            .insert(call_id.into(), mutation_path(name, args_raw));
    }

    /// Fold one `deliverables/presented` event. Entries failing the durable
    /// shape validation are ignored, and an event with no valid file leaves
    /// the turn unchanged — matching the oracle's early return.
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

    /// Fold one `workspace/changes` announcement: the latest one wins.
    pub fn workspace_changes(&mut self, data: &Value, seq: i64) {
        if is_changes_event(data) {
            self.changes = Some(ChangesTurnData { seq });
        }
    }

    /// Fold one append-surface `tool/result`. The append-surface
    /// classification itself stays with the composition adapter because the
    /// session-surface seam is a cross-lane dependency; everything the
    /// Definition decides from the result lives here.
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

    /// The published turn data value: produced and presented in first-seen
    /// order plus the latest change announcement.
    pub fn turn_data(&self) -> DeliverablesTurnData {
        DeliverablesTurnData {
            produced: self.produced.clone(),
            presented: self.presented.clone(),
            changes: self.changes,
        }
    }
}

/// Extract the path from a supported first-party mutation call.
///
/// Returns `None` when the call is not a supported mutation: unsupported
/// tools, malformed JSON, non-object arguments, and calls missing the fields
/// a real execution would require.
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

/// Validate the fields that an `edit` execution requires.
fn valid_edit_args(args: &serde_json::Map<String, Value>) -> bool {
    let Some(old) = args.get("old_string").and_then(Value::as_str) else {
        return false;
    };
    let Some(new) = args.get("new_string").and_then(Value::as_str) else {
        return false;
    };
    !old.is_empty() && old != new && args.get("replace_all").is_none_or(Value::is_boolean)
}

/// Extract a path only from a complete mutating editor command.
fn editor_mutation_path(args: &serde_json::Map<String, Value>) -> Option<String> {
    let path = path_value(args.get("path"))?;
    match args.get("command").and_then(Value::as_str)? {
        "create" if args.get("file_text").is_some_and(Value::is_string) => Some(path),
        "str_replace" => {
            let old = args.get("old_str").and_then(Value::as_str)?;
            (!old.is_empty() && args.get("new_str").is_none_or(Value::is_string)).then_some(path)
        }
        "insert" => {
            // `Number.isInteger` plus the nonnegative check. JSON spellings
            // like `1.0` or `1e2` parse as floats but are integers in the
            // oracle's JavaScript semantics, so integral floats inside the
            // safe-integer range count.
            let value = args.get("insert_line")?;
            let line = if let Some(line) = value.as_i64() {
                line
            } else if let Some(float) = value.as_f64() {
                if float.fract() != 0.0 || float.abs() > 9_007_199_254_740_991.0 {
                    return None;
                }
                // Integral and within the safe-integer range, so the cast is exact.
                float as i64
            } else {
                return None;
            };
            (line >= 0 && args.get("new_str").is_some_and(Value::is_string)).then_some(path)
        }
        _ => None,
    }
}

/// A non-blank path preserves the exact spelling supplied to the tool.
fn path_value(value: Option<&Value>) -> Option<String> {
    value?
        .as_str()
        .filter(|path| !path.trim().is_empty())
        .map(str::to_owned)
}

/// Resolve a settled mutation from recorded metadata, retaining legacy
/// argument paths.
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

/// Files produced by one Turn data value.
///
/// Paths keep first-seen order and appear once, so a file written and then
/// edited in the same turn is one entry. Mutations settled after the closing
/// reply are included, matching [`presented_for_closing`].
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

/// Claim the turn-tail chain only when its closing turn produced files.
///
/// Returns `None` to decline before mount, exactly as the oracle's `null`
/// does; the composition adapter reads the turn data value out of the
/// conversation location index.
pub fn select_produced_files(data: Option<&DeliverablesTurnData>) -> Option<Vec<String>> {
    let paths = produced_for_closing(data);
    if paths.is_empty() { None } else { Some(paths) }
}

/// The turn's latest change announcement, or `None` when the Host recorded none.
pub fn changes_for_closing(data: Option<&DeliverablesTurnData>) -> Option<ChangesTurnData> {
    data.and_then(|data| data.changes)
}

/// Select the latest declaration of each path in the closing turn, including
/// declarations recorded after the closing reply, in first-seen path order.
///
/// JavaScript `Map` keeps insertion order for the first insertion of a key
/// while overwriting the value in place, so a re-declared path keeps its
/// original position with its latest coordinates.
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

/// Exact/inline basename resolution for one inline-code token.
///
/// A reference resolves only when every exact or basename match identifies
/// one target. Ambiguous and unknown tokens stay inert. Operation argument
/// spellings add their canonical target to the same match set, so the legacy
/// spelling of a produced file resolves to its canonical path.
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

/// Owned form of [`resolve_file_mention`] for adapters that cannot borrow the
/// path list across the resolution callback.
pub fn mention_target(
    paths: &[String],
    operations: &[ProducedPath],
    value: &str,
) -> Option<String> {
    resolve_file_mention(paths, operations, value).map(str::to_owned)
}

/// The framework-independent facts of one resolved mention. The Markdown
/// adapter adds the open gesture, context-menu trigger props, and the
/// localized label around this canonical decision; the full path rides
/// `title`, the same disambiguator the row's chips carry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MentionResolution {
    pub path: String,
}

/// Resolve one token against a turn's deduplicated produced-or-delivered
/// paths, exactly the decision `producedFileMentions().resolve` makes before
/// decoration.
pub fn resolve_produced_file_mention(
    paths: &[String],
    operations: &[ProducedPath],
    value: &str,
) -> Option<MentionResolution> {
    mention_target(paths, operations, value).map(|path| MentionResolution { path })
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn write_requires_string_content() {
        assert_eq!(
            mutation_path("write", r#"{"file_path":"a","content":"x"}"#),
            Some("a".to_owned())
        );
        assert_eq!(mutation_path("write", r#"{"file_path":"a"}"#), None);
        assert_eq!(
            mutation_path("write", r#"{"file_path":"  ","content":"x"}"#),
            None
        );
    }

    #[test]
    fn edit_requires_executable_arguments() {
        assert_eq!(
            mutation_path(
                "edit",
                r#"{"file_path":"a","old_string":"x","new_string":"y"}"#
            ),
            Some("a".to_owned())
        );
        // Empty old_string, identical strings, and non-boolean replace_all all reject.
        assert_eq!(
            mutation_path(
                "edit",
                r#"{"file_path":"a","old_string":"","new_string":"y"}"#
            ),
            None
        );
        assert_eq!(
            mutation_path(
                "edit",
                r#"{"file_path":"a","old_string":"x","new_string":"x"}"#
            ),
            None
        );
        assert_eq!(
            mutation_path(
                "edit",
                r#"{"file_path":"a","old_string":"x","new_string":"y","replace_all":"yes"}"#
            ),
            None
        );
        assert_eq!(
            mutation_path(
                "edit",
                r#"{"file_path":"a","old_string":"x","new_string":"y","replace_all":true}"#
            ),
            Some("a".to_owned())
        );
    }

    #[test]
    fn editor_commands_validate_their_mutation_fields() {
        assert_eq!(
            mutation_path(
                "str_replace_editor",
                r#"{"command":"create","path":"a","file_text":"x"}"#
            ),
            Some("a".to_owned())
        );
        assert_eq!(
            mutation_path("str_replace_editor", r#"{"command":"create","path":"a"}"#),
            None
        );
        assert_eq!(
            mutation_path(
                "str_replace_editor",
                r#"{"command":"str_replace","path":"a","old_str":"x"}"#
            ),
            Some("a".to_owned())
        );
        assert_eq!(
            mutation_path(
                "str_replace_editor",
                r#"{"command":"str_replace","path":"a","old_str":""}"#
            ),
            None
        );
        assert_eq!(
            mutation_path(
                "str_replace_editor",
                r#"{"command":"str_replace","path":"a","old_str":"x","new_str":4}"#
            ),
            None
        );
        assert_eq!(
            mutation_path(
                "str_replace_editor",
                r#"{"command":"insert","path":"a","insert_line":0,"new_str":"x"}"#
            ),
            Some("a".to_owned())
        );
        assert_eq!(
            mutation_path(
                "str_replace_editor",
                r#"{"command":"insert","path":"a","insert_line":-1,"new_str":"x"}"#
            ),
            None
        );
        assert_eq!(
            mutation_path(
                "str_replace_editor",
                r#"{"command":"insert","path":"a","insert_line":1.5,"new_str":"x"}"#
            ),
            None
        );
        // The read-only `view` command never produces.
        assert_eq!(
            mutation_path("str_replace_editor", r#"{"command":"view","path":"a"}"#),
            None
        );
    }

    #[test]
    fn malformed_and_unknown_calls_produce_nothing() {
        assert_eq!(mutation_path("write", "not json"), None);
        assert_eq!(mutation_path("write", r"[1,2]"), None);
        assert_eq!(mutation_path("read", r#"{"file_path":"a"}"#), None);
    }

    #[test]
    fn result_resolution_prefers_recorded_absolute_targets() {
        // No metadata at all keeps the argument path.
        assert_eq!(mutation_result_path("rel", None).as_deref(), Some("rel"));
        // Metadata without a `path` key keeps the argument path.
        assert_eq!(
            mutation_result_path("rel", Some(&json!({}))).as_deref(),
            Some("rel")
        );
        // A recorded absolute target wins and the argument spelling is retained.
        assert_eq!(
            mutation_result_path("rel", Some(&json!({"path":"/w/rel"}))).as_deref(),
            Some("/w/rel")
        );
        // A non-absolute recorded path falls back to the argument when it is absolute.
        assert_eq!(
            mutation_result_path("/w/rel", Some(&json!({"path":"relative"}))).as_deref(),
            Some("/w/rel")
        );
        // …and to nothing when it is not.
        assert_eq!(
            mutation_result_path("rel", Some(&json!({"path":"x"}))),
            None
        );
    }

    #[test]
    fn the_fold_accumulates_only_successful_mutations() {
        let mut state = DeliverablesState::start(7);
        state.tool_call("c1", "write", r#"{"file_path":"a","content":"x"}"#);
        state.tool_call("c2", "read", r#"{"file_path":"b"}"#);
        state.tool_call(
            "c3",
            "edit",
            r#"{"file_path":"a","old_string":"x","new_string":"y"}"#,
        );
        // Failed results contribute nothing even for a supported call.
        state.tool_result("c1", true, None);
        assert!(state.produced.is_empty());
        state.tool_result("c1", false, None);
        // Reads never produce, even on success.
        state.tool_result("c2", false, None);
        state.tool_result("c3", false, Some(&json!({"path":"/w/a"})));
        assert_eq!(state.produced.len(), 2);
        assert_eq!(state.produced[0].path, "a");
        assert_eq!(state.produced[0].argument_path, None);
        assert_eq!(state.produced[1].path, "/w/a");
        assert_eq!(state.produced[1].argument_path.as_deref(), Some("a"));
    }

    #[test]
    fn presented_events_accumulate_valid_files_only() {
        let mut state = DeliverablesState::start(1);
        // Events failing the durable shape validation are ignored entirely.
        state.presented(&json!({"files":"nope"}), 5);
        assert!(state.presented.is_none());
        state.presented(&json!({"turn":1,"callId":"c","files":[]}), 5);
        assert!(state.presented.is_none());
        state.presented(
            &json!({"turn":1,"callId":"c","files":[{"path":"/w/a","description":"first"},{"bad":true}]}),
            5,
        );
        let presented = state.presented.as_ref().unwrap();
        assert_eq!(presented.len(), 1);
        assert_eq!(presented[0].seq, 5);
        assert_eq!(presented[0].index, 0);
        state.presented(&json!({"turn":1,"callId":"c","files":[{"path":"/w/b"}]}), 9);
        let presented = state.presented.as_ref().unwrap();
        assert_eq!(presented.len(), 2);
        assert_eq!(presented[1].seq, 9);
    }

    #[test]
    fn the_latest_change_announcement_wins() {
        let mut state = DeliverablesState::start(1);
        state.workspace_changes(&json!({"turn":1,"files":[]}), 3);
        assert_eq!(state.changes, Some(ChangesTurnData { seq: 3 }));
        state.workspace_changes(&json!({"turn":2,"files":[]}), 8);
        assert_eq!(state.changes, Some(ChangesTurnData { seq: 8 }));
        // An invalid event never overwrites a valid announcement.
        state.workspace_changes(&json!({"definitely":"not a changes event"}), 12);
        assert_eq!(state.changes, Some(ChangesTurnData { seq: 8 }));
        state.workspace_changes(&json!(null), 13);
        assert_eq!(state.changes, Some(ChangesTurnData { seq: 8 }));
    }

    #[test]
    fn closing_readers_deduplicate_in_first_seen_order() {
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
            changes: Some(ChangesTurnData { seq: 4 }),
        };
        assert_eq!(produced_for_closing(Some(&data)), ["a", "b"]);
        assert_eq!(select_produced_files(Some(&data)).unwrap(), ["a", "b"]);
        assert_eq!(select_produced_files(None), None);
        assert_eq!(
            select_produced_files(Some(&DeliverablesTurnData::default())),
            None
        );
        let presented = presented_for_closing(Some(&data));
        assert_eq!(
            presented
                .iter()
                .map(|p| (p.path.as_str(), p.seq))
                .collect::<Vec<_>>(),
            [("x", 3), ("y", 2)]
        );
        assert_eq!(
            changes_for_closing(Some(&data)),
            Some(ChangesTurnData { seq: 4 })
        );
        assert_eq!(changes_for_closing(None), None);
    }

    #[test]
    fn ambiguous_or_unknown_mentions_stay_inert() {
        let paths = vec!["/a/readme.md".to_owned(), "/b/readme.md".to_owned()];
        assert_eq!(
            resolve_file_mention(&paths, &[], "/a/readme.md"),
            Some("/a/readme.md")
        );
        assert_eq!(resolve_file_mention(&paths, &[], "readme.md"), None);
        assert_eq!(resolve_file_mention(&paths, &[], "other.md"), None);
        let operations = vec![ProducedPath {
            path: "/canonical/x".into(),
            argument_path: Some("relative/x".into()),
        }];
        assert_eq!(
            resolve_file_mention(&[], &operations, "relative/x"),
            Some("/canonical/x")
        );
        // The exact canonical path and the legacy spelling identify one target.
        let paths = vec!["/canonical/x".to_owned()];
        assert_eq!(
            resolve_file_mention(&paths, &operations, "relative/x"),
            Some("/canonical/x")
        );
    }
}
