mod presentation;
#[cfg(test)]
mod tests;

use dsh_fs_fs::units::u113a::tool_facade::{
    Tool, ToolContext, ToolError, ToolSchema, canonical_tool_schema,
};
use dsh_fs_fs::{EntryKind, FileSystem, FsErrorCode, FsInfo, FsTarget, FsVersion, WriteIntent};
use dsh_prelude::async_trait;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    num::NonZeroUsize,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

const COMMANDS: &[&str] = &["view", "create", "str_replace", "insert", "undo_edit"];

pub trait EditorPolicy: Send + Sync {
    fn observe(&self, _target: &FsTarget, _version: Option<&FsVersion>) {}
    fn edit_intent(&self, _target: &FsTarget) -> Result<Option<FsVersion>, ToolError> {
        Ok(None)
    }
    fn map_write_error(&self, error: ToolError) -> ToolError {
        error
    }
}
impl EditorPolicy for () {}

struct Undo {
    before: String,
    expected: FsVersion,
}

pub struct Editor {
    fs: Arc<dyn FileSystem>,
    policy: Arc<dyn EditorPolicy>,
    history: Arc<Mutex<HashMap<PathBuf, Vec<Undo>>>>,
    max_output_chars: NonZeroUsize,
    description: String,
}

impl Editor {
    pub fn new(fs: Arc<dyn FileSystem>) -> Self {
        Self {
            fs,
            policy: Arc::new(()),
            history: Arc::default(),
            max_output_chars: NonZeroUsize::new(16_000).unwrap(),
            description: presentation::DESCRIPTION.into(),
        }
    }

    pub fn with_policy(mut self, policy: Arc<dyn EditorPolicy>) -> Self {
        self.policy = policy;
        self
    }

    pub fn with_options(
        mut self,
        max_output_chars: NonZeroUsize,
        description: String,
    ) -> Result<Self, ToolError> {
        if description.trim().is_empty() {
            return Err(args(
                "tool-str-replace-editor: description must be non-empty",
            ));
        }
        self.max_output_chars = max_output_chars;
        self.description = description;
        Ok(self)
    }

    pub fn present_call(input: &Value) -> Option<Value> {
        presentation::card(input)
    }
}

#[async_trait]
impl Tool for Editor {
    fn schema(&self) -> ToolSchema {
        canonical_tool_schema(
            "str_replace_editor",
            self.description.clone(),
            presentation::schema(),
        )
    }
    fn output_schema(&self) -> Value {
        json!({"type":"string"})
    }
    async fn execute(&self, input: Value, context: &ToolContext) -> Result<Value, ToolError> {
        context.check_cancelled()?;
        let fs = self.fs.clone();
        let policy = self.policy.clone();
        let history = self.history.clone();
        let limit = self.max_output_chars.get();
        let context = context.clone();
        tokio::task::spawn_blocking(move || {
            Call {
                fs: fs.as_ref(),
                policy: policy.as_ref(),
                history: &history,
                context: &context,
                limit,
            }
            .run(&input)
            .map(Value::String)
        })
        .await
        .map_err(|error| fs_error("FS_IO_ERROR", error.to_string()))?
    }
}

struct Call<'a> {
    fs: &'a dyn FileSystem,
    policy: &'a dyn EditorPolicy,
    history: &'a Mutex<HashMap<PathBuf, Vec<Undo>>>,
    context: &'a ToolContext,
    limit: usize,
}

