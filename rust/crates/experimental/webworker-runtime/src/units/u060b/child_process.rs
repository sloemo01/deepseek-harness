//! `node:child_process` semantics over the worker shell.
//!
//! Rust cannot reach back into the TypeScript shell interpreter. The process
//! execution seam is therefore deliberately narrow: [`CommandExecutor`] is the
//! cross-lane facade a shell implementation registers, while this module owns
//! the exact Node-visible argument normalization, ENOENT shape, pipes, events,
//! process-table facts, and `spawnSync` result contract.

use std::collections::{BTreeMap, HashMap};
use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;

use serde_json::Value;

use crate::units::u052a::events::EventEmitter;

pub const MODULE: &str = "node:child_process";

/// Per-stream disposition, as Node's `stdio` array spells it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StdioSetting {
    Pipe,
    Ignore,
    Inherit,
}

/// The spawn options this shim reads; additional Node options do not apply to
/// the worker process model.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorkerSpawnOptions {
    pub cwd: Option<String>,
    pub env: Option<HashMap<String, Option<String>>>,
    pub stdio: Option<Vec<StdioSetting>>,
    /// Accepted and ignored: process groups do not exist in the worker model.
    pub detached: Option<bool>,
}

/// Node-shaped errno exception facts retained in structured form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkerErrnoError {
    pub message: String,
    pub code: Option<String>,
    pub errno: Option<i32>,
    pub path: Option<String>,
    pub syscall: Option<String>,
}

impl std::fmt::Display for WorkerErrnoError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for WorkerErrnoError {}

/// Normalize the `stdio` option into the three-entry form the shim reads.
pub fn stdio_of(option: Option<&[StdioSetting]>) -> Vec<StdioSetting> {
    match option {
        None => vec![StdioSetting::Pipe, StdioSetting::Pipe, StdioSetting::Pipe],
        Some(values) => vec![
            values.first().copied().unwrap_or(StdioSetting::Pipe),
            values.get(1).copied().unwrap_or(StdioSetting::Pipe),
            values.get(2).copied().unwrap_or(StdioSetting::Pipe),
        ],
    }
}

/// Node's single-string `stdio` spelling.
pub fn stdio_single(setting: StdioSetting) -> Vec<StdioSetting> {
    vec![setting, setting, setting]
}

/// The environment a command runs with: caller map or inherited environment,
/// minus the removals Node allows through `undefined` in JavaScript.
pub fn environment_of(
    option: Option<&HashMap<String, Option<String>>>,
) -> BTreeMap<String, String> {
    let source: HashMap<String, Option<String>> = match option {
        Some(values) => values.clone(),
        None => std::env::vars()
            .map(|(key, value)| (key, Some(value)))
            .collect(),
    };
    source
        .into_iter()
        .filter_map(|(key, value)| value.map(|value| (key, value)))
        .collect()
}

/// A missing program fails exactly the way Node fails a missing binary.
pub fn spawn_enoent(program: &str) -> WorkerErrnoError {
    WorkerErrnoError {
        message: format!("spawn {program} ENOENT"),
        code: Some("ENOENT".into()),
        errno: Some(-2),
        path: Some(program.into()),
        syscall: Some(format!("spawn {program}")),
    }
}

pub fn invalid_file_argument(program: &str) -> WorkerErrnoError {
    WorkerErrnoError {
        message: format!("The \"file\" argument must be a non-empty string. Received {program}"),
        code: Some("ERR_INVALID_ARG_TYPE".into()),
        errno: None,
        path: None,
        syscall: None,
    }
}

/// Whether this argv is a shell invocation whose script the interpreter parses.
pub fn shell_script_of(argv: &[String]) -> Option<String> {
    let program = argv.first().map(String::as_str);
    let flag = argv.get(1).map(String::as_str);
    if (program != Some("bash") && program != Some("sh")) || flag != Some("-c") {
        return None;
    }
    Some(argv.get(2).cloned().unwrap_or_default())
}

