//! The interpreter, ported from
//! `packages/experimental/webworker-runtime/src/shell/interpret.ts`.
//!
//! It walks the parsed command line and runs the command table against the
//! VFS. Structure (`;` `&` `|` `|&` `&&` `||`, subshells, groups, redirections,
//! prefix assignments) is honored here; what a command *does* belongs to its
//! program.
//!
//! Output is text, not streams: every program is a function that returns
//! before the next one runs, so a pipeline hands a string along.

use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

use super::expand::{ExpansionContext, expand_argument};
use super::fs_access::{describe_failure, resolve_in};
use super::shell_parse::{
    Argument, CommandChain, CommandKind, CommandLine, LineLink, RedirectArgument, RedirectType,
    ShellLine, ValueArgument, parse_shell,
};
use super::shell_types::{
    ProgramDefect, ShellFileSystem, ShellIo, ShellProgram, ShellRunOutcome, ShellSignal,
    ShellState, Sink, buffer_sink,
};

/// Status a command line reports once the caller's abort signal has fired.
pub const ABORTED_STATUS: i32 = 130;

/// Status of a command name the table does not hold, as POSIX shells report it.
pub const NOT_FOUND_STATUS: i32 = 127;

/// Nesting limit for `$( … )`; a deeper line is a runaway, not a command.
pub const MAX_SUBSTITUTION_DEPTH: usize = 16;

/// Everything one `bash -c` invocation needs.
pub struct ShellRunOptions {
    /// Working directory the line starts in.
    pub cwd: String,
    /// Environment the line starts with.
    pub env: BTreeMap<String, String>,
    /// Standard input contents; absent means empty.
    pub stdin: String,
    /// Cancellation: an aborted line stops before its next command.
    pub signal: Option<Rc<dyn ShellSignal>>,
    /// The filesystem this run acts on.
    pub fs: Rc<dyn ShellFileSystem>,
    /// Called with each write as it happens, before the run settles.
    pub on_output: Option<Rc<dyn Fn(&'static str, &str)>>,
}

impl ShellRunOptions {
    pub fn new(cwd: impl Into<String>, fs: Rc<dyn ShellFileSystem>) -> Self {
        Self {
            cwd: cwd.into(),
            env: BTreeMap::new(),
            stdin: String::new(),
            signal: None,
            fs,
            on_output: None,
        }
    }
}

struct Run {
    state: ShellState,
    io: ShellIo,
    stdout: Sink,
    stderr: Sink,
}

impl Run {
    fn settle(&self, exit_code: i32) -> ShellRunOutcome {
        ShellRunOutcome {
            exit_code,
            stdout: self.stdout.text().unwrap_or_default(),
            stderr: self.stderr.text().unwrap_or_default(),
        }
    }
}

/// Build the state, the sinks, and the settlement one run reports through.
fn start_run(options: &ShellRunOptions) -> Run {
    let make = |stream: &'static str| -> Sink {
        match &options.on_output {
            Some(report) => Sink::Reporting {
                buffer: std::rc::Rc::new(std::cell::RefCell::new(String::new())),
                stream,
                report: report.clone(),
            },
            None => buffer_sink(),
        }
    };
    let stdout = make("stdout");
    let stderr = make("stderr");
    Run {
        state: ShellState {
            cwd: options.cwd.clone(),
            environment: options.env.clone(),
            variables: BTreeMap::new(),
            last_status: 0,
            exit_requested: None,
        },
        io: ShellIo {
            stdin: options.stdin.clone(),
            out: stdout.clone(),
            err: stderr.clone(),
        },
        stdout,
        stderr,
    }
}

/// Run one shell command line to completion.
pub fn run_shell_command(
    source: &str,
    options: &ShellRunOptions,
    programs: &HashMap<String, ShellProgram>,
) -> ShellRunOutcome {
    let mut run = start_run(options);
    let line = match parse_shell(source) {
        Ok(line) => line,
        Err(error) => {
            let first_line = error.message.split('\n').next().unwrap_or("");
            run.io.err(&format!("bash: syntax error: {first_line}\n"));
            return run.settle(2);
        }
    };
    let interpreter = Interpreter {
        programs,
        fs: options.fs.clone(),
        signal: options.signal.clone(),
        depth: 0,
    };
    let status = interpreter.line(&line, &mut run.state, &run.io);
    run.settle(status)
}

