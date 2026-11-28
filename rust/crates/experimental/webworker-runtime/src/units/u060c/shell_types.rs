//! Types of the in-worker shell, ported from
//! `packages/experimental/webworker-runtime/src/shell/types.ts`.
//!
//! A browser worker has no processes, so a "program" is a function over the
//! VFS and the state below is the whole machine. The Rust port executes
//! synchronously: the oracle's asynchrony exists only because a browser worker
//! cannot block on messages, while every program still runs to completion
//! before the next one starts. Sequential synchronous execution is the same
//! observable machine.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

/// One directory entry, as the listing, glob, and walk programs read it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellDirent {
    pub name: String,
    pub directory: bool,
}

/// What a program can learn about one path.
#[derive(Debug, Clone, PartialEq)]
pub struct ShellStats {
    pub directory: bool,
    pub size: u64,
    pub mtime_ms: f64,
}

/// A filesystem failure with a Node-style `code`, as `describeFailure` reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellFsError {
    pub code: String,
    pub syscall: String,
    pub path: String,
    pub message: String,
}

impl std::fmt::Display for ShellFsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for ShellFsError {}

pub type ShellFsResult<T> = Result<T, ShellFsError>;

/// The filesystem a shell run acts on.
pub trait ShellFileSystem {
    /// Stat one absolute VFS path; `None` when nothing is there.
    fn stat(&self, path: &str) -> Option<ShellStats>;
    /// List one directory, entries sorted by name.
    fn list(&self, path: &str) -> ShellFsResult<Vec<ShellDirent>>;
    /// Read one file as UTF-8 text.
    fn read_text(&self, path: &str) -> ShellFsResult<String>;
    /// Write text to one file; `append` keeps the existing contents.
    fn write_text(&self, path: &str, text: &str, append: bool) -> ShellFsResult<()>;
    /// Create one directory; `recursive` creates missing parents and tolerates
    /// an existing directory.
    fn mkdir(&self, path: &str, recursive: bool) -> ShellFsResult<()>;
    /// Remove one path; `recursive` takes a whole subtree, `force` tolerates absence.
    fn remove(&self, path: &str, recursive: bool, force: bool) -> ShellFsResult<()>;
    /// Move one file or subtree.
    fn rename(&self, from: &str, to: &str) -> ShellFsResult<()>;
}

/// Cancellation face mirroring the oracle's `AbortSignal`: the interpreter
/// checks it between commands.
pub trait ShellSignal {
    fn aborted(&self) -> bool;
    /// Text of the abort reason, when one was supplied.
    fn reason(&self) -> Option<String> {
        None
    }
}

/// Mutable state of one shell instance. A subshell copies it; a group and the
/// top level share it, which is what makes `cd` visible to later commands of
/// the same line and invisible outside `( … )`.
#[derive(Debug, Clone)]
pub struct ShellState {
    /// Absolute working directory every relative path resolves against.
    pub cwd: String,
    /// Exported variables — the environment a program reads.
    pub environment: BTreeMap<String, String>,
    /// Shell variables that were assigned but never exported.
    pub variables: BTreeMap<String, String>,
    /// Exit status of the last completed command, read back as `$?`.
    pub last_status: i32,
    /// Set by `exit`; the interpreter stops the line and reports this status.
    pub exit_requested: Option<i32>,
}

impl ShellState {
    pub fn new(cwd: impl Into<String>, environment: BTreeMap<String, String>) -> Self {
        Self {
            cwd: cwd.into(),
            environment,
            variables: BTreeMap::new(),
            last_status: 0,
            exit_requested: None,
        }
    }
}

/// One output sink. Output is collected as text rather than streamed: a
/// pipeline is a string handed along, and nothing observes a partially written
/// stream. Redirections hand sinks around as values, exactly like the oracle.
#[derive(Clone)]
pub enum Sink {
    /// Accumulates text into a shared buffer.
    Buffer(Rc<RefCell<String>>),
    /// A buffer that also reports each write to the run's output callback.
    Reporting {
        buffer: Rc<RefCell<String>>,
        stream: &'static str,
        report: Rc<dyn Fn(&'static str, &str)>,
    },
    /// Appends each write to one file at write time. Synchronous execution
    /// preserves the oracle's chained-write ordering exactly.
    File {
        fs: Rc<dyn ShellFileSystem>,
        path: String,
    },
    /// Writes to `/dev/null` (used for substitution stderr).
    Null,
}

impl Sink {
    pub fn write(&self, text: &str) {
        match self {
            Sink::Buffer(buffer) => buffer.borrow_mut().push_str(text),
            Sink::Reporting {
                buffer,
                stream,
                report,
            } => {
                buffer.borrow_mut().push_str(text);
                report(stream, text);
            }
            Sink::File { fs, path } => {
                // A write failure inside a sink cannot propagate through the
                // oracle's fire-and-forget promise chain either; the oracle's
                // sink drops errors the same way.
                let _write_failed_in_sink = fs.write_text(path, text, true);
            }
            Sink::Null => {}
        }
    }

    /// The accumulated text of a buffer sink.
    pub fn text(&self) -> Option<String> {
        match self {
            Sink::Buffer(buffer) => Some(buffer.borrow().clone()),
            Sink::Reporting { buffer, .. } => Some(buffer.borrow().clone()),
            _ => None,
        }
    }
}

/// A plain buffer sink.
pub fn buffer_sink() -> Sink {
    Sink::Buffer(Rc::new(RefCell::new(String::new())))
}

/// The byte face of one running program.
#[derive(Clone)]
pub struct ShellIo {
    /// Everything on standard input, already complete.
    pub stdin: String,
    /// Standard output sink.
    pub out: Sink,
    /// Standard error sink.
    pub err: Sink,
}

impl ShellIo {
    pub fn out(&self, text: &str) {
        self.out.write(text);
    }
    pub fn err(&self, text: &str) {
        self.err.write(text);
    }
}

/// A defect inside a program itself: the interpreter turns it into status 1
/// plus a diagnostic naming the program.
#[derive(Debug)]
pub struct ProgramDefect(pub String);

impl std::fmt::Display for ProgramDefect {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for ProgramDefect {}

/// One executable of the command table.
///
/// A program reports its exit status like a POSIX process: 0 for success, and
/// a nonzero status it also explains on stderr. `Err` is reserved for a defect
/// in the program itself.
pub type ShellProgram = Rc<
    dyn Fn(
        &[String],
        &ShellIo,
        &mut ShellState,
        &Rc<dyn ShellFileSystem>,
    ) -> Result<i32, ProgramDefect>,
>;

/// Outcome of one interpreted command line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellRunOutcome {
    /// Exit status of the last command the line ran.
    pub exit_code: i32,
    /// Everything written to standard output.
    pub stdout: String,
    /// Everything written to standard error.
    pub stderr: String,
}