/// The readable half of a pipe: byte chunks plus end/close delivery.
pub struct WorkerReadable {
    events: EventEmitter,
    destroyed: Mutex<bool>,
    contents: Mutex<Vec<u8>>,
}

impl Default for WorkerReadable {
    fn default() -> Self {
        Self {
            events: EventEmitter::new(),
            destroyed: Mutex::new(false),
            contents: Mutex::new(vec![]),
        }
    }
}

impl WorkerReadable {
    pub fn new() -> Self {
        Self::default()
    }

    /// Configuration is accepted as a no-op because chunks are always UTF-8
    /// bytes in the oracle.
    pub fn set_encoding(&self) {}

    pub fn pause(&self) {}
    pub fn resume(&self) {}

    pub fn on_data(&self, listener: crate::units::u052a::events::Listener) {
        self.events.on("data", listener);
    }

    pub fn on_end(&self, listener: crate::units::u052a::events::Listener) {
        self.events.on("end", listener);
    }

    pub fn push(&self, bytes: &[u8]) {
        if *self.destroyed.lock().expect("worker pipe poisoned") || bytes.is_empty() {
            return;
        }
        self.contents
            .lock()
            .expect("worker pipe contents poisoned")
            .extend_from_slice(bytes);
        self.events.emit(
            "data",
            &[Value::String(String::from_utf8_lossy(bytes).into_owned())],
        );
    }

    pub fn finish(&self) {
        if *self.destroyed.lock().expect("worker pipe poisoned") {
            return;
        }
        self.events.emit("end", &[]);
    }

    pub fn contents(&self) -> Vec<u8> {
        self.contents
            .lock()
            .expect("worker pipe contents poisoned")
            .clone()
    }

    pub fn destroy(&self) {
        *self.destroyed.lock().expect("worker pipe poisoned") = true;
        self.events.emit("close", &[]);
    }
}

/// The writable half of stdin: the batch write the subprocess service performs.
#[derive(Default)]
pub struct WorkerWritable {
    events: EventEmitter,
    text: Mutex<Vec<u8>>,
}

impl WorkerWritable {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn write(&self, chunk: impl AsRef<[u8]>) -> bool {
        self.text
            .lock()
            .expect("worker stdin poisoned")
            .extend_from_slice(chunk.as_ref());
        true
    }

    pub fn end(&self, chunk: Option<&[u8]>) {
        if let Some(chunk) = chunk {
            self.write(chunk);
        }
        self.events.emit("finish", &[]);
    }