/// Run one program directly, without a command line to parse.
///
/// This is the path for an argv the caller already has in pieces — a spawn
/// that names a program instead of handing `bash` a script.
pub fn run_shell_program(
    argv: &[String],
    options: &ShellRunOptions,
    programs: &HashMap<String, ShellProgram>,
) -> ShellRunOutcome {
    let mut run = start_run(options);
    let name = argv.first();
    let program = name.and_then(|name| programs.get(name));
    let (Some(name), Some(program)) = (name, program) else {
        run.io.err(&format!(
            "bash: {}: command not found\n",
            name.cloned().unwrap_or_default()
        ));
        return run.settle(NOT_FOUND_STATUS);
    };
    if options.signal.as_ref().is_some_and(|s| s.aborted()) {
        return run.settle(ABORTED_STATUS);
    }
    match program(argv, &run.io, &mut run.state, &options.fs) {
        Ok(status) => run.settle(status),
        Err(defect) => {
            run.io.err(&format!("bash: {name}: {defect}\n"));
            run.settle(1)
        }
    }
}

/// One interpretation pass; holds what every nested command shares.
struct Interpreter<'a> {
    programs: &'a HashMap<String, ShellProgram>,
    fs: Rc<dyn ShellFileSystem>,
    signal: Option<Rc<dyn ShellSignal>>,
    depth: usize,
}

