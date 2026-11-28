//! The `present` tool body and its durable-delivery listener, ported from
//! `packages/deliverables/tool-present/src/index.ts`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use dsh_core::ids::ToolCallId;
use serde::{Deserialize, Serialize};

use crate::units::u022b::errors::{
    FS_NOT_FOUND, FS_NOT_REGULAR_FILE, HarnessError, PresentFailure, ToolContextUnavailableError,
    fs_error, tool_args_error,
};
use crate::units::u022b::facades::{PresentExecution, PresentFs, PresentSession};
use crate::units::u022b::types::{
    DELIVERABLES_PRESENTED_EVENT, DeliverablesPresented, FsEntryType, PresentArgs, PresentOutput,
    PresentedFile,
};

/// Default per-call delivery limit (`z.number().default(8)`).
pub const DEFAULT_MAX_FILES: u64 = 8;

fn default_max_files() -> u64 {
    DEFAULT_MAX_FILES
}

/// Per-call delivery limit, the validated plugin `Config`.
///
/// The TypeScript schema is `z.object({ maxFiles: z.number().default(8) })`;
/// the wire/config key stays camelCase.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Config {
    /// Maximum number of files in one call.
    #[serde(rename = "maxFiles", default = "default_max_files")]
    pub max_files: u64,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            max_files: DEFAULT_MAX_FILES,
        }
    }
}

impl Config {
    /// The `apply`-time validation. The TypeScript throws a plain `Error`
    /// (not a `HarnessError`) when `maxFiles` is not a positive safe integer;
    /// in Rust the safe-integer and sign requirements are enforced by `u64`
    /// deserialization, so only the positivity check remains at this point.
    pub fn validate(&self) -> Result<(), String> {
        if self.max_files < 1 {
            return Err("present requires a positive integer maxFiles".to_owned());
        }
        Ok(())
    }
}

/// One delivery captured between the tool body's return and the executor's
/// final result, mirroring the TypeScript `pending` entry
/// `{ session, turn, files }`.
struct PendingDelivery {
    session: Arc<dyn PresentSession>,
    turn: u64,
    files: Vec<PresentedFile>,
}

/// The registered `present` tool: its validated config plus the pending
/// deliveries keyed by call.
///
/// CROSS-LANE WIRING: in TypeScript the pending map is keyed by the
/// `ToolExecution` object identity and consumed by a `ctx.on('tools/result')`
/// listener. One execution exists per call and `callId` is unique per call,
/// so keying by `ToolCallId` is observably equivalent; integration should
/// call [`PresentTool::execute`] from the tool body and
/// [`PresentTool::on_tool_result`] from the `tools/result` listener.
pub struct PresentTool {
    config: Config,
    pending: Mutex<HashMap<ToolCallId, PendingDelivery>>,
}

impl PresentTool {
    /// `apply`'s construction path: validate the config before registering.
    ///
    /// Returns the plain validation error string exactly as the TypeScript
    /// `Error` message when the limit is not a positive integer.
    pub fn new(config: Config) -> Result<Self, String> {
        config.validate()?;
        Ok(Self {
            config,
            pending: Mutex::new(HashMap::new()),
        })
    }

    pub fn config(&self) -> Config {
        self.config
    }

