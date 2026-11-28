//! Shell process support owned by this unit: filesystem face, virtual executables,
//! `xdg-open`, the command-table shell, and the AST type boundary.

use std::collections::HashMap;
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, OnceLock, RwLock};

use dsh_prelude::async_trait;
use serde::{Deserialize, Serialize};

use crate::units::u052a::posix_path;

use super::error::NodeError;
use super::storage::ActiveVfs;

/// Argument segment shape exactly following `@yarnpkg/parsers`' shell grammar.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum ArgumentSegment {
    #[serde(rename = "text")]
    Text { text: String },
    #[serde(rename = "glob")]
    Glob { pattern: String },
    #[serde(rename = "shell")]
    Shell { shell: ShellLine, quoted: bool },
    #[serde(rename = "variable")]
    Variable {
        name: String,
        #[serde(rename = "defaultValue", skip_serializing_if = "Option::is_none")]
        default_value: Option<Vec<ValueArgument>>,
        #[serde(rename = "alternativeValue", skip_serializing_if = "Option::is_none")]
        alternative_value: Option<Vec<ValueArgument>>,
        quoted: bool,
    },
    #[serde(rename = "arithmetic")]
    Arithmetic { arithmetic: ArithmeticExpression },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum ArithmeticPrimary {
    #[serde(rename = "number")]
    Number { value: f64 },
    #[serde(rename = "variable")]
    Variable { name: String },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum ArithmeticExpression {
    #[serde(rename = "number")]
    Number { value: f64 },
    #[serde(rename = "variable")]
    Variable { name: String },
    #[serde(rename = "multiplication")]
    Multiplication {
        left: Box<ArithmeticExpression>,
        right: Box<ArithmeticExpression>,
    },
    #[serde(rename = "division")]
    Division {
        left: Box<ArithmeticExpression>,
        right: Box<ArithmeticExpression>,
    },
    #[serde(rename = "addition")]
    Addition {
        left: Box<ArithmeticExpression>,
        right: Box<ArithmeticExpression>,
    },
    #[serde(rename = "subtraction")]
    Subtraction {
        left: Box<ArithmeticExpression>,
        right: Box<ArithmeticExpression>,
    },
}

/// An argument that becomes argv fields.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename = "argument")]
pub struct ValueArgument {
    pub segments: Vec<ArgumentSegment>,
}

/// An argument that rewires a descriptor instead of becoming argv.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename = "redirection")]
pub struct RedirectArgument {
    pub subtype: RedirectSubtype,
    pub fd: Option<u32>,
    pub args: Vec<ValueArgument>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RedirectSubtype {
    #[serde(rename = ">")]
    Output,
    #[serde(rename = "<")]
    Input,
    #[serde(rename = ">&")]
    OutputDescriptor,
    #[serde(rename = "<&")]
    InputDescriptor,
    #[serde(rename = ">>")]
    Append,
    #[serde(rename = "<<<")]
    HereString,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Argument {
    Redirect(RedirectArgument),
    Value(ValueArgument),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EnvSegment {
    pub name: String,
    pub args: Vec<ValueArgument>,
}

/// One command node before its pipeline link.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum CommandNode {
    #[serde(rename = "command")]
    Command {
        args: Vec<Argument>,
        envs: Vec<EnvSegment>,
    },
    #[serde(rename = "subshell")]
    Subshell {
        subshell: ShellLine,
        args: Vec<RedirectArgument>,
    },
    #[serde(rename = "group")]
    Group {
        group: ShellLine,
        args: Vec<RedirectArgument>,
    },
    #[serde(rename = "envs")]
    Envs { envs: Vec<EnvSegment> },
}

/// `CommandChain`: one command node plus its optional pipeline link. Serde's
/// flattening preserves the oracle's object shape rather than wrapping it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CommandChain {
    #[serde(flatten)]
    pub command: CommandNode,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub then: Option<Box<CommandChainThen>>,
}

/// Public alias used by the oracle: one command node is the chain form.
pub type Command = CommandChain;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CommandChainThen {
    #[serde(rename = "type")]
    pub kind: PipeOperator,
    pub chain: Box<CommandChain>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PipeOperator {
    #[serde(rename = "|")]
    Pipe,
    #[serde(rename = "|&")]
    PipeWithStderr,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CommandLine {
    pub chain: CommandChain,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub then: Option<Box<CommandLineThen>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CommandLineThen {
    #[serde(rename = "type")]
    pub kind: ChainOperator,
    pub line: Box<CommandLine>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChainOperator {
    #[serde(rename = "&&")]
    And,
    #[serde(rename = "||")]
    Or,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShellCommandLine {
    #[serde(rename = "type")]
    pub kind: ShellLineOperator,
    pub command: CommandLine,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ShellLineOperator {
    #[serde(rename = ";")]
    Sequential,
    #[serde(rename = "&")]
    Background,
}

pub type ShellLine = Vec<ShellCommandLine>;

/// Mutable state of one shell instance.
#[derive(Debug, Clone)]
pub struct ShellState {
    pub cwd: String,
    pub environment: HashMap<String, String>,
    pub variables: HashMap<String, String>,
    pub last_status: i32,
    pub exit_requested: Option<i32>,
    /// Native cancellation token supplied by the caller. The shell interpreter
    /// owns actual cancellation; `None` exactly represents an absent AbortSignal.
    pub cancellation_requested: Option<Arc<std::sync::atomic::AtomicBool>>,
}

impl Default for ShellState {
    fn default() -> Self {
        Self {
            cwd: super::layout::DSH_ROOT.into(),
            environment: HashMap::new(),
            variables: HashMap::new(),
            last_status: 0,
            exit_requested: None,
            cancellation_requested: None,
        }
    }
}

/// Text byte face of one running program. Output is collected exactly as the
/// oracle's pipeline model does: complete strings, never partially observed streams.
#[derive(Debug, Default)]
pub struct ShellIo {
    pub stdin: String,
    pub stdout: String,
    pub stderr: String,
}

impl ShellIo {
    pub fn new(stdin: impl Into<String>) -> Self {
        Self {
            stdin: stdin.into(),
            stdout: String::new(),
            stderr: String::new(),
        }
    }
    pub fn out(&mut self, text: &str) {
        self.stdout.push_str(text);
    }
    pub fn err(&mut self, text: &str) {
        self.stderr.push_str(text);
    }
}

/// One directory entry as listing, glob, and walk programs read it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellDirent {
    pub name: String,
    pub directory: bool,
}

/// What a program can learn about one path.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShellStats {
    pub directory: bool,
    pub size: u64,
    pub mtime_ms: f64,
}

/// Shell filesystem errors retain the Node `code` utilities branch on.
pub type ShellFsResult<T> = Result<T, NodeError>;

/// The asynchronous filesystem a shell run acts on.
#[async_trait]
pub trait ShellFileSystem: Send + Sync {
    async fn stat(&self, path: &str) -> ShellFsResult<Option<ShellStats>>;
    async fn list(&self, path: &str) -> ShellFsResult<Vec<ShellDirent>>;
    async fn read_text(&self, path: &str) -> ShellFsResult<String>;
    async fn write_text(&self, path: &str, text: &str, append: bool) -> ShellFsResult<()>;
    async fn mkdir(&self, path: &str, recursive: bool) -> ShellFsResult<()>;
    async fn remove(&self, path: &str, recursive: bool, force: bool) -> ShellFsResult<()>;
    async fn rename(&self, from: &str, to: &str) -> ShellFsResult<()>;
}

fn vfs_error(error: crate::units::u052b::memory_vfs::VfsError) -> NodeError {
    NodeError::new(error.message).with_code(error.code)
}

/// Shell filesystem adapter over the mounted memory VFS.
pub struct MemoryShellFileSystem {
    vfs: ActiveVfs,
}

impl MemoryShellFileSystem {
    pub fn new(vfs: ActiveVfs) -> Self {
        Self { vfs }
    }
}

#[async_trait]
impl ShellFileSystem for MemoryShellFileSystem {
    async fn stat(&self, path: &str) -> ShellFsResult<Option<ShellStats>> {
        let vfs = self.vfs.read().expect("memory vfs poisoned");
        match vfs.stat(path) {
            Ok(stats) => Ok(Some(ShellStats {
                directory: stats.directory,
                size: stats.size,
                mtime_ms: stats.mtime_ms,
            })),
            Err(error) if error.code == "ENOENT" => Ok(None),
            Err(error) => Err(vfs_error(error)),
        }
    }

    async fn list(&self, path: &str) -> ShellFsResult<Vec<ShellDirent>> {
        let vfs = self.vfs.read().expect("memory vfs poisoned");
        vfs.readdir_dirents(path)
            .map(|entries| {
                entries
                    .into_iter()
                    .map(|entry| ShellDirent {
                        name: entry.name,
                        directory: entry.directory,
                    })
                    .collect()
            })
            .map_err(vfs_error)
    }

    async fn read_text(&self, path: &str) -> ShellFsResult<String> {
        let vfs = self.vfs.read().expect("memory vfs poisoned");
        vfs.read_to_string(path).map_err(vfs_error)
    }

    async fn write_text(&self, path: &str, text: &str, append: bool) -> ShellFsResult<()> {
        let mut vfs = self.vfs.write().expect("memory vfs poisoned");
        if append {
            vfs.append_file(path, text.as_bytes()).map_err(vfs_error)
        } else {
            vfs.write_text(path, text).map_err(vfs_error)
        }
    }

    async fn mkdir(&self, path: &str, recursive: bool) -> ShellFsResult<()> {
        let mut vfs = self.vfs.write().expect("memory vfs poisoned");
        vfs.mkdir(path, recursive, None).map_err(vfs_error)
    }

    async fn remove(&self, path: &str, recursive: bool, force: bool) -> ShellFsResult<()> {
        let mut vfs = self.vfs.write().expect("memory vfs poisoned");
        vfs.rm(path, recursive, force).map_err(vfs_error)
    }

    async fn rename(&self, from: &str, to: &str) -> ShellFsResult<()> {
        let mut vfs = self.vfs.write().expect("memory vfs poisoned");
        vfs.rename(from, to).map_err(vfs_error)
    }
}

/// Completed virtual executable invocation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VirtualExecutableExit {
    pub kind: &'static str,
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
}

impl VirtualExecutableExit {
    pub fn exit(exit_code: i32, stdout: impl Into<String>, stderr: impl Into<String>) -> Self {
        Self {
            kind: "exit",
            exit_code,
            stdout: stdout.into(),
            stderr: stderr.into(),
        }
    }
}

/// Invocation delegated to the normal worker command runner after preparation.
pub struct VirtualExecutableDelegate {
    pub kind: &'static str,
    pub argv: Vec<String>,
    pub filesystem: Arc<dyn ShellFileSystem>,
    pub missing_executable: VirtualExecutableExit,
}

/// Result of preparing an asynchronous virtual executable invocation.
pub enum VirtualExecutablePreparation {
    Exit(VirtualExecutableExit),
    Delegate(VirtualExecutableDelegate),
}

/// Result available to the synchronous child-process face.
pub enum VirtualExecutableSyncResult {
    Exit(VirtualExecutableExit),
    Asynchronous,
}

pub type VirtualExecutableFuture<'a> =
    Pin<Box<dyn Future<Output = ShellFsResult<VirtualExecutablePreparation>> + Send + 'a>>;

/// One executable implemented by the worker instead of an operating-system binary.
pub trait VirtualExecutable: Send + Sync {
    fn name(&self) -> &'static str;
    fn prepare<'a>(
        &'a self,
        args: &'a [String],
        cwd: &'a str,
        filesystem: Arc<dyn ShellFileSystem>,
    ) -> VirtualExecutableFuture<'a>;
    fn run_sync(&self, args: &[String]) -> VirtualExecutableSyncResult;
}

/// Page-side display of one text file.
pub type TextViewer = Arc<dyn Fn(String, String) + Send + Sync>;

static TEXT_VIEWER: OnceLock<RwLock<Option<TextViewer>>> = OnceLock::new();

fn viewer_slot() -> &'static RwLock<Option<TextViewer>> {
    TEXT_VIEWER.get_or_init(|| RwLock::new(None))
}

/// Install the page viewer `xdg-open` reports to.
pub fn set_text_viewer(next: TextViewer) {
    *viewer_slot().write().expect("text viewer slot poisoned") = Some(next);
}

#[cfg(test)]
fn clear_text_viewer() {
    *viewer_slot().write().expect("text viewer slot poisoned") = None;
}

fn xdg_exit(exit_code: i32, stderr: impl Into<String>) -> VirtualExecutablePreparation {
    VirtualExecutablePreparation::Exit(VirtualExecutableExit::exit(exit_code, "", stderr))
}

/// Virtual executable replacing the desktop opener with the page's text viewer.
pub struct XdgOpenExecutable;

impl VirtualExecutable for XdgOpenExecutable {
    fn name(&self) -> &'static str {
        "xdg-open"
    }

    fn prepare<'a>(
        &'a self,
        args: &'a [String],
        cwd: &'a str,
        filesystem: Arc<dyn ShellFileSystem>,
    ) -> VirtualExecutableFuture<'a> {
        Box::pin(async move {
            if args.len() != 1 {
                return Ok(xdg_exit(1, "xdg-open: usage: xdg-open { file | URL }\n"));
            }
            let path = posix_path::resolve(&[cwd, &args[0]]);
            let stats = filesystem.stat(&path).await?;
            let Some(stats) = stats else {
                return Ok(xdg_exit(
                    2,
                    format!("xdg-open: file '{path}' does not exist\n"),
                ));
            };
            if stats.directory {
                return Ok(xdg_exit(
                    3,
                    format!("xdg-open: no viewer for directory '{path}'\n"),
                ));
            }
            let viewer = viewer_slot()
                .read()
                .expect("text viewer slot poisoned")
                .clone();
            let Some(viewer) = viewer else {
                return Ok(xdg_exit(3, "xdg-open: no page viewer is attached\n"));
            };
            match filesystem.read_text(&path).await {
                Ok(text) => {
                    let shown = path.clone();
                    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        viewer(shown, text)
                    }));
                    match result {
                        Ok(()) => Ok(VirtualExecutablePreparation::Exit(
                            VirtualExecutableExit::exit(0, "", ""),
                        )),
                        Err(payload) => {
                            let message = if let Some(message) = payload.downcast_ref::<&str>() {
                                (*message).to_owned()
                            } else if let Some(message) = payload.downcast_ref::<String>() {
                                message.clone()
                            } else {
                                "unknown viewer failure".to_owned()
                            };
                            Ok(xdg_exit(4, format!("xdg-open: {message}\n")))
                        }
                    }
                }
                Err(error) => Ok(xdg_exit(4, format!("xdg-open: {}\n", error.message))),
            }
        })
    }

    fn run_sync(&self, _args: &[String]) -> VirtualExecutableSyncResult {
        VirtualExecutableSyncResult::Asynchronous
    }
}

