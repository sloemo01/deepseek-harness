//! Model-visible execution-mode selection and exact guidance text.

use super::config::{ExecutionModeKind, ResolvedConfig};
use super::types::PtcProgramFormat;

pub const OUTPUT_INSTRUCTIONS: &str = concat!(
    "Use inspect(...values) to display output. Do not use console.",
    " Use the raw form of a template literal only for short text whose backslashes must stay exactly as written, such as a regular expression;",
    " write other text, in particular file contents and commands, as ordinary strings.",
    " Write file contents as an array of quoted strings, one line each, joined with newlines; never as one template literal."
);

pub const RETAINED_STATE_INSTRUCTIONS: &str = concat!(
    "Timeout and cancellation results say whether retained variables were preserved or cleared. Restart, sandbox changes, or process failure clears them. Recreate missing variables and resources; conversation history does not restore state. Earlier mutations and tool effects are not rolled back. Approved sandbox escalations use a fresh environment and discard its variables afterward. Do not redeclare existing let, const, or class names; reuse mutable bindings or choose new names. Await tools and cleanup before the program ends; unfinished tools reject. After completion, timeout, or cancellation, new tool calls are rejected and captured output is discarded; background work may still change state. Await child-process completion before the program ends; raw output belongs to the active evaluation."
);

/// Syntax, state retention and model guidance selected during provider construction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecutionMode {
    pub format: PtcProgramFormat,
    pub retains_state: bool,
    pub execution_instructions: String,
    /// Whether TypeScript erasure is wrapped as an async function body before
    /// erasure. Actual JavaScript erasure belongs to the narrow JS evaluator bridge.
    pub wraps_function_body: bool,
}

fn instructions(parts: &[&str]) -> String {
    parts.concat()
}

fn scoped_repl_mode() -> ExecutionMode {
    ExecutionMode {
        format: PtcProgramFormat::ScopedRepl,
        retains_state: true,
        execution_instructions: instructions(&[
            "The program contains TypeScript REPL statements; only erasable syntax is accepted, with no enum or namespaces. Type annotations are advisory. Top-level declarations and await are supported; top-level return is not supported. ",
            OUTPUT_INSTRUCTIONS,
            " The program runs in strict mode: assigning an undeclared name throws, so use globalThis for intentional globals; eval and new Function are unavailable. Variables, functions, and imported modules remain in memory for this Agent across calls. Each call runs one program in its own top-level scope. Its top-level let, const, var, class, and function declarations, and the names it received from earlier programs, are copied into the top-level scope of later programs: later programs receive copies of these variables, not references to them, so an object they hold is still shared. In one program, either use a copied name or declare it again; do not declare a name and also use its copied value. Assigning to a copied name, even one declared with const, changes only this program's copy, which later programs receive. Do not declare var inside blocks; a block-level var changes which value later programs copy. Functions and still-running code from earlier programs keep the values they captured, and assignments they make later are not copied; keep shared mutable state in objects. If a program fails before a declaration of an existing name finishes, later programs keep that name's earlier value. Use await import(...) for modules; require and module are unavailable. Relative import specifiers resolve from the working directory of this environment's first program, while process.cwd() and relative file paths follow each program's working directory. Direct filesystem access follows the environment's launch-time sandbox policy; process.env starts empty. ",
            RETAINED_STATE_INSTRUCTIONS,
        ]),
        wraps_function_body: false,
    }
}