impl Call<'_> {
    fn run(&self, input: &Value) -> Result<String, ToolError> {
        self.context.check_cancelled()?;
        let command = input.get("command").and_then(Value::as_str).filter(|command| COMMANDS.contains(command))
            .ok_or_else(|| args("Invalid command. Allowed options are: `view`, `create`, `str_replace`, `insert`, `undo_edit`."))?;
        match command {
            "create" => self.create(input),
            "str_replace" => self.replace_in(input),
            "insert" => self.insert_in(input),
            "undo_edit" => {
                let (target, _) = self.resolve_target(input)?;
                self.undo(&target)
            }
            _ => self.view(input),
        }
    }

    fn resolve_target(&self, input: &Value) -> Result<(FsTarget, String), ToolError> {
        let path = input
            .get("path")
            .and_then(Value::as_str)
            .filter(|path| !path.trim().is_empty())
            .ok_or_else(|| args("path must be a non-empty string"))?;
        if !Path::new(path).is_absolute() {
            return Err(args(format!(
                "The path {path} is not an absolute path, it should start with `/`. Maybe you meant /{path}?"
            )));
        }
        let target = self.fs.resolve(Path::new(path))?;
        let display = target.display_path.display().to_string();
        Ok((target, display))
    }

    fn stat_existing(&self, target: &FsTarget, command: &str) -> Result<FsInfo, ToolError> {
        let path = target.display_path.display();
        let Some(info) = self.fs.stat(target)? else {
            self.policy.observe(target, None);
            return Err(fs_error(
                "FS_NOT_FOUND",
                format!("The path {path} does not exist. Please provide a valid path."),
            ));
        };
        if info.kind == EntryKind::Directory && command != "view" {
            return Err(fs_error(
                "FS_NOT_REGULAR_FILE",
                format!(
                    "The path {path} is a directory and only the `view` command can be used on directories"
                ),
            ));
        }
        Ok(info)
    }

    fn create(&self, input: &Value) -> Result<String, ToolError> {
        let contents = required(input, "file_text", "create")?;
        let (target, path) = self.resolve_target(input)?;
        let exists = || {
            fs_error(
                "FS_ALREADY_EXISTS",
                format!(
                    "File already exists at: {path}. Cannot overwrite files using command `create`."
                ),
            )
        };
        if self.fs.stat(&target)?.is_some() {
            return Err(exists());
        }
        self.context.check_cancelled()?;
        let result = self
            .fs
            .write_text(&target, contents, Some(WriteIntent::CreateIfAbsent))
            .map_err(|error| {
                if error.code == FsErrorCode::NotObserved {
                    exists()
                } else {
                    self.policy.map_write_error(error.into())
                }
            })?;
        self.policy.observe(&target, Some(&result.version));
        Ok(format!("New file created successfully at: {path}"))
    }

    fn replace_in(&self, input: &Value) -> Result<String, ToolError> {
        if input.get("new_str").is_some_and(Value::is_null) {
            return Err(args(
                "Parameter `new_str` must be omitted or contain a string for command: str_replace",
            ));
        }
        let (target, path) = self.resolve_target(input)?;
        let intent = self.policy.edit_intent(&target)?;
        let old = required(input, "old_str", "str_replace")?;
        if old.is_empty() {
            return Err(args(
                "Parameter `old_str` is empty for command: str_replace",
            ));
        }
        let info = self.stat_existing(&target, "str_replace")?;
        if info.kind != EntryKind::File {
            return Err(fs_error(
                "FS_NOT_REGULAR_FILE",
                format!("cannot edit \"{path}\": not a regular file"),
            ));
        }
        let before = self.fs.read_text(&target)?;
        let after = replace(
            &before,
            old,
            input.get("new_str").and_then(Value::as_str).unwrap_or(""),
            &path,
        )?;
        self.commit(&target, &path, before, &after, intent, &info)
    }

    fn insert_in(&self, input: &Value) -> Result<String, ToolError> {
        let line =
            optional(input, "insert_line").ok_or_else(|| missing("insert_line", "insert"))?;
        let text = required(input, "new_str", "insert")?;
        let (target, path) = self.resolve_target(input)?;
        let intent = self.policy.edit_intent(&target)?;
        let info = self.stat_existing(&target, "insert")?;
        if info.kind != EntryKind::File {
            return Err(fs_error(
                "FS_NOT_REGULAR_FILE",
                format!("cannot insert into \"{path}\": not a regular file"),
            ));
        }
        let before = self.fs.read_text(&target)?;
        let mut lines = before.split('\n').collect::<Vec<_>>();
        let index = line.as_f64().filter(|line| line.fract() == 0.0 && *line >= 0.0 && *line <= lines.len() as f64)
            .ok_or_else(|| args(format!("Invalid `insert_line` parameter: {line}. It should be within the range of lines of the file: [0, {}]", lines.len())))? as usize;
        lines.insert(index, text);
        let after = lines.join("\n");
        self.commit(&target, &path, before, &after, intent, &info)
    }

    fn commit(
        &self,
        target: &FsTarget,
        path: &str,
        before: String,
        after: &str,
        intent: Option<FsVersion>,
        info: &FsInfo,
    ) -> Result<String, ToolError> {
        let expected = intent.as_ref().unwrap_or(&info.version);
        let mut history = self.history.lock().expect("editor history");
        let version = self.write(target, after, expected)?;
        let entries = history.entry(target.key.clone()).or_default();
        if entries
            .last()
            .is_some_and(|entry| &entry.expected != expected)
        {
            entries.clear();
        }
        entries.push(Undo {
            before,
            expected: version.clone(),
        });
        drop(history);
        self.policy.observe(target, Some(&version));
        Ok(format!("The file {path} has been edited successfully."))
    }

    fn view(&self, input: &Value) -> Result<String, ToolError> {
        let (target, path) = self.resolve_target(input)?;
        let info = self.stat_existing(&target, "view")?;
        let range = optional(input, "view_range");
        if info.kind == EntryKind::Directory {
            if range.is_some() {
                return Err(args(
                    "The `view_range` parameter is not allowed when `path` points to a directory.",
                ));
            }
            return self.list(&target);
        }
        if info.kind != EntryKind::File {
            return Err(fs_error(
                "FS_NOT_REGULAR_FILE",
                format!("cannot view \"{path}\": not a regular file or directory"),
            ));
        }
        let content = self.fs.read_text(&target)?;
        self.policy.observe(&target, Some(&info.version));
        presentation::file_view(&path, &content, range, self.limit)
    }

    fn undo(&self, target: &FsTarget) -> Result<String, ToolError> {
        let observed = self.policy.edit_intent(target)?;
        let path = target.display_path.display();
        let mut history = self.history.lock().expect("editor history");
        let entries = history
            .get_mut(&target.key)
            .filter(|entries| !entries.is_empty())
            .ok_or_else(|| {
                fs_error(
                    "FS_EDIT_NOT_FOUND",
                    format!("No edit history found for {path}."),
                )
            })?;
        let entry = entries.last().expect("nonempty editor history");
        if observed.is_some_and(|version| version != entry.expected) {
            return Err(fs_error(
                "FS_STALE_VERSION",
                format!("cannot edit \"{path}\": file changed since it was observed"),
            ));
        }
        let version = self.write(target, &entry.before, &entry.expected)?;
        entries.pop();
        if let Some(previous) = entries.last_mut() {
            previous.expected = version.clone();
        }
        if entries.is_empty() {
            history.remove(&target.key);
        }
        drop(history);
        self.policy.observe(target, Some(&version));
        Ok(format!("Last edit to {path} undone successfully."))
    }

    fn write(
        &self,
        target: &FsTarget,
        text: &str,
        expected: &FsVersion,
    ) -> Result<FsVersion, ToolError> {
        self.context.check_cancelled()?;
        self.fs
            .write_text(target, text, Some(WriteIntent::ReplaceIfVersion(expected)))
            .map(|outcome| outcome.version)
            .map_err(|error| self.policy.map_write_error(error.into()))
    }

    fn list(&self, target: &FsTarget) -> Result<String, ToolError> {
        let mut rows = vec![('d', target.display_path.to_string_lossy().into_owned())];
        let mut directories = vec![(target.clone(), 1)];
        while let Some((directory, depth)) = directories.pop() {
            self.context.check_cancelled()?;
            for entry in self.fs.list_dir(&directory)? {
                let name = entry.name.to_string_lossy();
                if name.starts_with('.') || name == "node_modules" || name == "__pycache__" {
                    continue;
                }
                let kind = match entry.info.map(|info| info.kind) {
                    Some(EntryKind::Directory) => 'd',
                    Some(EntryKind::File) => 'f',
                    _ => '?',
                };
                rows.push((
                    kind,
                    entry.target.display_path.to_string_lossy().into_owned(),
                ));
                if kind == 'd' && depth < 2 {
                    directories.push((entry.target, depth + 1));
                }
            }
        }
        rows.sort_by(|a, b| a.1.encode_utf16().cmp(b.1.encode_utf16()));
        use std::fmt::Write;
        let mut listing = String::new();
        for (kind, path) in rows {
            writeln!(listing, "{kind}\t{path}").expect("write to string");
        }
        Ok(format!(
            "Here're the files and directories up to 2 levels deep in {}, excluding hidden items, node_modules, and Python cache directories:\n{}\n",
            target.display_path.display(),
            presentation::clip(&listing, self.limit)
        ))
    }
}