    pub fn contents(&self) -> Vec<u8> {
        self.text.lock().expect("worker stdin poisoned").clone()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessOutput {
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub exit_code: i32,
}

/// Execution facts passed to the shell facade.
#[derive(Clone)]
pub struct CommandExecution {
    pub argv: Vec<String>,
    pub script: Option<String>,
    pub cwd: String,
    pub env: BTreeMap<String, String>,
    /// Bytes already written when execution was submitted. Interactive shell
    /// implementations should prefer `stdin_pipe`, which continues to observe
    /// writes after submission.
    pub stdin: Vec<u8>,
    /// Live stdin pipe when stdio requested one. The oracle's shell consumes
    /// writes made immediately after `spawn` returns; exposing the pipe keeps
    /// that ordering available to native executors.
    pub stdin_pipe: Option<Arc<WorkerWritable>>,
}

/// Cross-lane shell facade. The TypeScript oracle's in-worker shell implements
/// this contract; this module must not silently fall back to the host kernel.
pub trait CommandExecutor: Send + Sync + 'static {
    fn execute(&self, execution: CommandExecution) -> Result<ProcessOutput, WorkerErrnoError>;
}

/// Explicit host executor for native integration tests and future product
/// adapters. It is *not* installed by default because that would violate the
/// worker oracle's virtual-shell containment.
pub struct SystemCommandExecutor;

impl CommandExecutor for SystemCommandExecutor {
    fn execute(&self, execution: CommandExecution) -> Result<ProcessOutput, WorkerErrnoError> {
        let mut command = Command::new(&execution.argv[0]);
        command
            .args(&execution.argv[1..])
            .current_dir(&execution.cwd)
            .env_clear()
            .envs(&execution.env)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command.spawn().map_err(|error| WorkerErrnoError {
            message: error.to_string(),
            code: Some("ENOENT".into()),
            errno: None,
            path: Some(execution.argv[0].clone()),
            syscall: Some(format!("spawn {}", execution.argv[0])),
        })?;
        if let Some(mut stdin) = child.stdin.take() {
            stdin
                .write_all(&execution.stdin)
                .map_err(|error| WorkerErrnoError {
                    message: error.to_string(),
                    code: Some("EPIPE".into()),
                    errno: None,
                    path: None,
                    syscall: Some("write".into()),
                })?;
        }
        let output = child.wait_with_output().map_err(|error| WorkerErrnoError {
            message: error.to_string(),
            code: None,
            errno: None,
            path: None,
            syscall: Some("wait".into()),
        })?;
        Ok(ProcessOutput {
            stdout: output.stdout,
            stderr: output.stderr,
            exit_code: output.status.code().unwrap_or(-1),
        })
    }
}

fn executor_slot() -> &'static Mutex<Option<Arc<dyn CommandExecutor>>> {
    static SLOT: OnceLock<Mutex<Option<Arc<dyn CommandExecutor>>>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(None))
}

/// Install the worker shell executor. Integration owns calling this once the
/// shell lane is available; no implicit host fallback is installed.
pub fn register_command_executor(executor: Arc<dyn CommandExecutor>) {
    *executor_slot().lock().expect("command executor poisoned") = Some(executor);
}

fn active_executor() -> Option<Arc<dyn CommandExecutor>> {
    executor_slot()
        .lock()
        .expect("command executor poisoned")
        .clone()
}

/// A synchronous virtual executable probe/rewrite, the narrow seam used by the
/// Landlock launcher lane.
pub trait VirtualExecutable: Send + Sync + 'static {
    fn run_sync(&self, args: &[String]) -> VirtualExecutableSyncResult;

    /// Prepare an asynchronous argv. The default keeps the original argv and
    /// uses the normal command table, matching executables that only expose a
    /// synchronous probe.
    fn prepare(&self, _args: &[String], _cwd: &str) -> VirtualExecutablePreparation {
        VirtualExecutablePreparation::Run {
            argv: vec![],
            missing_executable: None,
        }
    }
}

/// Outcome of virtual executable preparation. `Run::argv` empty means the
/// original argv is retained; `missing_executable` is the oracle's diagnostic
/// exit used when the rewritten command is absent from the shell table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VirtualExecutablePreparation {
    Exit(ProcessOutput),
    Run {
        argv: Vec<String>,
        missing_executable: Option<ProcessOutput>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VirtualExecutableSyncResult {
    Asynchronous,
    Exit(ProcessOutput),
}

fn virtual_executables() -> &'static Mutex<HashMap<String, Arc<dyn VirtualExecutable>>> {
    static VALUE: OnceLock<Mutex<HashMap<String, Arc<dyn VirtualExecutable>>>> = OnceLock::new();
    VALUE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn register_virtual_executable(program: &str, executable: Arc<dyn VirtualExecutable>) {
    virtual_executables()
        .lock()
        .expect("virtual executable registry poisoned")
        .insert(program.into(), executable);
}

fn virtual_executable(program: &str) -> Option<Arc<dyn VirtualExecutable>> {
    virtual_executables()
        .lock()
        .expect("virtual executable registry poisoned")
        .get(program)
        .cloned()
}

fn standard_programs() -> &'static Mutex<std::collections::BTreeSet<String>> {
    static VALUE: OnceLock<Mutex<std::collections::BTreeSet<String>>> = OnceLock::new();
    VALUE.get_or_init(|| {
        Mutex::new(
            [
                "bash", "sh", "cat", "echo", "true", "false", "ls", "mkdir", "mv", "rm", "sleep",
                "touch",
            ]
            .into_iter()
            .map(str::to_owned)
            .collect(),
        )
    })
}

