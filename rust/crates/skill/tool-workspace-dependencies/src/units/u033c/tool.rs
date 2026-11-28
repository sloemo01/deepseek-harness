//! The `load_workspace_dependencies` tool contract: exact model-visible copy,
//! output schema, render behavior, call presentation, configuration
//! validation, and preparation caching with failure retry.

use std::path::Path;
use std::sync::Arc;

use dsh_prelude::futures::future::{BoxFuture, FutureExt, Shared};
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{Value, json};
use dsh_prelude::tokio::sync::Mutex;

use crate::units::u033c::error::{
    PreparationFailure, WorkspaceDependencyError, WorkspaceDependencyErrorCode,
};
use crate::units::u033c::runtime::{
    WorkspaceDependencies, install_primary_runtime, resolve_primary_runtime,
};

/// Cordis plugin identity.
pub const NAME: &str = "tool-workspace-dependencies";

/// Registry the tool registers into.
pub const INJECT: [&str; 1] = ["tools"];

/// Model-facing tool name.
pub const TOOL_NAME: &str = "load_workspace_dependencies";

/// Exact model-visible tool description — a contract with the model.
pub const TOOL_DESCRIPTION: &str = "Get absolute paths to bundled Python and library directories, plus bundled Python distribution versions. Node.js and pnpm paths are included when the payload provides them. Python includes numpy, pandas, python-docx, python-pptx, openpyxl, Pillow, lxml, and XlsxWriter. Use these libraries for Office files unless the user or workspace instructions select another environment. When Node.js and pnpm paths are returned, run pnpm with that Node executable and pnpm script path. This does not change PATH or package-manager settings.";

/// The `pythonDistributions` output property description.
pub const PYTHON_DISTRIBUTIONS_DESCRIPTION: &str = "Bundled distribution names and versions recorded in runtime.json; excludes user-installed additions.";

/// The call presentation card, matching `presentCall` in `index.ts`.
pub const PRESENT_CALL_CARD: &str = "generic";
/// The call presentation title.
pub const PRESENT_CALL_TITLE: &str = "Load workspace dependencies";
/// The call presentation kind.
pub const PRESENT_CALL_KIND: &str = "read";

/// Payload location and optional installation directory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct Config {
    /// Payload directory carrying `runtime.json` and `dependencies/`.
    pub source: String,
    /// Installation directory under the Harness home. When set, the payload
    /// is copied there on the first call (the Desktop behavior); when
    /// omitted, the payload is used in place without copying, which suits
    /// read-only carriers such as container image layers.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub root: Option<String>,
}

/// Validate the Loader-facing schema constraints: `source` is a required
/// non-empty string and `root`, when present, is non-empty. Returns the zod
/// issue path (`source` or `root`) naming the offending field.
pub fn validate_config_schema(config: &Config) -> Result<(), &'static str> {
    if config.source.is_empty() {
        return Err("source");
    }
    if config.root.as_deref().is_some_and(str::is_empty) {
        return Err("root");
    }
    Ok(())
}

/// Validate the plugin-load constraint: `source` and `root` must be absolute
/// paths, exactly as `apply` enforces before registering the tool.
pub fn validate_config_absolute(config: &Config) -> Result<(), String> {
    if !Path::new(&config.source).is_absolute()
        || config
            .root
            .as_deref()
            .is_some_and(|root| !Path::new(root).is_absolute())
    {
        return Err("workspace dependencies: source and root must be absolute paths".to_string());
    }
    Ok(())
}

/// The model-facing output schema, matching `output.schema` in `index.ts`.
pub fn output_schema() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "properties": {
            "python": { "type": "string", "required": true },
            "node": { "type": "string", "description": "Absent when the payload ships no Node.js." },
            "pnpm": { "type": "string", "description": "Absent when the payload ships no pnpm." },
            "pythonPackages": { "type": "string", "required": true },
            "nodePackages": { "type": "string", "description": "Absent when the payload ships no Node.js." },
            "pythonDistributions": {
                "type": "object",
                "additionalProperties": true,
                "required": true,
                "description": PYTHON_DISTRIBUTIONS_DESCRIPTION,
            },
        },
    })
}

