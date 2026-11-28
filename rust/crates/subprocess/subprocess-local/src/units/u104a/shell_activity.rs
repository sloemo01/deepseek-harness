//! Private shell lifecycle files; ordinary output never authorizes reclamation.

use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

fn quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

fn write_private_new(path: &Path, text: &str) -> io::Result<()> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(text.as_bytes())
}

/// Terminal lifecycle state produced by shell prompt hooks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerminalActivityState {
    Unknown,
    Idle,
    Busy,
}

/// Lifecycle evidence fenced by monotonically increasing local revisions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TerminalActivity {
    pub state: TerminalActivityState,
    pub revision: u64,
}

/// Opt-in startup integration and revision tracking for one interactive shell.
pub struct ShellActivity {
    directory: PathBuf,
    /// Shell launch preserving supported user startup files.
    pub argv: Vec<String>,
    /// Environment with any temporary startup redirect.
    pub env: BTreeMap<String, String>,
    revision: u64,
    observed: String,
    invalidated: Option<String>,
}

impl ShellActivity {
    pub fn new(directory: PathBuf, argv: Vec<String>, env: BTreeMap<String, String>) -> Self {
        Self {
            directory,
            argv,
            env,
            revision: 0,
            observed: String::new(),
            invalidated: None,
        }
    }

    /// Invalidate prompt evidence before delivering input or a foreground signal.
    pub fn invalidate(&mut self) {
        self.invalidated = Some(self.read());
        self.revision += 1;
    }

    /// Read the latest top-level shell transition, fenced against input since
    /// that transition. Process ownership must still be checked separately.
    pub fn inspect(&mut self, pid: u32) -> TerminalActivity {
        let record = self.read();
        if record != self.observed {
            self.observed = record.clone();
            self.revision += 1;
        }
        let state = parse_activity_record(&record)
            .filter(|(record_pid, _, _)| {
                *record_pid == pid && Some(record.as_str()) != self.invalidated.as_deref()
            })
            .map(|(_, _, state)| state)
            .unwrap_or(TerminalActivityState::Unknown);
        TerminalActivity {
            state,
            revision: self.revision,
        }
    }

    /// Remove private startup and status files after process quiescence.
    pub fn dispose(self) {
        let _ = fs::remove_dir_all(&self.directory);
    }

    fn read(&self) -> String {
        fs::read_to_string(self.directory.join("state")).unwrap_or_default()
    }
}

/// Parse exactly `<pid>:<sequence>:<idle|busy>\n?`.
pub fn parse_activity_record(record: &str) -> Option<(u32, u64, TerminalActivityState)> {
    let text = record.strip_suffix('\n').unwrap_or(record);
    let mut fields = text.split(':');
    let pid = fields.next()?.parse().ok()?;
    let sequence = fields.next()?.parse().ok()?;
    let state = match fields.next()? {
        "idle" => TerminalActivityState::Idle,
        "busy" => TerminalActivityState::Busy,
        _ => return None,
    };
    fields.next().is_none().then_some((pid, sequence, state))
}

/// Minimal terminal spawn shape consumed by shell integration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellLaunchSpec {
    pub argv: Vec<String>,
    pub shell_activity: bool,
}

fn private_shell_dir() -> io::Result<PathBuf> {
    let directory = std::env::temp_dir().join(format!(
        "dsh-shell-{}-{}",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    fs::create_dir(&directory)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&directory, fs::Permissions::from_mode(0o700))?;
    }
    Ok(directory)
}

/// Bash startup integration preserving `~/.bashrc`, prompt command arrays,
/// readonly-hook refusal, busy evidence through PS0, and trap invalidation.
pub fn bash_integration_script(state: &str, guards: &str) -> String {
    let state = quote(state);
    let guards = quote(guards);
    let busy = quote(&format!(
        "$(builtin printf '%s:%s:busy' \"$__dsh_shell_pid\" \"$__dsh_shell_sequence\" >| {state})"
    ));
    format!(
        concat!(
            "[[ ! -r ~/.bashrc ]] || builtin source ~/.bashrc\n",
            "if (( BASH_VERSINFO[0] > 4 || (BASH_VERSINFO[0] == 4 && BASH_VERSINFO[1] >= 4) )) && [[ ! $(declare -p PROMPT_COMMAND PS0 2>/dev/null) =~ declare\\ -[^[:space:]]*r ]]; then\n",
            "  __dsh_shell_pid=$BASHPID; __dsh_shell_sequence=0\n",
            "  __dsh_shell_idle() {{\n",
            "    local result=$?\n",
            "    if [[ $BASHPID == \"$__dsh_shell_pid\" ]]; then\n",
            "      (( ++__dsh_shell_sequence ))\n",
            "      local activity=idle\n",
            "      builtin trap -p >| {guards}\n",
            "      [[ ! -s {guards} ]] || activity=unknown\n",
            "      builtin printf '%s:%s:%s\\n' \"$BASHPID\" \"$__dsh_shell_sequence\" \"$activity\" >| {state}\n",
            "    fi\n",
            "    return \"$result\"\n",
            "  }}\n",
            "  if [[ $(declare -p PROMPT_COMMAND 2>/dev/null) == \"declare -a \"* ]]; then\n",
            "    PROMPT_COMMAND+=(__dsh_shell_idle)\n",
            "  else\n",
            "    PROMPT_COMMAND=\"${{PROMPT_COMMAND}}\"$'\\n'\"__dsh_shell_idle\"\n",
            "  fi\n",
            "  PS0+={busy}\n",
            "fi\n\n"
        ),
        state = state,
        guards = guards,
        busy = busy
    )
}

