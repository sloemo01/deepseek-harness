//! The tool surface a shared Session and its fork children may use.

use serde_json::{Map, Value, json};

use super::util::is_record;

/// Name of the PTC transport the selected executor reserves.
pub const RUN_CODE_NAME: &str = "run_code";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SharedToolTier {
    View,
    Write,
}

/// Paths one tool call names, as an enforcement guard reads them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SharedToolPaths {
    /// Every path the call names, empty when it defaults to the workspace, or None when unknown.
    pub paths: Option<Vec<String>>,
    /// Whether the tool declares that it touches no workspace file at all.
    pub no_file_effect: bool,
}

/// One tool call's declared paths in rewrite order.
#[derive(Clone, Debug, PartialEq)]
pub struct SharedToolCall {
    pub paths: Vec<String>,
    pub args: Map<String, Value>,
    pub kind: SharedToolCallKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SharedToolCallKind {
    FilePath,
    SearchPath,
    PresentedFiles,
    NoFileEffect,
}

/// One confined edit call's validated arguments.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SharedEditArguments {
    pub file_path: String,
    pub old_string: String,
    pub new_string: String,
    pub replace_all: bool,
}

/// Read and validate one edit call's arguments using the deployment tool's own contract.
pub fn shared_edit_arguments(args: &Value) -> Option<SharedEditArguments> {
    let input = args.as_object().cloned().unwrap_or_default();
    let file_path = input.get("file_path")?.as_str()?.to_owned();
    let old_string = input.get("old_string")?.as_str()?.to_owned();
    let new_string = input.get("new_string")?.as_str()?.to_owned();
    if file_path.is_empty() || old_string.is_empty() || old_string == new_string {
        return None;
    }
    Some(SharedEditArguments {
        file_path,
        old_string,
        new_string,
        replace_all: input.get("replace_all").and_then(Value::as_bool) == Some(true),
    })
}

/// One tool the shared surface admits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SharedToolProfile {
    pub name: &'static str,
    pub tier: SharedToolTier,
    pub no_file_effect: bool,
    pub defaults_to_workspace: bool,
    pub kind: SharedToolCallKind,
}

/// Every tool the shared surface admits, in the order replacements are installed.
pub const SHARED_TOOL_PROFILES: [SharedToolProfile; 12] = [
    SharedToolProfile {
        name: "read",
        tier: SharedToolTier::View,
        no_file_effect: false,
        defaults_to_workspace: false,
        kind: SharedToolCallKind::FilePath,
    },
    SharedToolProfile {
        name: "read_image",
        tier: SharedToolTier::View,
        no_file_effect: false,
        defaults_to_workspace: false,
        kind: SharedToolCallKind::FilePath,
    },
    SharedToolProfile {
        name: "glob",
        tier: SharedToolTier::View,
        no_file_effect: false,
        defaults_to_workspace: true,
        kind: SharedToolCallKind::SearchPath,
    },
    SharedToolProfile {
        name: "grep",
        tier: SharedToolTier::View,
        no_file_effect: false,
        defaults_to_workspace: true,
        kind: SharedToolCallKind::SearchPath,
    },
    SharedToolProfile {
        name: "present",
        tier: SharedToolTier::View,
        no_file_effect: false,
        defaults_to_workspace: false,
        kind: SharedToolCallKind::PresentedFiles,
    },
    SharedToolProfile {
        name: "todo_write",
        tier: SharedToolTier::View,
        no_file_effect: true,
        defaults_to_workspace: false,
        kind: SharedToolCallKind::NoFileEffect,
    },
    SharedToolProfile {
        name: "skill",
        tier: SharedToolTier::View,
        no_file_effect: true,
        defaults_to_workspace: false,
        kind: SharedToolCallKind::NoFileEffect,
    },
    SharedToolProfile {
        name: "web_search",
        tier: SharedToolTier::View,
        no_file_effect: true,
        defaults_to_workspace: false,
        kind: SharedToolCallKind::NoFileEffect,
    },
    SharedToolProfile {
        name: "web_fetch",
        tier: SharedToolTier::View,
        no_file_effect: true,
        defaults_to_workspace: false,
        kind: SharedToolCallKind::NoFileEffect,
    },
    SharedToolProfile {
        name: RUN_CODE_NAME,
        tier: SharedToolTier::View,
        no_file_effect: true,
        defaults_to_workspace: false,
        kind: SharedToolCallKind::NoFileEffect,
    },
    SharedToolProfile {
        name: "edit",
        tier: SharedToolTier::Write,
        no_file_effect: false,
        defaults_to_workspace: false,
        kind: SharedToolCallKind::FilePath,
    },
    SharedToolProfile {
        name: "write",
        tier: SharedToolTier::Write,
        no_file_effect: false,
        defaults_to_workspace: false,
        kind: SharedToolCallKind::FilePath,
    },
];

/// Look up one tool on the shared surface.
pub fn shared_tool_profile(name: &str) -> Option<SharedToolProfile> {
    SHARED_TOOL_PROFILES
        .iter()
        .copied()
        .find(|profile| profile.name == name)
}

/// List the names the shared surface admits at one tier, in table order.
pub fn shared_tool_names(tier: SharedToolTier) -> Vec<&'static str> {
    SHARED_TOOL_PROFILES
        .iter()
        .filter(|profile| profile.tier == SharedToolTier::View || tier == SharedToolTier::Write)
        .map(|profile| profile.name)
        .collect()
}

fn file_path_call(args: Map<String, Value>) -> Option<SharedToolCall> {
    let path = args.get("file_path")?.as_str()?.to_owned();
    if path.is_empty() {
        return None;
    }
    Some(SharedToolCall {
        paths: vec![path],
        args,
        kind: SharedToolCallKind::FilePath,
    })
}