/// Resolve program semantics and exact model-facing instructions for the config.
pub fn resolve_mode(config: &ResolvedConfig) -> ExecutionMode {
    match config.execution_mode {
        ExecutionModeKind::PerCall => ExecutionMode {
            format: PtcProgramFormat::FunctionBody,
            retains_state: false,
            execution_instructions: instructions(&[
                "The program is the body of an async TypeScript function; only erasable syntax is accepted, with no enum or namespaces. Type annotations are advisory. Top-level await and return are supported. ",
                OUTPUT_INSTRUCTIONS,
                " Each call runs in a fresh Node process. Node APIs are available through await import(...). Relative paths use the supplied working directory; process.env starts empty. Direct filesystem access follows this execution's sandbox policy.",
            ]),
            wraps_function_body: true,
        },
        ExecutionModeKind::PersistentInMemory if config.repl_scoped => scoped_repl_mode(),
        ExecutionModeKind::PersistentInMemory => ExecutionMode {
            format: PtcProgramFormat::Repl,
            retains_state: true,
            execution_instructions: instructions(&[
                "The program contains TypeScript REPL statements; only erasable syntax is accepted, with no enum or namespaces. Type annotations are advisory. Top-level declarations and await are supported; top-level return is not supported. ",
                OUTPUT_INSTRUCTIONS,
                " Variables, functions, and imported modules remain in memory for this Agent across calls. Use await import(...) for modules. Direct filesystem access follows the environment's launch-time sandbox policy; process.env starts empty. ",
                RETAINED_STATE_INSTRUCTIONS,
            ]),
            wraps_function_body: false,
        },
        ExecutionModeKind::VmScript => {
            let lifetime = if config.script_persistence {
                "Variables, functions, and imported modules remain in memory for this Agent across calls."
            } else {
                "Each call runs in a fresh Node process."
            };
            let file_policy = if config.script_persistence {
                "Direct filesystem access follows the environment's launch-time sandbox policy; process.env starts empty."
            } else {
                "Direct filesystem access follows this execution's sandbox policy; process.env starts empty."
            };
            let asynchronous_failure = if config.script_persistence {
                "Await asynchronous work: an uncaught callback exception or unhandled rejection terminates the process and clears its variables."
            } else {
                "Await asynchronous work: an uncaught callback exception or unhandled rejection terminates the process."
            };
            let recovery = if config.script_persistence {
                instructions(&[
                    " ",
                    RETAINED_STATE_INSTRUCTIONS,
                    " If a native top-level let, const, or class initializer throws, its name may remain permanently uninitialized; use a new name or restart the environment.",
                ])
            } else {
                String::new()
            };
            ExecutionMode {
                format: PtcProgramFormat::Script,
                retains_state: config.script_persistence,
                execution_instructions: instructions(&[
                    "The program contains TypeScript script statements; only erasable syntax is accepted, with no enum or namespaces. Type annotations are advisory. Top-level declarations and await are supported; top-level return is not supported. ",
                    OUTPUT_INSTRUCTIONS,
                    " The final expression is awaited if it is a Promise. ",
                    lifetime,
                    " Use await import(...) for modules. Relative paths use the supplied working directory. ",
                    file_policy,
                    " ",
                    asynchronous_failure,
                    " Values from bindings and imports can belong to another realm; use Array.isArray for arrays and the supplied binding error classes for failures, because instanceof Array or Error may be false.",
                    &recovery,
                ]),
                wraps_function_body: false,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_mode_is_scoped_repl_and_retains_state() {
        let mode = resolve_mode(&ResolvedConfig::default());
        assert_eq!(mode.format, PtcProgramFormat::ScopedRepl);
        assert!(mode.retains_state);
        assert!(
            mode.execution_instructions
                .contains("copies of these variables")
        );
        assert!(
            mode.execution_instructions
                .contains("process.env starts empty")
        );
    }

    #[test]
    fn per_call_wraps_function_body() {
        let mode = resolve_mode(&ResolvedConfig {
            execution_mode: ExecutionModeKind::PerCall,
            repl_scoped: false,
            ..ResolvedConfig::default()
        });
        assert_eq!(mode.format, PtcProgramFormat::FunctionBody);
        assert!(!mode.retains_state);
        assert!(mode.wraps_function_body);
        assert!(
            mode.execution_instructions
                .contains("Each call runs in a fresh Node process")
        );
    }

    #[test]
    fn vm_script_persistence_changes_lifetime_and_recovery() {
        let mode = resolve_mode(&ResolvedConfig {
            execution_mode: ExecutionModeKind::VmScript,
            repl_scoped: false,
            script_persistence: true,
            ..ResolvedConfig::default()
        });
        assert_eq!(mode.format, PtcProgramFormat::Script);
        assert!(mode.execution_instructions.contains("remain in memory"));
        assert!(
            mode.execution_instructions
                .contains("permanently uninitialized")
        );
    }
}