pub fn register_standard_program(program: &str) {
    standard_programs()
        .lock()
        .expect("standard program registry poisoned")
        .insert(program.into());
}

pub fn is_standard_program(program: &str) -> bool {
    standard_programs()
        .lock()
        .expect("standard program registry poisoned")
        .contains(program)
}

#[derive(Debug)]
struct ProcessEntry {
    signal: Option<String>,
}

fn process_table() -> &'static Mutex<HashMap<u32, ProcessEntry>> {
    static VALUE: OnceLock<Mutex<HashMap<u32, ProcessEntry>>> = OnceLock::new();
    VALUE.get_or_init(|| Mutex::new(HashMap::new()))
}

static NEXT_PID: AtomicU32 = AtomicU32::new(2);

fn register_process() -> u32 {
    let pid = NEXT_PID.fetch_add(1, Ordering::Relaxed);
    process_table()
        .lock()
        .expect("process table poisoned")
        .insert(pid, ProcessEntry { signal: None });
    pid
}

fn release_process(pid: u32) {
    process_table()
        .lock()
        .expect("process table poisoned")
        .remove(&pid);
}

pub fn process_alive(pid: u32) -> bool {
    process_table()
        .lock()
        .expect("process table poisoned")
        .contains_key(&pid)
}

/// Deliver a signal to a registered worker process. Every signal terminates in
/// the oracle; `SIGKILL` is immediate destruction and every other signal is an
/// interruption, but both report through the same `signalCode` surface.
pub fn signal_process(pid: u32, signal: &str) -> bool {
    let mut table = process_table().lock().expect("process table poisoned");
    let Some(entry) = table.get_mut(&pid) else {
        return false;
    };
    entry.signal = Some(signal.into());
    true
}

fn recorded_signal(pid: u32) -> Option<String> {
    process_table()
        .lock()
        .expect("process table poisoned")
        .get(&pid)
        .and_then(|entry| entry.signal.clone())
}

/// One running command, wearing the parts of `ChildProcess` consumers read.
pub struct WorkerChildProcess {
    pub pid: u32,
    pub stdin: Option<Arc<WorkerWritable>>,
    pub stdout: Option<Arc<WorkerReadable>>,
    pub stderr: Option<Arc<WorkerReadable>>,
    events: EventEmitter,
    exit_code: Mutex<Option<i32>>,
    signal_code: Mutex<Option<String>>,
}

impl WorkerChildProcess {
    fn new(pid: u32, stdio: &[StdioSetting]) -> Arc<Self> {
        Arc::new(Self {
            pid,
            stdin: (stdio[0] == StdioSetting::Pipe).then(|| Arc::new(WorkerWritable::new())),
            stdout: (stdio[1] == StdioSetting::Pipe).then(|| Arc::new(WorkerReadable::new())),
            stderr: (stdio[2] == StdioSetting::Pipe).then(|| Arc::new(WorkerReadable::new())),
            events: EventEmitter::new(),
            exit_code: Mutex::new(None),
            signal_code: Mutex::new(None),
        })
    }

    pub fn on(&self, event: &str, listener: crate::units::u052a::events::Listener) {
        self.events.on(event, listener);
    }

    pub fn exit_code(&self) -> Option<i32> {
        *self.exit_code.lock().expect("child exit state poisoned")
    }

    pub fn signal_code(&self) -> Option<String> {
        self.signal_code
            .lock()
            .expect("child signal state poisoned")
            .clone()
    }

    pub fn kill(&self, signal: &str) -> bool {
        signal_process(self.pid, signal)
    }

