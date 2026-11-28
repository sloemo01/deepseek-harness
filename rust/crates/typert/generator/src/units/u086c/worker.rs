//! Worker entry contract for workspace-mode Typert generation.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::workspace::{
    WorkspaceEmitResult, WorkspaceTypertGenerator, WorkspaceTypertGeneratorOptions,
};
use crate::units::u086b::model::TypertFace;

/// Generation inputs passed as worker data.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct WorkspaceWorkerRequest {
    /// Workspace root containing the face aggregate tsconfigs.
    pub root: String,
    /// Faces to generate; every face when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub faces: Option<Vec<TypertFace>>,
    /// Generator switches applied to the pass.
    #[serde(default)]
    pub options: WorkspaceTypertGeneratorOptions,
}

/// The single message the worker posts: every generated artifact, or the failure that stopped generation.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum WorkspaceWorkerResponse {
    #[serde(rename = "artifacts")]
    Artifacts { artifacts: Vec<WorkspaceEmitResult> },
    #[serde(rename = "failure")]
    Failure {
        name: String,
        message: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stack: Option<String>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkspaceWorkerRequestError(pub String);

impl std::fmt::Display for WorkspaceWorkerRequestError {
    fn fmt(&self, output: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        output.write_str(&self.0)
    }
}

impl std::error::Error for WorkspaceWorkerRequestError {}

/// Parse the exact structural workerData contract accepted by the TypeScript entry.
pub fn parse_worker_request(
    value: &Value,
) -> Result<WorkspaceWorkerRequest, WorkspaceWorkerRequestError> {
    let malformed = || {
        WorkspaceWorkerRequestError(
            "typert-generator: malformed workspace worker request".to_owned(),
        )
    };
    let Some(object) = value.as_object() else {
        return Err(malformed());
    };
    let Some(root) = object.get("root").and_then(Value::as_str) else {
        return Err(malformed());
    };
    let faces = match object.get("faces") {
        None => None,
        Some(Value::Array(values)) => {
            let mut faces = Vec::new();
            for value in values {
                match value.as_str() {
                    Some("host") => faces.push(TypertFace::Host),
                    Some("client") => faces.push(TypertFace::Client),
                    _ => return Err(malformed()),
                }
            }
            Some(faces)
        }
        _ => return Err(malformed()),
    };
    let mut options = WorkspaceTypertGeneratorOptions::default();
    if let Some(options_value) = object.get("options") {
        if !options_value.is_object() {
            return Err(malformed());
        }
        if let Some(check) = options_value.get("checkDiagnostics") {
            let Some(check) = check.as_bool() else {
                return Err(malformed());
            };
            options.check_diagnostics = Some(check);
        }
        if let Some(reject) = options_value.get("rejectBuildOutputs") {
            let Some(reject) = reject.as_bool() else {
                return Err(malformed());
            };
            options.reject_build_outputs = Some(reject);
        }
    }
    Ok(WorkspaceWorkerRequest {
        root: root.to_owned(),
        faces,
        options,
    })
}

/// Produce the one response the worker posts for one workerData value.
pub fn respond(worker_data: &Value) -> WorkspaceWorkerResponse {
    let request = match parse_worker_request(worker_data) {
        Ok(request) => request,
        Err(error) => {
            return WorkspaceWorkerResponse::Failure {
                name: "TypeError".to_owned(),
                message: error.to_string(),
                stack: None,
            };
        }
    };
    let generator = WorkspaceTypertGenerator::new(&request.root, request.options);
    match generator.generate_contributors(request.faces.as_deref()) {
        Ok(artifacts) => WorkspaceWorkerResponse::Artifacts { artifacts },
        Err(error) => WorkspaceWorkerResponse::Failure {
            name: "TypertAnalysisError".to_owned(),
            message: error.to_string(),
            stack: None,
        },
    }
}

/// Rust-native equivalent of the worker thread body. The caller owns thread
/// creation and transports exactly one returned response.
pub fn run_worker(worker_data: Value) -> WorkspaceWorkerResponse {
    respond(&worker_data)
}