static REGISTERED_EXECUTABLES: OnceLock<RwLock<HashMap<String, Arc<dyn VirtualExecutable>>>> =
    OnceLock::new();

fn registered_executables() -> &'static RwLock<HashMap<String, Arc<dyn VirtualExecutable>>> {
    REGISTERED_EXECUTABLES.get_or_init(|| RwLock::new(HashMap::new()))
}

/// Integration hook for separately owned platform executables such as
/// `landlock-run`. The built-ins this unit owns retain precedence over a
/// colliding registration, matching the oracle's fixed table.
pub fn register_virtual_executable(executable: Arc<dyn VirtualExecutable>) {
    registered_executables()
        .write()
        .expect("virtual executable registry poisoned")
        .insert(executable.name().to_owned(), executable);
}

/// Resolve a worker platform executable by logical name. Lookup uses the path's
/// basename exactly as the oracle, independent of package-manager installation.
pub fn virtual_executable(path: &str) -> Option<Arc<dyn VirtualExecutable>> {
    let basename = posix_path::basename(path, None);
    if basename == "xdg-open" {
        return Some(Arc::new(XdgOpenExecutable));
    }
    registered_executables()
        .read()
        .expect("virtual executable registry poisoned")
        .get(&basename)
        .cloned()
}

/// One executable of the shell command table.
pub type ShellProgram = Arc<
    dyn for<'a> Fn(
            &'a [String],
            &'a mut ShellIo,
            &'a mut ShellState,
            Arc<dyn ShellFileSystem>,
        ) -> Pin<Box<dyn Future<Output = i32> + Send + 'a>>
        + Send
        + Sync,