    fn emit_error(&self, error: &WorkerErrnoError) {
        self.events.emit(
            "error",
            &[serde_json::json!({
                "message": error.message,
                "code": error.code,
                "errno": error.errno,
                "path": error.path,
                "syscall": error.syscall,
            })],
        );
    }

    fn settle(&self, exit_code: i32) {
        let signal = recorded_signal(self.pid);
        release_process(self.pid);
        *self.exit_code.lock().expect("child exit state poisoned") = if signal.is_none() {
            Some(exit_code)
        } else {
            None
        };
        *self
            .signal_code
            .lock()
            .expect("child signal state poisoned") = signal.clone();
        if let Some(stdout) = &self.stdout {
            stdout.finish();
        }
        if let Some(stderr) = &self.stderr {
            stderr.finish();
        }
        let code = self
            .exit_code
            .lock()
            .expect("child exit state poisoned")
            .map_or(Value::Null, |code| Value::from(code));
        let signal_value = signal.map_or(Value::Null, Value::from);
        self.events
            .emit("exit", &[code.clone(), signal_value.clone()]);
        self.events.emit("close", &[code, signal_value]);
    }
}

fn emit_stream(child: &WorkerChildProcess, stdout: bool, bytes: &[u8], inherit: bool) {
    if bytes.is_empty() {
        return;
    }
    let pipe = if stdout { &child.stdout } else { &child.stderr };
    if let Some(pipe) = pipe {
        pipe.push(bytes);
    } else if inherit {
        let text = String::from_utf8_lossy(bytes);
        let text = text.strip_suffix('\n').unwrap_or(&text);
        if stdout {
            println!("{text}");
        } else {
            eprintln!("{text}");
        }
    }
}

/// Run one command in the worker. The handle returns immediately and command
/// startup happens on a background thread, matching the oracle's microtask
/// ordering closely enough for callers to attach listeners and write stdin.
pub fn spawn(
    program: &str,
    args: &[String],
    options: WorkerSpawnOptions,
) -> Result<Arc<WorkerChildProcess>, WorkerErrnoError> {
    if program.is_empty() {
        return Err(invalid_file_argument(program));
    }
    let argv: Vec<String> = std::iter::once(program.to_owned())
        .chain(args.iter().cloned())
        .collect();
    let stdio = stdio_of(options.stdio.as_deref());
    let pid = register_process();
    let child = WorkerChildProcess::new(pid, &stdio);
    let thread_child = child.clone();
    let program = program.to_owned();
    thread::spawn(move || {
        // The oracle starts on a microtask so listeners and immediate stdin
        // writes never race process startup. Native Rust has no ambient
        // microtask queue; yielding and a one-millisecond startup fence are
        // the narrow host projection of that ordering.
        thread::yield_now();
        thread::sleep(std::time::Duration::from_millis(1));
        let cwd = options.cwd.clone().unwrap_or_else(|| "/dsh".into());
        let executable = virtual_executable(&argv[0]);
        let mut command_argv = argv.clone();
        let mut missing_executable: Option<ProcessOutput> = None;
        if let Some(executable) = executable.as_ref() {
            match executable.prepare(&argv[1..], &cwd) {
                VirtualExecutablePreparation::Exit(output) => {
                    emit_stream(
                        &thread_child,
                        true,
                        &output.stdout,
                        stdio[1] == StdioSetting::Inherit,
                    );
                    emit_stream(
                        &thread_child,
                        false,
                        &output.stderr,
                        stdio[2] == StdioSetting::Inherit,
                    );
                    thread_child.settle(output.exit_code);
                    return;
                }
                VirtualExecutablePreparation::Run {
                    argv: prepared,
                    missing_executable: missing,
                } => {
                    if !prepared.is_empty() {
                        command_argv = prepared;
                    }
                    missing_executable = missing;
                }
            }
        }
        let command = command_argv[0].clone();
        let script = shell_script_of(&command_argv);
        let known = script.is_some() || is_standard_program(&command);
        if !known {
            if let Some(output) = missing_executable {
                emit_stream(
                    &thread_child,
                    true,
                    &output.stdout,
                    stdio[1] == StdioSetting::Inherit,
                );
                emit_stream(
                    &thread_child,
                    false,
                    &output.stderr,
                    stdio[2] == StdioSetting::Inherit,
                );
                thread_child.settle(output.exit_code);
            } else {
                release_process(pid);
                thread_child.emit_error(&spawn_enoent(&program));
            }
            return;
        }
        let argv = command_argv;
        let Some(executor) = active_executor() else {
            release_process(pid);
            thread_child.emit_error(&WorkerErrnoError {
                message: format!(
                    "{MODULE}.spawn cannot run {command}: no worker shell executor is registered"
                ),
                code: Some("ENOENT".into()),
                errno: Some(-2),
                path: Some(command.clone()),
                syscall: Some(format!("spawn {command}")),
            });
            return;
        };
        if recorded_signal(pid).is_some() {
            thread_child.settle(0);
            return;
        }
        let stdin_pipe = thread_child.stdin.clone();
        let execution = CommandExecution {
            argv,
            script,
            cwd,
            env: environment_of(options.env.as_ref()),
            stdin: stdin_pipe
                .as_ref()
                .map_or_else(Vec::new, |stdin| stdin.contents()),
            stdin_pipe,
        };
        match executor.execute(execution) {
            Ok(output) => {
                emit_stream(
                    &thread_child,
                    true,
                    &output.stdout,
                    stdio[1] == StdioSetting::Inherit,
                );
                emit_stream(
                    &thread_child,
                    false,
                    &output.stderr,
                    stdio[2] == StdioSetting::Inherit,
                );
                thread_child.settle(output.exit_code);
            }
            Err(error) => {
                release_process(pid);
                thread_child.emit_error(&error);
            }
        }
    });
    Ok(child)
}