/// Zsh startup integration preserving the caller's ZDOTDIR startup chain while
/// temporarily redirecting top-level startup to the private directory.
pub fn zsh_integration_script(state: &str, guards: &str, original_zdotdir: Option<&str>) -> String {
    let state = quote(state);
    let guards = quote(guards);
    let zdotdir = original_zdotdir.map_or_else(|| "unset ZDOTDIR".to_owned(), quote);
    format!(
        concat!(
            "{zdotdir}\n",
            "[[ ! -r ${{ZDOTDIR:-$HOME}}/.zshenv ]] || builtin source \"${{ZDOTDIR:-$HOME}}/.zshenv\"\n",
            "typeset -g __dsh_shell_pid=$$ __dsh_shell_sequence=0\n",
            "__dsh_shell_activity() {{\n",
            "  (( ZSH_SUBSHELL == 0 && $$ == __dsh_shell_pid )) || return\n",
            "  (( ++__dsh_shell_sequence ))\n",
            "  builtin printf '%s:%s:%s\\n' \"$$\" \"$__dsh_shell_sequence\" \"$1\" >| {state}\n",
            "  return 0\n",
            "}}\n",
            "__dsh_shell_idle() {{\n",
            "  {{ builtin trap; zle -F; }} >| {guards}\n",
            "  if [[ $CONTEXT != start || -n $BUFFER ]]; then __dsh_shell_activity busy\n",
            "  elif [[ -s {guards} || -n ${{(k)functions[(I)TRAP*]}} ]]; then __dsh_shell_activity unknown\n",
            "  else __dsh_shell_activity idle; fi\n",
            "}}\n",
            "__dsh_shell_busy() {{ __dsh_shell_activity busy }}\n",
            "__dsh_shell_init() {{\n",
            "  autoload -Uz add-zle-hook-widget add-zsh-hook\n",
            "  add-zle-hook-widget line-init __dsh_shell_idle\n",
            "  add-zle-hook-widget line-finish __dsh_shell_busy\n",
            "  add-zsh-hook preexec __dsh_shell_busy\n",
            "  precmd_functions=(${{precmd_functions:#__dsh_shell_init}})\n",
            "}}\n",
            "typeset -ga precmd_functions\n",
            "precmd_functions+=(__dsh_shell_init)\n\n"
        ),
        zdotdir = zdotdir,
        state = state,
        guards = guards
    )
}

/// Prepare optional Bash or Zsh integration for a plain, non-login interactive
/// launch. Custom arguments and wrapped executables remain unmodified.
pub fn prepare_shell_activity(
    spec: &ShellLaunchSpec,
    env: &BTreeMap<String, String>,
    windows: bool,
) -> io::Result<Option<ShellActivity>> {
    if !spec.shell_activity || windows || spec.argv.len() != 2 || spec.argv[1] != "-i" {
        return Ok(None);
    }
    let shell = Path::new(&spec.argv[0])
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("");
    if shell != "bash" && shell != "zsh" {
        return Ok(None);
    }
    let directory = private_shell_dir()?;
    let state = directory.join("state");
    let guards = directory.join("guards");
    let result = if shell == "bash" {
        let rc = directory.join("bashrc");
        write_private_new(
            &rc,
            &bash_integration_script(state.to_str().unwrap_or(""), guards.to_str().unwrap_or("")),
        )?;
        ShellActivity::new(
            directory,
            vec![
                spec.argv[0].clone(),
                "--rcfile".into(),
                rc.to_string_lossy().into_owned(),
                "-i".into(),
            ],
            env.clone(),
        )
    } else {
        write_private_new(
            &directory.join(".zshenv"),
            &zsh_integration_script(
                state.to_str().unwrap_or(""),
                guards.to_str().unwrap_or(""),
                env.get("ZDOTDIR").map(String::as_str),
            ),
        )?;
        let mut env = env.clone();
        env.insert("ZDOTDIR".into(), directory.to_string_lossy().into_owned());
        ShellActivity::new(directory, spec.argv.clone(), env)
    };
    Ok(Some(result))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn activity_record_shape_is_strict() {
        assert_eq!(
            parse_activity_record("12:3:idle\n"),
            Some((12, 3, TerminalActivityState::Idle))
        );
        assert_eq!(
            parse_activity_record("12:3:busy"),
            Some((12, 3, TerminalActivityState::Busy))
        );
        assert_eq!(parse_activity_record("12:3:unknown"), None);
        assert_eq!(parse_activity_record("12:3:idle:x"), None);
    }

    #[test]
    fn inspection_fences_pid_and_invalidated_records() {
        let directory =
            std::env::temp_dir().join(format!("dsh-shell-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&directory).unwrap();
        let mut activity = ShellActivity::new(directory.clone(), vec![], BTreeMap::new());
        let mut file = fs::File::create(directory.join("state")).unwrap();
        writeln!(file, "12:1:idle").unwrap();
        drop(file);
        assert_eq!(activity.inspect(12).state, TerminalActivityState::Idle);
        activity.invalidate();
        assert_eq!(activity.inspect(12).state, TerminalActivityState::Unknown);
        assert_eq!(activity.inspect(13).state, TerminalActivityState::Unknown);
        activity.dispose();
    }
}
