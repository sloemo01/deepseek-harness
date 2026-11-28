//! Evaluator selection, compilation preparation, and lifecycle.
//!
//! The evaluator owns JavaScript execution in the TypeScript child process. In
//! the Rust port, all format-specific source preparation is native while actual
//! JavaScript execution is isolated in a narrow backend trait. That boundary
//! keeps the process implementation independent from whichever Node-compatible
//! engine carrier integration supplies.

use super::scoped_repl::{build_program_source, scan_program};
use super::types::{
    EVALUATOR_CLOSED_MESSAGE, EvaluationResult, ProgramEvaluator, ProgramEvaluatorOptions,
};
use super::vm_script_await::process_top_level_await;
use crate::units::u105a::PtcProgramFormat;
use serde_json::Value;
use std::path::PathBuf;
use std::sync::Arc;

/// Choices fixed for every scoped REPL evaluator.
#[derive(Clone)]
pub struct ScopedReplEvaluatorOptions {
    pub base: ProgramEvaluatorOptions,
    pub strict: Option<bool>,
    pub code_generation: Option<bool>,
    pub final_expression: Option<bool>,
}

/// Source and metadata after one evaluator's format-specific preparation.
#[derive(Debug, Clone, PartialEq)]
pub struct PreparedEvaluation {
    pub format: PtcProgramFormat,
    pub filename: String,
    pub source: String,
    pub strict: bool,
    pub transformed: bool,
    pub final_expression: bool,
}

/// Narrow JavaScript execution backend supplied by process integration.
pub trait JavaScriptEvaluatorBackend: Send {
    fn evaluate_prepared(
        &mut self,
        prepared: PreparedEvaluation,
        finish: Box<dyn FnOnce(EvaluationResult) + Send>,
    );
    fn close(&mut self);
}

/// A configured evaluator. Globals are engine-owned in the TypeScript runtime;
/// Rust exposes serialized global declarations at this boundary while keeping
/// object identity inside the backend.
pub struct ConfiguredProgramEvaluator {
    format: PtcProgramFormat,
    options: ProgramEvaluatorOptions,
    backend: Option<Box<dyn JavaScriptEvaluatorBackend>>,
    closed: bool,
    submissions: u64,
    base_directory: PathBuf,
    strict: bool,
    final_expression: bool,
}

impl ConfiguredProgramEvaluator {
    pub fn with_backend(
        format: PtcProgramFormat,
        options: ProgramEvaluatorOptions,
        backend: Box<dyn JavaScriptEvaluatorBackend>,
    ) -> Self {
        Self {
            format,
            options,
            backend: Some(backend),
            closed: false,
            submissions: 0,
            base_directory: std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/")),
            strict: true,
            final_expression: true,
        }
    }

    fn with_scoped_environment(mut self, strict: bool, final_expression: bool) -> Self {
        self.strict = strict;
        self.final_expression = final_expression;
        self
    }

    pub fn without_backend(format: PtcProgramFormat, options: ProgramEvaluatorOptions) -> Self {
        Self {
            format,
            options,
            backend: None,
            closed: false,
            submissions: 0,
            base_directory: std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/")),
            strict: true,
            final_expression: true,
        }
    }

    pub fn closed(&self) -> bool {
        self.closed
    }

    pub fn submissions(&self) -> u64 {
        self.submissions
    }

    /// Perform the exact format-specific source selection and transformation
    /// that precedes JavaScript compilation.
    pub fn prepare(&mut self, code: &str) -> Result<PreparedEvaluation, String> {
        if self.closed {
            return Err(EVALUATOR_CLOSED_MESSAGE.into());
        }
        self.submissions += 1;
        let cwd = if self.format == PtcProgramFormat::ScopedRepl {
            self.base_directory.to_string_lossy().into_owned()
        } else {
            std::env::current_dir()
                .unwrap_or_else(|_| PathBuf::from("/"))
                .to_string_lossy()
                .into_owned()
        };
        match self.format {
            PtcProgramFormat::FunctionBody => Ok(PreparedEvaluation {
                format: self.format,
                filename: format!("{cwd}/ptc-program.js"),
                source: format!("'use strict';\n{code}"),
                strict: true,
                transformed: false,
                final_expression: false,
            }),
            PtcProgramFormat::Repl => {
                let source = if code.trim_start().starts_with('{') {
                    format!(";{code}")
                } else {
                    code.to_owned()
                };
                Ok(PreparedEvaluation {
                    format: self.format,
                    filename: "ptc-repl".into(),
                    source,
                    strict: false,
                    transformed: false,
                    final_expression: true,
                })
            }
            PtcProgramFormat::Script => {
                let without_hashbang = if code.starts_with("#!") {
                    format!("//{}", &code[2..])
                } else {
                    code.to_owned()
                };
                let mut transformed = false;
                let mut source = code.to_owned();
                if code.contains("await") {
                    match process_top_level_await(&format!("{without_hashbang}\n")) {
                        Ok(Some(value)) => {
                            source = value;
                            transformed = true;
                        }
                        Ok(None) => {}
                        Err(error) => return Err(error.stack),
                    }
                }
                Ok(PreparedEvaluation {
                    format: self.format,
                    filename: format!("{cwd}/ptc-program.js"),
                    source,
                    strict: false,
                    transformed,
                    final_expression: true,
                })
            }
            PtcProgramFormat::ScopedRepl => {
                let filename = format!("{cwd}/.ptc-repl-{}.js", self.submissions);
                let scan = scan_program(code, &filename).map_err(|error| error.stack)?;
                let (source, _) =
                    build_program_source(code, &scan, &[], self.strict, self.final_expression);
                Ok(PreparedEvaluation {
                    format: self.format,
                    filename,
                    source,
                    strict: self.strict,
                    transformed: true,
                    final_expression: self.final_expression,
                })
            }
        }
    }
}

