use super::{COMMANDS, args};
use dsh_fs_fs::units::u113a::tool_facade::ToolError;
use serde_json::{Value, json};
use std::fmt::Write;

pub(super) const DESCRIPTION: &str = "Custom editing tool for viewing, creating and editing files
* State is persistent across command calls and discussions with the user
* If `path` is a file, `view` displays the result of applying `cat -n`. If `path` is a directory, `view` lists non-hidden files and directories up to 2 levels deep
* The `create` command cannot be used if the specified `path` already exists as a file
* If a `command` generates a long output, it will be truncated and marked with `<response clipped>`
* A null placeholder for a parameter unused by the selected command is treated as omitted. Required parameters still need values; omit `str_replace.new_str` rather than setting it to null when deleting a match
* The `undo_edit` command reverses the last edit to the file made by this editor

Notes for using the `str_replace` command:
* The `old_str` parameter should match EXACTLY one or more consecutive lines from the original file. Be mindful of whitespaces!
* If the `old_str` parameter is not unique in the file, the replacement will not be performed. Make sure to include enough context in `old_str` to make it unique
* The `new_str` parameter should contain the edited lines that should replace the `old_str`";
const CLIPPED: &str = "<response clipped><NOTE>To save on context only part of this file has been shown to you. You should retry this tool after you have searched inside the file with `grep -n` in order to find the line numbers of what you are looking for.</NOTE>";

pub(super) fn schema() -> Value {
    let nullable =
        |kind, description| json!({"oneOf":[kind, {"type":"null"}], "description":description});
    json!({"type":"object","required":["command","path"],"additionalProperties":false,"properties":{
        "command":{"type":"string","enum":COMMANDS,"description":"The commands to run. Allowed options are: `view`, `create`, `str_replace`, `insert`, `undo_edit`."},
        "path":{"type":"string","description":"Absolute path to file or directory, e.g. `/repo/file.py` or `/repo`."},
        "file_text":nullable(json!({"type":"string"}), "Required string parameter of `create` command, with the content of the file to be created. A null placeholder is treated as omitted by commands that do not use this parameter."),
        "insert_line":nullable(json!({"type":"integer"}), "Required integer parameter of `insert` command. The `new_str` will be inserted AFTER the line `insert_line` of `path`. A null placeholder is treated as omitted by commands that do not use this parameter."),
        "new_str":nullable(json!({"type":"string"}), "Optional string parameter of `str_replace` command containing the new string (if omitted, no string will be added). Required string parameter of `insert` command containing the string to insert. A null placeholder is accepted only by commands that do not use this parameter."),
        "old_str":nullable(json!({"type":"string"}), "Required string parameter of `str_replace` command containing the string in `path` to replace. A null placeholder is treated as omitted by commands that do not use this parameter."),
        "view_range":nullable(json!({"type":"array","items":{"type":"integer"}}), "Optional parameter of `view` command when `path` points to a file. If omitted or null, the full file is shown. If provided, the file will be shown in the indicated line number range, e.g. [11, 12] will show lines 11 and 12. Indexing at 1 to start. Setting `[start_line, -1]` shows all lines from `start_line` to the end of the file.")
    }})
}

pub(super) fn card(input: &Value) -> Option<Value> {
    let command = input.get("command")?.as_str()?;
    let path = input.get("path")?.as_str()?;
    let title = format!("{command} {path}");
    let mut location = json!({"path":path});
    match command {
        "create" | "str_replace" => {
            let old = (command == "str_replace")
                .then(|| input.get("old_str").and_then(Value::as_str))
                .flatten();
            let key = if command == "create" {
                "file_text"
            } else {
                "new_str"
            };
            let new = input.get(key).and_then(Value::as_str).unwrap_or("");
            Some(
                json!({"card":"diff","title":title,"diffs":[{"path":path,"oldText":old,"newText":new}],"locations":[location]}),
            )
        }
        "view" | "insert" | "undo_edit" => {
            if command == "insert"
                && let Some(line) = input.get("insert_line").and_then(Value::as_f64)
            {
                let shifted = (line + 1.0).max(1.0);
                location["line"] = if shifted.fract() == 0.0 && shifted.abs() < 9.0e15 {
                    json!(shifted as i64)
                } else {
                    json!(shifted)
                };
            }
            let kind = if command == "view" { "read" } else { "edit" };
            Some(json!({"card":"generic","title":title,"kind":kind,"locations":[location]}))
        }
        _ => None,
    }
}

pub(super) fn clip(text: &str, limit: usize) -> String {
    let mut count = 0;
    for (index, ch) in text.char_indices() {
        count += ch.len_utf16();
        if count > limit {
            return format!("{}{CLIPPED}", &text[..index]);
        }
    }
    text.into()
}

pub(super) fn file_view(
    path: &str,
    content: &str,
    range: Option<&Value>,
    limit: usize,
) -> Result<String, ToolError> {
    let total = content.bytes().filter(|&byte| byte == b'\n').count() + 1;
    let mut output = format!(
        "Here's the content of {path} with line numbers (which has a total of {total} lines)"
    );
    let (start, end) = if let Some(range) = range {
        let parse = || {
            let [start, end] = range.as_array()?.as_slice() else {
                return None;
            };
            let integer = |value: &Value| value.as_f64().filter(|value| value.fract() == 0.0);
            Some((integer(start)?, integer(end)?))
        };
        let (start, end) = parse()
            .ok_or_else(|| args("Invalid `view_range`. It should be a list of two integers."))?;
        let prefix = format!("Invalid `view_range`: [{start}, {end}]. Its");
        if start < 1.0 || start > total as f64 {
            return Err(args(format!(
                "{prefix} first element `{start}` should be within the range of lines of the file: [1, {total}]"
            )));
        }
        if end > total as f64 {
            return Err(args(format!(
                "{prefix} second element `{end}` should be smaller than the number of lines in the file: `{total}`"
            )));
        }
        if end != -1.0 && end < start {
            return Err(args(format!(
                "{prefix} second element `{end}` should be larger or equal than its first `{start}`"
            )));
        }
        write!(output, " with view_range=[{start}, {end}]").expect("write to string");
        (
            start as usize,
            if end == -1.0 { total } else { end as usize },
        )
    } else {
        (1, total)
    };
    output.push_str(":\n");
    for (index, line) in content.split('\n').enumerate().take(end).skip(start - 1) {
        writeln!(output, "{:>6}  {line}", index + 1).expect("write to string");
    }
    Ok(clip(&output, limit))
}