/// The tool's parameter schema: no parameters.
pub fn parameters_schema() -> Value {
    json!({})
}

/// Render the tool output exactly as `output.render` does:
/// `JSON.stringify(value, undefined, 2)` as one text content item.
pub fn render_output(value: &WorkspaceDependencies) -> String {
    // `serde_json::to_string_pretty` uses the same two-space indentation as
    // `JSON.stringify(value, undefined, 2)`.
    dsh_prelude::serde_json::to_string_pretty(value).unwrap_or_default()
}

type SharedPreparation =
    Shared<BoxFuture<'static, Result<WorkspaceDependencies, WorkspaceDependencyError>>>;

/// The read-only path query; the first invocation prepares (or merely
/// validates) the payload. Preparation is shared between concurrent callers
/// and reset after failure so a later call retries, exactly as the cached
/// `preparation` promise does in `apply`.
pub struct WorkspaceDependenciesTool {
    config: Config,
    preparation: Mutex<Option<SharedPreparation>>,
}

impl WorkspaceDependenciesTool {
    /// Construct the tool, enforcing the plugin-load absolute-path
    /// constraint.
    pub fn new(config: Config) -> Result<Self, String> {
        validate_config_absolute(&config)?;
        Ok(Self {
            config,
            preparation: Mutex::new(None),
        })
    }

    /// Prepare the payload once and return absolute dependency paths.
    ///
    /// Raw filesystem failures surface as
    /// `WORKSPACE_DEPENDENCY_PREPARATION_FAILED` with the original message;
    /// typed payload failures pass through unchanged.
    pub async fn execute(&self) -> Result<WorkspaceDependencies, WorkspaceDependencyError> {
        let shared = {
            let mut preparation = self.preparation.lock().await;
            match preparation.as_ref() {
                Some(shared) => shared.clone(),
                None => {
                    let source = self.config.source.clone();
                    let root = self.config.root.clone();
                    let future: BoxFuture<
                        'static,
                        Result<WorkspaceDependencies, WorkspaceDependencyError>,
                    > = async move {
                        let result = match root {
                            None => resolve_primary_runtime(source).await,
                            Some(root) => install_primary_runtime(source, root).await,
                        };
                        result.map_err(|failure| match failure {
                            PreparationFailure::Dependency(error) => error,
                            PreparationFailure::Io(error) => WorkspaceDependencyError::new(
                                format!("primary runtime: preparation failed: {error}"),
                                WorkspaceDependencyErrorCode::PreparationFailed,
                                Some(error.to_string()),
                                Some(error.kind()),
                            ),
                        })
                    }
                    .boxed();
                    let shared = future.shared();
                    *preparation = Some(shared.clone());
                    shared
                }
            }
        };
        let result = shared.await;
        if result.is_err() {
            // `preparation = undefined` in the TypeScript catch: a failed
            // preparation is never cached, so the next call retries.
            let mut preparation = self.preparation.lock().await;
            *preparation = None;
        }
        result
    }

    /// Disposal waits for pending filesystem preparation to settle without
    /// observing its failure, mirroring the `ctx.effect` cleanup in `apply`.
    pub async fn settle(&self) {
        let shared = {
            let preparation = self.preparation.lock().await;
            preparation.clone()
        };
        if let Some(shared) = shared {
            let _ = shared.await;
        }
    }

    /// The tool's call presentation, matching `presentCall`.
    pub fn present_call(&self) -> Value {
        json!({
            "card": PRESENT_CALL_CARD,
            "title": PRESENT_CALL_TITLE,
            "kind": PRESENT_CALL_KIND,
        })
    }

    /// The deployment configuration.
    pub fn config(&self) -> &Config {
        &self.config
    }
}

/// Arc-shared tool handle for registry-style sharing across lanes.
pub type SharedWorkspaceDependenciesTool = Arc<WorkspaceDependenciesTool>;