/// The result shape `spawnSync` returns, holding only members consumers read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkerSpawnSyncResult {
    pub pid: i32,
    pub status: Option<i32>,
    pub signal: Option<String>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub output: Vec<Option<Vec<u8>>>,
    pub error: Option<WorkerErrnoError>,
}

fn sync_failure(error: WorkerErrnoError) -> WorkerSpawnSyncResult {
    WorkerSpawnSyncResult {
        pid: -1,
        status: None,
        signal: None,
        stdout: vec![],
        stderr: vec![],
        output: vec![None, Some(vec![]), Some(vec![])],
        error: Some(error),
    }
}

/// Report that a command cannot run synchronously. Missing programs retain
/// Node's `ENOENT` shape; known worker programs report the asynchronous-only
/// restriction without throwing at the probe.
pub fn spawn_sync(program: &str, args: &[String]) -> WorkerSpawnSyncResult {
    if let Some(executable) = virtual_executable(program) {
        match executable.run_sync(args) {
            VirtualExecutableSyncResult::Exit(output) => {
                return WorkerSpawnSyncResult {
                    pid: -1,
                    status: Some(output.exit_code),
                    signal: None,
                    stdout: output.stdout.clone(),
                    stderr: output.stderr.clone(),
                    output: vec![None, Some(output.stdout), Some(output.stderr)],
                    error: None,
                };
            }
            VirtualExecutableSyncResult::Asynchronous => {
                return sync_failure(WorkerErrnoError {
                    message: format!(
                        "{MODULE}.spawnSync cannot run {program} in the worker host: commands run asynchronously"
                    ),
                    code: None,
                    errno: None,
                    path: None,
                    syscall: None,
                });
            }
        }
    }
    if is_standard_program(program) {
        return sync_failure(WorkerErrnoError {
            message: format!(
                "{MODULE}.spawnSync cannot run {program} in the worker host: commands run asynchronously"
            ),
            code: None,
            errno: None,
            path: None,
            syscall: None,
        });
    }
    sync_failure(spawn_enoent(program))
}

pub type ExecCallback = Arc<dyn Fn(Option<WorkerErrnoError>, String, String) + Send + Sync>;