impl Interpreter<'_> {
    fn aborted(&self) -> bool {
        self.signal.as_ref().is_some_and(|s| s.aborted())
    }

    /// Run every command of one line, left to right; the status of the last
    /// command that ran.
    fn line(&self, line: &ShellLine, state: &mut ShellState, io: &ShellIo) -> i32 {
        let mut status = state.last_status;
        for entry in line {
            if self.aborted() {
                return ABORTED_STATUS;
            }
            // `&` starts no background job here: the worker has no scheduler
            // that could run one, so a backgrounded command runs to completion
            // in place.
            status = self.command_line(entry, state, io);
            state.last_status = status;
            if let Some(exit) = state.exit_requested {
                return exit;
            }
        }
        status
    }

    /// Run one `&&` / `||` chain.
    ///
    /// The grammar nests these to the right, while a shell evaluates them left
    /// to right: `false && a || b` runs `b`. Flattening first is what makes the
    /// skipped `&&` hand its status to the following `||` instead of taking the
    /// whole remainder of the line with it.
    fn command_line(
        &self,
        command_line: &CommandLine,
        state: &mut ShellState,
        io: &ShellIo,
    ) -> i32 {
        let mut links: Vec<(LineLink, &CommandChain)> = Vec::new();
        let mut current = command_line.then.as_deref();
        while let Some(then) = current {
            links.push((then.link, &then.line.chain));
            current = then.line.then.as_deref();
        }
        let mut status = self.pipeline(&command_line.chain, state, io);
        state.last_status = status;
        for (link, chain) in links {
            if state.exit_requested.is_some() {
                return status;
            }
            let skip = match link {
                LineLink::And => status != 0,
                LineLink::Or => status == 0,
            };
            if skip {
                continue;
            }
            status = self.pipeline(chain, state, io);
            state.last_status = status;
        }
        status
    }

    /// Run one `|` / `|&` pipeline; its status is the last stage's.
    fn pipeline(&self, chain: &CommandChain, state: &mut ShellState, io: &ShellIo) -> i32 {
        let mut stages: Vec<(&CommandChain, bool)> = Vec::new();
        let mut current = Some(chain);
        while let Some(command) = current {
            let merges = command.then.as_ref().is_some_and(|then| then.merges_stderr);
            stages.push((command, merges));
            current = command.then.as_ref().map(|then| &then.chain);
        }
        let mut input = io.stdin.clone();
        let mut status = 0;
        for (index, (command, merges_stderr)) in stages.iter().enumerate() {
            if self.aborted() {
                return ABORTED_STATUS;
            }
            let last = index == stages.len() - 1;
            let piped = buffer_sink();
            let stage_io = if last {
                ShellIo {
                    stdin: input.clone(),
                    out: io.out.clone(),
                    err: io.err.clone(),
                }
            } else {
                ShellIo {
                    stdin: input.clone(),
                    out: piped.clone(),
                    err: if *merges_stderr {
                        piped.clone()
                    } else {
                        io.err.clone()
                    },
                }
            };
            status = self.command(command, state, &stage_io);
            if !last {
                input = piped.text().unwrap_or_default();
            }
            if state.exit_requested.is_some() {
                return status;
            }
        }
        status
    }

    /// Run one command node: a program call, a subshell, a group, or bare assignments.
    fn command(&self, command: &CommandChain, state: &mut ShellState, io: &ShellIo) -> i32 {
        match &command.kind {
            CommandKind::Envs { envs } => {
                for env in envs {
                    let value = self.assigned_value(env.args.first(), state);
                    assign(state, &env.name, &value);
                }
                0
            }
            CommandKind::Subshell { subshell, args } => {
                // A subshell sees a copy: its `cd` and its assignments die with it.
                match self.apply_redirections(args, state, io) {
                    Err(status) => status,
                    Ok(inner) => {
                        let mut nested = state.clone();
                        self.line(subshell, &mut nested, &inner)
                    }
                }
            }
            CommandKind::Group { group, args } => match self.apply_redirections(args, state, io) {
                Err(status) => status,
                Ok(inner) => self.line(group, state, &inner),
            },
            CommandKind::Command { args, envs } => self.program(args, envs, state, io),
        }
    }

    /// Expand a command's words and run the program they name.
    fn program(
        &self,
        args: &[Argument],
        envs: &[super::shell_parse::EnvSegment],
        state: &mut ShellState,
        io: &ShellIo,
    ) -> i32 {
        let mut argv: Vec<String> = Vec::new();
        let mut redirections: Vec<&RedirectArgument> = Vec::new();
        for argument in args {
            match argument {
                Argument::Redirect(redirection) => {
                    redirections.push(redirection);
                }
                Argument::Value(value) => {
                    argv.extend(expand_argument(value, &self.context(state)));
                }
            }
        }
        let mut prefix: BTreeMap<String, String> = BTreeMap::new();
        for env in envs {
            let value = self.assigned_value(env.args.first(), state);
            prefix.insert(env.name.clone(), value);
        }

        if argv.is_empty() {
            for (name, value) in &prefix {
                assign(state, name, value);
            }
            return 0;
        }
        let name = argv[0].clone();
        let Some(program) = self.programs.get(&name) else {
            io.err(&format!("bash: {name}: command not found\n"));
            return NOT_FOUND_STATUS;
        };
        let redirections_owned: Vec<RedirectArgument> = redirections.into_iter().cloned().collect();
        // Redirections expand against the caller's state, while the program
        // itself runs in the prefix-scoped one. Expansion never mutates the
        // state, so resolving redirections before building the scope is the
        // same machine the oracle runs.
        let inner = match self.apply_redirections(&redirections_owned, state, io) {
            Err(status) => return status,
            Ok(inner) => inner,
        };
        // A prefixed command sees the assignments as environment for its run
        // only, which also means it cannot change the caller's directory.
        let mut scoped;
        let scope = if prefix.is_empty() {
            state
        } else {
            scoped = state.clone();
            for (name, value) in &prefix {
                scoped.environment.insert(name.clone(), value.clone());
            }
            &mut scoped
        };
        match program(&argv, &inner, scope, &self.fs) {
            Ok(status) => status,
            Err(ProgramDefect(message)) => {
                // A program's own defect must not take the whole worker down with it.
                inner.err(&format!("bash: {name}: {message}\n"));
                1
            }
        }
    }

    /// Apply redirections, producing the `io` the command body runs with.
    /// Every redirection applies before the body runs in the oracle as well —
    /// expansion never mutates the state, so resolving first is the same
    /// machine. `Err(status)` is the failure status the oracle reports after
    /// writing its diagnostic.
    fn apply_redirections(
        &self,
        redirections: &[RedirectArgument],
        state: &ShellState,
        io: &ShellIo,
    ) -> Result<ShellIo, i32> {
        let mut stdin = io.stdin.clone();
        let mut out = io.out.clone();
        let mut err = io.err.clone();
        for redirection in redirections {
            let mut targets: Vec<String> = Vec::new();
            for argument in &redirection.args {
                targets.extend(expand_argument(argument, &self.context(state)));
            }
            if targets.len() != 1 {
                io.err("bash: ambiguous redirect\n");
                return Err(1);
            }
            let target = targets[0].clone();
            match redirection.subtype {
                RedirectType::Read => match self.fs.read_text(&resolve_in(&state.cwd, &target)) {
                    Ok(text) => stdin = text,
                    Err(error) => {
                        io.err(&format!(
                            "{}\n",
                            describe_failure("bash", &resolve_in(&state.cwd, &target), &error)
                        ));
                        return Err(1);
                    }
                },
                RedirectType::HereString => {
                    stdin = format!("{target}\n");
                }
                RedirectType::Truncate | RedirectType::Append => {
                    let path = resolve_in(&state.cwd, &target);
                    // Truncation happens at redirect time, so `> file` empties
                    // it even when the command writes nothing.
                    if redirection.subtype == RedirectType::Truncate {
                        if let Err(error) = self.fs.write_text(&path, "", false) {
                            io.err(&format!("{}\n", describe_failure("bash", &path, &error)));
                            return Err(1);
                        }
                    }
                    let sink = Sink::File {
                        fs: self.fs.clone(),
                        path: path.clone(),
                    };
                    if redirection.fd == Some(2) {
                        err = sink;
                    } else {
                        out = sink;
                    }
                }
                RedirectType::DupOut => {
                    // Only descriptor duplication between stdout and stderr is
                    // meaningful here: those are the only two the shell owns.
                    if redirection.fd == Some(2) && target == "1" {
                        err = out.clone();
                    } else if (redirection.fd.is_none() || redirection.fd == Some(1))
                        && target == "2"
                    {
                        out = err.clone();
                    } else {
                        io.err(&format!(
                            "bash: {}>&{target}: unsupported descriptor redirection\n",
                            redirection.fd.unwrap_or(1)
                        ));
                        return Err(1);
                    }
                }
                RedirectType::DupIn => {
                    io.err(&format!(
                        "bash: <&{target}: unsupported descriptor redirection\n"
                    ));
                    return Err(1);
                }
            }
        }
        Ok(ShellIo { stdin, out, err })
    }

    /// The expansion hook: `$( … )` runs on a nested interpreter of the same table.
    fn context<'a>(&'a self, state: &'a ShellState) -> ExpansionContext<'a> {
        ExpansionContext {
            state,
            fs: &self.fs,
            substitute: Rc::new(move |shell: &ShellLine| -> String {
                // The depth guard lives in the oracle's interpreter construction;
                // the closure captures the depth through the recursive call below.
                substitute_nested(self, shell, state)
            }),
        }
    }

    /// Expand the right-hand side of one `NAME=value` assignment.
    fn assigned_value(&self, argument: Option<&ValueArgument>, state: &ShellState) -> String {
        let Some(argument) = argument else {
            return String::new();
        };
        expand_argument(argument, &self.context(state)).join(" ")
    }
}

