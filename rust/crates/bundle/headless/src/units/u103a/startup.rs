//! Command-line grammar and validation for the one-shot headless profile.

use std::path::Path;

/// Stable Cordis plugin name.
pub const PLUGIN_NAME: &str = "headless-startup";
/// Service consumed by the runner row.
pub const HEADLESS_STARTUP_SERVICE: &str = "headlessStartup";
/// Approval choices mirrored from `dsh-user-approval`.
pub const APPROVAL_POLICIES: [&str; 2] = ["ask", "never"];

/// Parsed immutable values published as `headlessStartup`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HeadlessStartupValues {
    /// Task text, absent when stdin supplies it.
    pub task: Option<String>,
    /// Exact Session identity to adopt.
    pub session_id: Option<String>,
    /// Whether stdout is newline-delimited JSON instead of final text.
    pub json: bool,
    /// Permission preset selected before approval behavior.
    pub permission_mode: Option<String>,
    /// Approval behavior applied after the permission preset.
    pub approval_policy: Option<String>,
    /// Deduplicated absolute write grants requested by `--add-dir`.
    pub additional_writable_roots: Option<Vec<String>>,
}

/// Usage rejection. `message` deliberately omits Commander's `error:` prefix
/// because the JSON output contract uses the bare runtime-error spelling.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StartupError {
    pub message: String,
    pub code: &'static str,
    pub exit_code: i32,
}

impl StartupError {
    fn usage(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            code: "commander.usage",
            exit_code: 1,
        }
    }
}

impl std::fmt::Display for StartupError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for StartupError {}

/// Whether the raw invocation really contains the `--json` flag.
///
/// Scanning stops at `--` and skips operands of value-taking options. This is
/// important because a positional literal `--json` does not opt the process
/// into the machine-readable error contract.
pub fn json_requested(argv: &[String]) -> bool {
    let mut index = 0;
    while index < argv.len() {
        let argument = &argv[index];
        if argument == "--" {
            return false;
        }
        if argument == "--json" {
            return true;
        }
        if matches!(
            argument.as_str(),
            "--session-id" | "--permission-mode" | "--approval-policy" | "--add-dir"
        ) {
            index += 1;
        }
        index += 1;
    }
    false
}

fn take_value(
    argv: &[String],
    index: &mut usize,
    option: &'static str,
) -> Result<String, StartupError> {
    *index += 1;
    if *index >= argv.len() {
        return Err(StartupError::usage(format!(
            "option '{option} <value>' argument missing"
        )));
    }
    Ok(argv[*index].clone())
}

fn validate_non_empty(value: &str, option: &str, noun: &str) -> Result<(), StartupError> {
    if value.trim().is_empty() {
        Err(StartupError::usage(format!(
            "{option} requires a non-empty {noun}"
        )))
    } else {
        Ok(())
    }
}