/// Rust representation of Node's optional exec argument ladder. JavaScript can
/// place the callback in the options position; callers using the typed native
/// API normally pass [`WorkerSpawnOptions`] plus callback directly.
pub enum ExecOptionsArg {
    Options(WorkerSpawnOptions),
    Callback(ExecCallback),
    Missing,
}

/// Split optional options/callback exactly as the oracle's `execArguments`.
pub fn exec_arguments(
    options: ExecOptionsArg,
    callback: Option<ExecCallback>,
) -> (WorkerSpawnOptions, Option<ExecCallback>) {
    match options {
        ExecOptionsArg::Options(options) => (options, callback),
        ExecOptionsArg::Callback(callback) => (WorkerSpawnOptions::default(), Some(callback)),
        ExecOptionsArg::Missing => (WorkerSpawnOptions::default(), callback),
    }
}

/// Run a command line and report collected output through `callback`.
pub fn exec(
    command: &str,
    options: WorkerSpawnOptions,
    callback: Option<ExecCallback>,
) -> Result<Arc<WorkerChildProcess>, WorkerErrnoError> {
    execute(
        &["bash".to_owned(), "-c".to_owned(), command.to_owned()],
        options,
        callback,
    )
}

/// Run one explicit argv and report collected output through `callback`.
pub fn exec_file(
    program: &str,
    args: &[String],
    options: WorkerSpawnOptions,
    callback: Option<ExecCallback>,
) -> Result<Arc<WorkerChildProcess>, WorkerErrnoError> {
    let argv: Vec<String> = std::iter::once(program.to_owned())
        .chain(args.iter().cloned())
        .collect();
    execute(&argv, options, callback)
}

fn execute(
    argv: &[String],
    mut options: WorkerSpawnOptions,
    callback: Option<ExecCallback>,
) -> Result<Arc<WorkerChildProcess>, WorkerErrnoError> {
    options.stdio = Some(stdio_single(StdioSetting::Pipe));
    let child = spawn(&argv[0], &argv[1..], options)?;
    if let Some(callback) = callback {
        let error_child = child.clone();
        let error_callback = callback.clone();
        child.on(
            "error",
            Arc::new(move |args| {
                let error = args.first().map(|value| WorkerErrnoError {
                    message: value
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("worker child process failed")
                        .to_owned(),
                    code: value.get("code").and_then(Value::as_str).map(str::to_owned),
                    errno: value
                        .get("errno")
                        .and_then(Value::as_i64)
                        .map(|errno| errno as i32),
                    path: value.get("path").and_then(Value::as_str).map(str::to_owned),
                    syscall: value
                        .get("syscall")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                });
                let stdout = error_child
                    .stdout
                    .as_ref()
                    .map_or_else(Vec::new, |pipe| pipe.contents());
                let stderr = error_child
                    .stderr
                    .as_ref()
                    .map_or_else(Vec::new, |pipe| pipe.contents());
                error_callback(
                    error,
                    String::from_utf8_lossy(&stdout).into_owned(),
                    String::from_utf8_lossy(&stderr).into_owned(),
                );
            }),
        );
        let callback_child = child.clone();
        let argv_text = argv.join(" ");
        child.on(
            "close",
            Arc::new(move |args| {
                let status = args.first().and_then(Value::as_i64).unwrap_or(1) as i32;
                let error = (status != 0).then(|| WorkerErrnoError {
                    message: format!("Command failed: {argv_text}"),
                    code: None,
                    errno: None,
                    path: None,
                    syscall: None,
                });
                let stdout = callback_child
                    .stdout
                    .as_ref()
                    .map_or_else(Vec::new, |pipe| pipe.contents());
                let stderr = callback_child
                    .stderr
                    .as_ref()
                    .map_or_else(Vec::new, |pipe| pipe.contents());
                callback(
                    error,
                    String::from_utf8_lossy(&stdout).into_owned(),
                    String::from_utf8_lossy(&stderr).into_owned(),
                );
            }),
        );
    }
    Ok(child)
}