impl ProgramEvaluator for ConfiguredProgramEvaluator {
    fn evaluate(&mut self, code: &str, finish: Box<dyn FnOnce(EvaluationResult) + Send>) {
        let prepared = match self.prepare(code) {
            Ok(prepared) => prepared,
            Err(error) => {
                finish(EvaluationResult::Err { error });
                return;
            }
        };
        if let Some(backend) = &mut self.backend {
            backend.evaluate_prepared(prepared, finish);
        } else {
            finish(EvaluationResult::Err {
                error: "PTC JavaScript evaluator backend is unavailable".into(),
            });
        }
    }

    fn close(&mut self) {
        self.closed = true;
        if let Some(backend) = &mut self.backend {
            backend.close();
        }
    }
}

/// Create the selected evaluator when process integration supplies a backend.
pub fn create_program_evaluator_with_backend(
    format: PtcProgramFormat,
    options: ProgramEvaluatorOptions,
    backend: Box<dyn JavaScriptEvaluatorBackend>,
) -> ConfiguredProgramEvaluator {
    ConfiguredProgramEvaluator::with_backend(format, options, backend)
}

/// Source-shaped evaluator selector. The backend is process integration rather
/// than a global singleton; callers that use this entry receive loud backend
/// unavailability at evaluation time instead of silently executing with the
/// wrong semantics.
pub fn create_program_evaluator(
    format: PtcProgramFormat,
    report_error: Arc<dyn Fn(String) + Send + Sync + 'static>,
    import_handler: Option<super::types::ProgramImportHandler>,
) -> ConfiguredProgramEvaluator {
    ConfiguredProgramEvaluator::without_backend(
        format,
        super::types::evaluator_options(report_error, import_handler),
    )
}

/// Create a function-body evaluator whose declarations end with each call.
pub fn create_async_function_evaluator(
    options: ProgramEvaluatorOptions,
) -> ConfiguredProgramEvaluator {
    ConfiguredProgramEvaluator::without_backend(PtcProgramFormat::FunctionBody, options)
}

/// Create a REPL evaluator whose context survives sequential evaluations.
pub fn create_repl_evaluator(options: ProgramEvaluatorOptions) -> ConfiguredProgramEvaluator {
    ConfiguredProgramEvaluator::without_backend(PtcProgramFormat::Repl, options)
}

/// Create a VM Script evaluator with retained Script-scope declarations.
pub fn create_vm_script_evaluator(options: ProgramEvaluatorOptions) -> ConfiguredProgramEvaluator {
    ConfiguredProgramEvaluator::without_backend(PtcProgramFormat::Script, options)
}

/// Create a scoped REPL evaluator with copied top-level bindings.
pub fn create_scoped_repl_evaluator(
    options: ScopedReplEvaluatorOptions,
) -> ConfiguredProgramEvaluator {
    let strict = options.strict.unwrap_or(true);
    let _code_generation = options.code_generation.unwrap_or(false);
    let final_expression = options.final_expression.unwrap_or(true);
    ConfiguredProgramEvaluator::without_backend(PtcProgramFormat::ScopedRepl, options.base)
        .with_scoped_environment(strict, final_expression)
}

/// Describe a thrown serialized value without ever throwing.
pub fn describe_thrown(error: &Value) -> String {
    match error {
        Value::String(text) => text.clone(),
        Value::Object(object) => {
            if let Some(stack) = object.get("stack").and_then(Value::as_str) {
                stack.to_owned()
            } else if let (Some(name), Some(message)) = (
                object.get("name").and_then(Value::as_str),
                object.get("message").and_then(Value::as_str),
            ) {
                format!("{name}: {message}")
            } else {
                serde_json::to_string(error)
                    .unwrap_or_else(|_| "program threw an unrenderable value".into())
            }
        }
        other => serde_json::to_string(other)
            .unwrap_or_else(|_| "program threw an unrenderable value".into()),
    }
}

/// Redeclaration reporting is intentionally empty in the TypeScript runtime:
/// wording has not been decided, but the observer callback exists and ordering
/// is still exercised by compile.
pub fn report_redeclarations(_redeclarations: &[super::scoped_repl::ScopedReplRedeclaration]) {}

#[cfg(test)]
mod tests {
    use super::*;

    fn options() -> ProgramEvaluatorOptions {
        super::super::types::evaluator_options(Arc::new(|_| {}), None)
    }

    #[test]
    fn function_body_preparation_is_strict() {
        let mut evaluator = create_async_function_evaluator(options());
        let prepared = evaluator.prepare("return 1").unwrap();
        assert_eq!(prepared.source, "'use strict';\nreturn 1");
        assert!(prepared.strict);
    }

    #[test]
    fn repl_leading_object_expression_gets_statement_disambiguator() {
        let mut evaluator = create_repl_evaluator(options());
        assert_eq!(evaluator.prepare("  {a: 1}").unwrap().source, ";  {a: 1}");
    }
}