/// Parse the `dsh --profile headless` grammar.
///
/// The command accepts one variadic task positional whose words are joined by
/// spaces. `-` means stdin and must be the only positional. Repeatable
/// `--add-dir` values are deduplicated while preserving first-use order, as
/// the TypeScript implementation does through `new Set`.
pub fn parse_headless_args(
    argv: &[String],
    stdin_is_tty: bool,
) -> Result<HeadlessStartupValues, StartupError> {
    let mut json = false;
    let mut session_id = None;
    let mut permission_mode = None;
    let mut approval_policy = None;
    let mut add_dirs: Vec<String> = Vec::new();
    let mut positional: Vec<String> = Vec::new();
    let mut after_double_dash = false;
    let mut index = 0;

    while index < argv.len() {
        let argument = &argv[index];
        if after_double_dash {
            positional.push(argument.clone());
            index += 1;
            continue;
        }
        match argument.as_str() {
            "--" => after_double_dash = true,
            "--json" => json = true,
            "-h" | "--help" => {
                return Err(StartupError {
                    message: headless_help(),
                    code: "commander.helpDisplayed",
                    exit_code: 0,
                });
            }
            "--session-id" => {
                session_id = Some(take_value(argv, &mut index, "--session-id")?);
            }
            "--permission-mode" => {
                permission_mode = Some(take_value(argv, &mut index, "--permission-mode")?);
            }
            "--approval-policy" => {
                approval_policy = Some(take_value(argv, &mut index, "--approval-policy")?);
            }
            "--add-dir" => {
                add_dirs.push(take_value(argv, &mut index, "--add-dir")?);
            }
            unknown if unknown.starts_with('-') && unknown != "-" => {
                return Err(StartupError::usage(format!("unknown option '{unknown}'")));
            }
            _ => positional.push(argument.clone()),
        }
        index += 1;
    }

    if positional.len() > 1 && positional.iter().any(|part| part == "-") {
        return Err(StartupError::usage("`-` must be the only task argument"));
    }
    let joined = positional.join(" ");
    if !positional.is_empty() && joined.trim().is_empty() {
        return Err(StartupError::usage(
            "a task is required, for example: dsh --profile headless \"run the tests\"",
        ));
    }
    let task = if positional.is_empty() {
        None
    } else {
        Some(joined)
    };
    if task.is_none() && stdin_is_tty {
        return Err(StartupError::usage(
            "a task is required, for example: dsh --profile headless \"run the tests\"",
        ));
    }

    if let Some(value) = &session_id {
        validate_non_empty(value, "--session-id", "session id")?;
    }
    if let Some(value) = &permission_mode {
        validate_non_empty(value, "--permission-mode", "preset name")?;
    }
    if let Some(value) = &approval_policy {
        if !APPROVAL_POLICIES.contains(&value.as_str()) {
            return Err(StartupError::usage(format!(
                "option '--approval-policy <policy>' argument '{value}' is invalid. Allowed choices are {}.",
                APPROVAL_POLICIES.join(", ")
            )));
        }
    }
    if add_dirs
        .iter()
        .any(|path| !Path::new(path).is_absolute() || path.contains('\0'))
    {
        return Err(StartupError::usage(
            "--add-dir requires an absolute directory path in the execution environment",
        ));
    }
    let mut deduplicated = Vec::new();
    for path in add_dirs {
        if !deduplicated.contains(&path) {
            deduplicated.push(path);
        }
    }

    Ok(HeadlessStartupValues {
        task,
        session_id,
        json,
        permission_mode: permission_mode.map(|value| value.trim().to_owned()),
        approval_policy,
        additional_writable_roots: (!deduplicated.is_empty()).then_some(deduplicated),
    })
}

/// Exact user-facing help text of the headless profile.
pub fn headless_help() -> String {
    "Usage: dsh --profile headless [options] [task...]\n\n\
Answer one task and exit; the answer goes to stdout and diagnostics to stderr.\n\n\
Options:\n\
  -h, --help                    show this help\n\
  --json                        write newline-delimited run events to stdout instead of the final message\n\
  --session-id <id>             adopt the persisted Session with this id; an unknown id is an error\n\
  --permission-mode <preset>    select a configured permission preset for this task, including on resume\n\
  --approval-policy <policy>    set approval behavior after selecting the permission preset (choices: \"ask\", \"never\")\n\
  --add-dir <path>              allow an additional physical absolute directory under workspace-write (repeatable)\n\n\
Arguments:\n\
  task                          the task text; multiple words are joined by spaces, and `-` reads stdin\n\n\
Examples:\n\
  dsh --profile headless \"run the tests\"          answer one task and exit\n\
  echo \"run the tests\" | dsh --profile headless   read the task from stdin\n\
  dsh --profile headless --json \"run the tests\"   emit machine-readable run events\n\
  dsh --profile headless --session-id session-… \"continue\"   resume an existing Session\n\
  dsh --profile headless --permission-mode workspace-write --add-dir /repo/.git \"commit the fix\"\n\
                                                        grant shared Git metadata for this task\n"
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    #[test]
    fn json_scanner_skips_option_operands() {
        assert!(!json_requested(&strings(&["--session-id", "--json"])));
        assert!(json_requested(&strings(&["--json", "--session-id", "x"])));
        assert!(!json_requested(&strings(&["--", "--json"])));
    }

    #[test]
    fn joins_task_words_and_deduplicates_dirs() {
        let parsed = parse_headless_args(
            &strings(&[
                "--add-dir",
                "/tmp",
                "--add-dir",
                "/tmp",
                "run",
                "the",
                "tests",
            ]),
            true,
        )
        .unwrap();
        assert_eq!(parsed.task.as_deref(), Some("run the tests"));
        assert_eq!(
            parsed.additional_writable_roots.as_deref(),
            Some(&["/tmp".to_owned()][..])
        );
    }

    #[test]
    fn rejects_stdin_marker_mixed_with_words() {
        let error = parse_headless_args(&strings(&["-", "x"]), true).unwrap_err();
        assert_eq!(error.message, "`-` must be the only task argument");
    }
}