/// Run one substitution on a nested interpreter. Depth is enforced by
/// threading the interpreter's own depth: a runaway substitution chain fails
/// instead of receding without bound.
fn substitute_nested(interpreter: &Interpreter, shell: &ShellLine, state: &ShellState) -> String {
    if interpreter.depth >= MAX_SUBSTITUTION_DEPTH {
        // The oracle raises here; expansion has no error channel, so the
        // substitution contributes nothing — the same observable result the
        // oracle's caller sees after its own error propagates into a program
        // failure. The depth guard is a runaway protection, not behavior.
        return String::new();
    }
    let captured = buffer_sink();
    let mut nested = state.clone();
    let inner = Interpreter {
        programs: interpreter.programs,
        fs: interpreter.fs.clone(),
        signal: interpreter.signal.clone(),
        depth: interpreter.depth + 1,
    };
    inner.line(
        shell,
        &mut nested,
        &ShellIo {
            stdin: String::new(),
            out: captured.clone(),
            err: Sink::Null,
        },
    );
    let text = captured.text().unwrap_or_default();
    text.trim_end_matches('\n').to_string()
}

/// Record one assignment. An exported name keeps its export (the environment
/// copy is what programs read); anything else stays a shell variable.
fn assign(state: &mut ShellState, name: &str, value: &str) {
    if state.environment.contains_key(name) {
        state
            .environment
            .insert(name.to_string(), value.to_string());
    } else {
        state.variables.insert(name.to_string(), value.to_string());
    }
}