fn replace(before: &str, old: &str, new: &str, path: &str) -> Result<String, ToolError> {
    let mut matches = before.match_indices(old);
    let Some((first, _)) = matches.next() else {
        return Err(fs_error(
            "FS_EDIT_NOT_FOUND",
            format!(
                "No replacement was performed, old_str `{old}` did not appear verbatim in {path}."
            ),
        ));
    };
    let mut offsets = std::iter::once(first)
        .chain(matches.map(|(offset, _)| offset))
        .peekable();
    offsets.next();
    if offsets.peek().is_some() {
        let mut line = 1;
        let mut cursor = 0;
        let lines = std::iter::once(first)
            .chain(offsets)
            .map(|offset| {
                line += before.as_bytes()[cursor..offset]
                    .iter()
                    .filter(|&&byte| byte == b'\n')
                    .count();
                cursor = offset;
                line.to_string()
            })
            .collect::<Vec<_>>()
            .join(", ");
        return Err(fs_error(
            "FS_AMBIGUOUS_EDIT",
            format!(
                "No replacement was performed. Multiple occurrences of old_str `{old}` in lines [{lines}]. Please ensure it is unique"
            ),
        ));
    }
    Ok(format!(
        "{}{new}{}",
        &before[..first],
        &before[first + old.len()..]
    ))
}

fn optional<'a>(input: &'a Value, field: &str) -> Option<&'a Value> {
    input.get(field).filter(|value| !value.is_null())
}
fn required<'a>(input: &'a Value, field: &str, command: &str) -> Result<&'a str, ToolError> {
    optional(input, field)
        .and_then(Value::as_str)
        .ok_or_else(|| missing(field, command))
}
fn missing(field: &str, command: &str) -> ToolError {
    args(format!(
        "Parameter `{field}` is required for command: {command}"
    ))
}
fn args(message: impl Into<String>) -> ToolError {
    ToolError::invalid_args(message)
}
fn fs_error(code: &'static str, message: impl Into<String>) -> ToolError {
    ToolError::new("FsError", code, message)
}