fn search_path_call(args: Map<String, Value>) -> Option<SharedToolCall> {
    match args.get("path") {
        None => Some(SharedToolCall {
            paths: Vec::new(),
            args,
            kind: SharedToolCallKind::SearchPath,
        }),
        Some(value) => {
            let path = value.as_str()?.to_owned();
            if path.is_empty() {
                return None;
            }
            Some(SharedToolCall {
                paths: vec![path],
                args,
                kind: SharedToolCallKind::SearchPath,
            })
        }
    }
}

fn presented_files_call(args: Map<String, Value>) -> Option<SharedToolCall> {
    let files = args.get("files")?.as_array()?;
    let mut paths = Vec::with_capacity(files.len());
    for file in files {
        let path = file.as_object()?.get("path")?.as_str()?.to_owned();
        if path.is_empty() {
            return None;
        }
        paths.push(path);
    }
    Some(SharedToolCall {
        paths,
        args,
        kind: SharedToolCallKind::PresentedFiles,
    })
}

/// Read one call's paths and argument object.
pub fn shared_tool_call(name: &str, args: &Value) -> Option<SharedToolCall> {
    let profile = shared_tool_profile(name)?;
    if profile.no_file_effect {
        return Some(SharedToolCall {
            paths: Vec::new(),
            args: args.as_object().cloned().unwrap_or_default(),
            kind: SharedToolCallKind::NoFileEffect,
        });
    }
    let object = args.as_object().cloned()?;
    match profile.kind {
        SharedToolCallKind::FilePath => file_path_call(object),
        SharedToolCallKind::SearchPath => search_path_call(object),
        SharedToolCallKind::PresentedFiles => presented_files_call(object),
        SharedToolCallKind::NoFileEffect => unreachable!(),
    }
}

/// Rewrite a checked call so it opens exactly the canonical targets, in declared order.
pub fn rewrite_shared_tool_call(call: &SharedToolCall, canonical: &[String]) -> Value {
    let mut args = call.args.clone();
    match call.kind {
        SharedToolCallKind::FilePath => {
            if let Some(path) = canonical.first() {
                args.insert("file_path".to_owned(), json!(path));
            }
        }
        SharedToolCallKind::SearchPath => {
            if let Some(path) = canonical.first() {
                args.insert("path".to_owned(), json!(path));
            }
        }
        SharedToolCallKind::PresentedFiles => {
            if let Some(files) = args.get("files").and_then(Value::as_array).cloned() {
                let rewritten: Vec<Value> = files
                    .into_iter()
                    .enumerate()
                    .map(|(index, file)| {
                        let mut object = file.as_object().cloned().unwrap_or_default();
                        if let Some(path) = canonical.get(index) {
                            object.insert("path".to_owned(), json!(path));
                        }
                        Value::Object(object)
                    })
                    .collect();
                args.insert("files".to_owned(), Value::Array(rewritten));
            }
        }
        SharedToolCallKind::NoFileEffect => {}
    }
    Value::Object(args)
}

/// Describe one call for an enforcement guard.
pub fn describe_shared_tool(name: &str, args: &Value) -> SharedToolPaths {
    let Some(profile) = shared_tool_profile(name) else {
        return SharedToolPaths {
            paths: None,
            no_file_effect: false,
        };
    };
    if profile.no_file_effect {
        return SharedToolPaths {
            paths: Some(Vec::new()),
            no_file_effect: true,
        };
    }
    if !is_record(args) {
        return SharedToolPaths {
            paths: None,
            no_file_effect: false,
        };
    }
    match shared_tool_call(name, args) {
        Some(call) => SharedToolPaths {
            paths: Some(call.paths),
            no_file_effect: false,
        },
        None => SharedToolPaths {
            paths: None,
            no_file_effect: false,
        },
    }
}

/// Supply the granted workspace as the root of a pathless default-root call.
pub fn with_default_search_root(
    described: SharedToolPaths,
    name: &str,
    workspace: &str,
) -> SharedToolPaths {
    let Some(profile) = shared_tool_profile(name) else {
        return described;
    };
    if !profile.defaults_to_workspace
        || described
            .paths
            .as_ref()
            .is_none_or(|paths| !paths.is_empty())
    {
        return described;
    }
    SharedToolPaths {
        paths: Some(vec![workspace.to_owned()]),
        no_file_effect: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn write_tier_includes_view_surface_in_order() {
        let names = shared_tool_names(SharedToolTier::Write);
        assert_eq!(names.first(), Some(&"read"));
        assert!(names.contains(&RUN_CODE_NAME));
        assert!(names.ends_with(&["edit", "write"]));
        assert!(!shared_tool_names(SharedToolTier::View).contains(&"edit"));
    }

    #[test]
    fn presented_files_rewrite_every_path_in_order() {
        let args = json!({"files":[{"path":"a"},{"path":"b","title":"B"}]});
        let call = shared_tool_call("present", &args).unwrap();
        assert_eq!(call.paths, vec!["a", "b"]);
        let rewritten = rewrite_shared_tool_call(&call, &["/root/a".into(), "/root/b".into()]);
        assert_eq!(rewritten["files"][1]["path"], "/root/b");
        assert_eq!(rewritten["files"][1]["title"], "B");
    }

    #[test]
    fn pathless_searches_are_defaulted_not_file_effect_free() {
        let described = describe_shared_tool("glob", &json!({"pattern":"**/*"}));
        assert_eq!(described.paths, Some(vec![]));
        assert!(!described.no_file_effect);
        let rooted = with_default_search_root(described, "glob", "/workspace");
        assert_eq!(rooted.paths, Some(vec!["/workspace".into()]));
    }
}