>;

fn which_program() -> ShellProgram {
    Arc::new(|argv, io, _state, _filesystem| {
        let names = argv.to_vec();
        Box::pin(async move {
            let known = standard_program_names();
            let mut status = 0;
            for name in names.iter().skip(1) {
                if known.contains(name) {
                    io.out(&format!("{name}: shell built-in command\n"));
                } else {
                    io.err(&format!(
                        "which: no {name} in the worker host command table\n"
                    ));
                    status = 1;
                }
            }
            status
        })
    })
}

static REGISTERED_PROGRAMS: OnceLock<RwLock<HashMap<String, ShellProgram>>> = OnceLock::new();

fn registered_programs() -> &'static RwLock<HashMap<String, ShellProgram>> {
    REGISTERED_PROGRAMS.get_or_init(|| RwLock::new(HashMap::new()))
}

/// Integration hook for the separately owned builtin/file/text program tables.
/// Registrations are inserted before `which` when the standard table is built,
/// exactly as the oracle's spread order makes `which` the final fixed row.
pub fn register_shell_program(name: impl Into<String>, program: ShellProgram) {
    registered_programs()
        .write()
        .expect("shell program registry poisoned")
        .insert(name.into(), program);
}

fn standard_program_names() -> std::collections::BTreeSet<String> {
    let mut names: std::collections::BTreeSet<String> = registered_programs()
        .read()
        .expect("shell program registry poisoned")
        .keys()
        .cloned()
        .collect();
    names.insert("which".to_owned());
    names
}

