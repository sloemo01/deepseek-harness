//! Migration unit `u105b` for the Node PTC evaluator and worker surfaces.
//!
//! This unit implements the native portions of the child evaluator contract:
//! import/evaluator types, scoped-REPL scanning and generated source shape,
//! top-level-await transformation, bounded child output capture, cancellation
//! state, protocol re-exports, and host-side worker bookkeeping. JavaScript
//! object execution is isolated behind the explicit evaluator-backend seam in
//! `evaluators` because Rust does not embed a TypeScript or browser runtime.

pub mod evaluators;
pub mod process;
pub mod protocol;
pub mod rpc;
pub mod scoped_repl;
pub mod types;
pub mod vm_script_await;
pub mod worker;

pub use evaluators::{
    ConfiguredProgramEvaluator, JavaScriptEvaluatorBackend, PreparedEvaluation,
    ScopedReplEvaluatorOptions, create_async_function_evaluator, create_program_evaluator,
    create_program_evaluator_with_backend, create_repl_evaluator, create_scoped_repl_evaluator,
    create_vm_script_evaluator, describe_thrown, report_redeclarations,
};
pub use process::{
    ChildEvaluation, ChildEvaluationGate, ChildSharedState, ControlIncoming, EvaluationIo,
    InitializationState, LogBuffer, NodeProgramExecutor, ProcessControlWire,
    import_handler_for_evaluation, prepare_completion, prepare_exception_message, run_node_main,
};
pub use scoped_repl::{
    BINDING_GETTERS, BINDING_VALUES, CarriedBinding, ProgramSyntaxError, RESERVED_PREFIX,
    ScopedReplBinding, ScopedReplBindingKind, ScopedReplFinalExpression, ScopedReplRedeclaration,
    ScopedReplScan, ScopedReplScopeState, build_program_source, program_syntax_error, scan_program,
};
pub use types::{
    EVALUATOR_CLOSED_MESSAGE, EvaluationResult, ProgramEvaluator, ProgramEvaluatorOptions,
    ProgramImportDecision, ProgramImportFailure, ProgramImportHandler, ProgramImportRequest,
    ProgramImportResult, ProgramModuleExports, evaluator_options,
};
pub use vm_script_await::process_top_level_await;
pub use worker::{
    BindingCallBudget, ProgramControlChannel, ProgramWorker, PtcBindingNamespace, PtcRunSandbox,
    PtcRunSpec, PtcRuntimeError, WorkerImages, WorkerLifecycle, WorkerOutput, WorkerRunResult,
    build_program_boot_data, interrupted_retention_message, retained_state_message,
    timeout_message, validate_binding_invocation, validate_initialization_acknowledgement,
    validate_readiness, worker_exit_message,
};