    /// The tool body, ported statement-for-statement from the TypeScript
    /// `execute`. `fs` is the injected `ctx.fs` narrowing; `exec` carries the
    /// calling agent/session context.
    pub async fn execute(
        &self,
        args: PresentArgs,
        exec: &dyn PresentExecution,
        fs: &dyn PresentFs,
    ) -> Result<PresentOutput, PresentFailure> {
        // `if (exec.agent === undefined) throw new ToolContextUnavailableError(...)`
        let Some(session) = exec.session() else {
            return Err(HarnessError::from(ToolContextUnavailableError::new(
                "present requires an agent Session",
            ))
            .into());
        };
        let boundary = session.turn_boundary();
        // `if (boundary.openTurnStartSeq === null) throw ...`
        if boundary.open_turn_start_seq.is_none() {
            return Err(HarnessError::from(ToolContextUnavailableError::new(
                "present requires an open turn",
            ))
            .into());
        }
        // `if (args.files.length === 0 || args.files.length > config.maxFiles) throw ...`
        if args.files.is_empty() || args.files.len() as u64 > self.config.max_files {
            return Err(tool_args_error(&[format!(
                "present accepts 1 to {} files",
                self.config.max_files
            )])
            .into());
        }
        // `const cwd = await ctx.workingDirectory.ensure(exec.agent, exec.signal)`
        let cwd = exec.ensure_working_directory().await?;
        let signal = exec.signal().clone();
        let mut files: Vec<PresentedFile> = Vec::new();
        for file in &args.files {
            // `if (file.path.trim().length === 0) throw ...`
            if file.path.trim().is_empty() {
                return Err(tool_args_error(&[
                    "present requires a non-empty file path".to_string()
                ])
                .into());
            }
            // `const entry = await ctx.fs.lstat(file.path, { cwd }, exec.signal)`
            let entry = fs.lstat(&file.path, &cwd, &signal).await?;
            if let Some(entry) = &entry {
                if entry.entry_type != FsEntryType::File {
                    return Err(not_regular_file(&file.path).into());
                }
            }
            // `const target = await ctx.fs.resolve(file.path, options)`
            let target = fs.resolve(&file.path, &cwd, &signal).await?;
            // `const info = await ctx.fs.stat(target, exec.signal)`
            let Some(info) = fs.stat(&target, &signal).await? else {
                return Err(fs_error(
                    format!(
                        "Cannot present {}: file not found. Check the path, create the file if needed, and retry.",
                        file.path
                    ),
                    FS_NOT_FOUND,
                )
                .into());
            };
            if info.entry_type != FsEntryType::File {
                return Err(not_regular_file(&file.path).into());
            }
            // `files.push({ ...file, path: ctx.fs.processPath(target) })`
            files.push(PresentedFile {
                path: fs.process_path(&target),
                description: file.description.clone(),
            });
        }
        // `exec.signal.throwIfAborted()`
        if signal.cause().is_some() {
            return Err(PresentFailure::Aborted);
        }
        // `pending.set(exec, { session: exec.agent.session, turn: boundary.lastTurn, files })`
        self.pending
            .lock()
            .expect("present pending poisoned")
            .insert(
                exec.call_id().clone(),
                PendingDelivery {
                    session,
                    turn: boundary.last_turn,
                    files: files.clone(),
                },
            );
        // `return { turn: boundary.lastTurn, files }`
        Ok(PresentOutput {
            turn: boundary.last_turn,
            files,
        })
    }

    /// The `ctx.on('tools/result', ...)` listener, ported from TypeScript:
    /// the pending entry is consumed for every final result, successful or
    /// not; only a successful result appends the durable
    /// `deliverables/presented` event.
    pub fn on_tool_result(&self, call_id: &ToolCallId, is_error: bool) {
        let delivery = self
            .pending
            .lock()
            .expect("present pending poisoned")
            .remove(call_id);
        let Some(delivery) = delivery else {
            return;
        };
        if is_error {
            return;
        }
        delivery.session.append(
            DELIVERABLES_PRESENTED_EVENT,
            serde_json::to_value(DeliverablesPresented {
                turn: delivery.turn,
                call_id: call_id.clone(),
                files: delivery.files,
            })
            .expect("DeliverablesPresented serialization is infallible"),
        );
    }
}

/// `new FsError(\`Cannot present ${file.path}: not a regular file\`, 'FS_NOT_REGULAR_FILE')`.
fn not_regular_file(path: &str) -> HarnessError {
    fs_error(
        format!("Cannot present {path}: not a regular file"),
        FS_NOT_REGULAR_FILE,
    )
}