/// The standard command table. Programs owned by neighboring migration units
/// enter through [`register_shell_program`]; `which` is always present.
pub fn standard_programs() -> HashMap<String, ShellProgram> {
    let mut table = registered_programs()
        .read()
        .expect("shell program registry poisoned")
        .clone();
    table.insert("which".to_owned(), which_program());
    table
}

/// Outcome of one interpreted command line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellRunOutcome {
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
}

impl fmt::Display for VirtualExecutableExit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "exit {}", self.exit_code)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;
    use crate::units::u052b::memory_vfs::MemoryVfs;
    use serde_json::json;

    #[test]
    fn shell_ast_wire_shape_is_yarnpkg_shape() {
        let value = json!({
            "type":"command",
            "args":[{"type":"argument","segments":[{"type":"text","text":"echo"}]}],
            "envs":[{"name":"A","args":[{"type":"argument","segments":[{"type":"text","text":"1"}]}]}],
            "then":{"type":"|","chain":{"type":"envs","envs":[]}}
        });
        let chain: CommandChain = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(serde_json::to_value(chain).unwrap(), value);

        let line: ShellLine = serde_json::from_value(json!([{
            "type":";",
            "command":{"chain":{"type":"command","args":[],"envs":[]}}
        }]))
        .unwrap();
        assert_eq!(line[0].kind, ShellLineOperator::Sequential);
    }

    #[test]
    fn xdg_open_reports_viewer_states() {
        let runtime = dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            clear_text_viewer();
            let mut vfs = MemoryVfs::new();
            vfs.mkdir("/dsh", true, None).unwrap();
            vfs.write_text("/dsh/a.txt", "hello").unwrap();
            let fs: Arc<dyn ShellFileSystem> =
                Arc::new(MemoryShellFileSystem::new(Arc::new(RwLock::new(vfs))));
            let executable = XdgOpenExecutable;
            let missing = executable
                .prepare(&["missing.txt".into()], "/dsh", fs.clone())
                .await
                .unwrap();
            let VirtualExecutablePreparation::Exit(missing) = missing else {
                panic!("missing file must exit")
            };
            assert_eq!(missing.exit_code, 2);
            assert_eq!(
                missing.stderr,
                "xdg-open: file '/dsh/missing.txt' does not exist\n"
            );

            let seen = Arc::new(Mutex::new(Vec::new()));
            let seen_writer = seen.clone();
            set_text_viewer(Arc::new(move |path, text| {
                seen_writer.lock().unwrap().push((path, text));
            }));
            let opened = executable
                .prepare(&["a.txt".into()], "/dsh", fs)
                .await
                .unwrap();
            let VirtualExecutablePreparation::Exit(opened) = opened else {
                panic!("existing file must exit")
            };
            assert_eq!(opened.exit_code, 0);
            assert_eq!(
                seen.lock().unwrap().as_slice(),
                &[("/dsh/a.txt".to_owned(), "hello".to_owned())]
            );

            set_text_viewer(Arc::new(|_, _| panic!("page closed")));
            let failed = executable
                .prepare(
                    &["a.txt".into()],
                    "/dsh",
                    Arc::new(MemoryShellFileSystem::new(Arc::new(RwLock::new(
                        MemoryVfs::new(),
                    )))),
                )
                .await;
            // The replacement filesystem lacks the file, so this preparation is a
            // missing-file result; viewer failure is exercised below with a fresh
            // filesystem containing it.
            assert!(failed.is_ok());
            let mut vfs = MemoryVfs::new();
            vfs.mkdir("/dsh", true, None).unwrap();
            vfs.write_text("/dsh/a.txt", "hello").unwrap();
            let failure_fs: Arc<dyn ShellFileSystem> =
                Arc::new(MemoryShellFileSystem::new(Arc::new(RwLock::new(vfs))));
            let failed = executable
                .prepare(&["a.txt".into()], "/dsh", failure_fs)
                .await
                .unwrap();
            let VirtualExecutablePreparation::Exit(failed) = failed else {
                panic!("viewer failure must exit")
            };
            assert_eq!(failed.exit_code, 4);
            assert_eq!(failed.stderr, "xdg-open: page closed\n");
            clear_text_viewer();
        });
    }
}