pub fn not_implemented(member: &str) -> String {
    format!("web-preview: {MODULE}.{member} is not available in the worker host")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stdio_environment_and_script_normalization_match_oracle() {
        assert_eq!(
            stdio_of(None),
            vec![StdioSetting::Pipe, StdioSetting::Pipe, StdioSetting::Pipe]
        );
        assert_eq!(
            stdio_of(Some(&[StdioSetting::Ignore])),
            vec![StdioSetting::Ignore, StdioSetting::Pipe, StdioSetting::Pipe]
        );
        let env = HashMap::from([
            ("A".to_owned(), Some("1".to_owned())),
            ("B".to_owned(), None),
        ]);
        assert_eq!(environment_of(Some(&env)).len(), 1);
        assert_eq!(environment_of(Some(&env))["A"], "1");
        assert_eq!(
            shell_script_of(&["bash".into(), "-c".into(), "echo x".into()]),
            Some("echo x".into())
        );
        assert_eq!(
            shell_script_of(&["sh".into(), "-c".into()]),
            Some("".into())
        );
        assert_eq!(shell_script_of(&["bash".into(), "echo x".into()]), None);
    }

    #[test]
    fn missing_program_error_is_node_shaped() {
        let error = spawn_enoent("nowhere-binary");
        assert_eq!(error.message, "spawn nowhere-binary ENOENT");
        assert_eq!(error.code.as_deref(), Some("ENOENT"));
        assert_eq!(error.errno, Some(-2));
        assert_eq!(error.path.as_deref(), Some("nowhere-binary"));
        assert_eq!(error.syscall.as_deref(), Some("spawn nowhere-binary"));
        let result = spawn_sync("nowhere-binary", &[]);
        assert_eq!(
            result
                .error
                .as_ref()
                .and_then(|error| error.code.as_deref()),
            Some("ENOENT")
        );
    }

    struct EchoExecutor;
    impl CommandExecutor for EchoExecutor {
        fn execute(&self, execution: CommandExecution) -> Result<ProcessOutput, WorkerErrnoError> {
            assert_eq!(execution.script.as_deref(), Some("echo hi"));
            Ok(ProcessOutput {
                stdout: b"hi\n".to_vec(),
                stderr: vec![],
                exit_code: 0,
            })
        }
    }

    #[test]
    fn spawn_uses_registered_shell_facade() {
        register_command_executor(Arc::new(EchoExecutor));
        let child = spawn(
            "bash",
            &["-c".into(), "echo hi".into()],
            WorkerSpawnOptions::default(),
        )
        .expect("spawn");
        let (sender, receiver) = std::sync::mpsc::channel();
        child.on(
            "close",
            Arc::new(move |args| {
                sender
                    .send(args.first().cloned().unwrap_or(Value::Null))
                    .unwrap();
            }),
        );
        let status = receiver
            .recv_timeout(std::time::Duration::from_secs(2))
            .expect("close event");
        assert_eq!(status, Value::from(0));
        assert_eq!(child.exit_code(), Some(0));
    }

    #[test]
    fn exec_callback_collects_stdout_stderr_and_success_error_shape() {
        register_command_executor(Arc::new(EchoExecutor));
        let (sender, receiver) = std::sync::mpsc::channel();
        let callback: ExecCallback = Arc::new(move |error, stdout, stderr| {
            sender.send((error, stdout, stderr)).unwrap();
        });
        let child = exec("echo hi", WorkerSpawnOptions::default(), Some(callback)).unwrap();
        child.stdin.as_ref().expect("stdin pipe").write("input");
        let (error, stdout, stderr) = receiver
            .recv_timeout(std::time::Duration::from_secs(2))
            .expect("exec callback");
        assert!(error.is_none());
        assert_eq!(stdout, "hi\n");
        assert_eq!(stderr, "");
    }
}
