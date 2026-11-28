//! Prepare plugin-contributed request fields and commit delivery after HTTP acceptance.

use std::sync::Arc;

use serde_json::Value;
use tokio_util::sync::CancellationToken;

use dsh_llm_llm::units::u085a::LlmError;

use super::types::{BoxFutureSend, DeepSeekLlmApiExtensionRequest, PrepareExtensions};

pub struct ExtensionCallOptions {
    pub provider: String,
    pub model: String,
    pub purpose: Option<String>,
    pub session_id: Option<String>,
    pub signal: Option<CancellationToken>,
}

pub struct PreparedRequestPayload {
    pub payload: String,
    accept: Arc<dyn Fn() -> BoxFutureSend<Result<(), String>> + Send + Sync>,
}

impl PreparedRequestPayload {
    pub async fn accept(&self) {
        let _ = (self.accept)().await;
    }

    /// Acceptance with its failure surfaced to the caller. HTTP consumers use
    /// `accept_with_callback` through the prepared callback instead of failing a request.
    pub async fn accept_result(&self) -> Result<(), String> {
        (self.accept)().await
    }
}

fn stringify(value: &Value) -> Result<String, serde_json::Error> {
    serde_json::to_string(value)
}

/// Merge contributions without replacing Messages fields.
pub async fn prepare_request_extensions(
    body: Value,
    options: ExtensionCallOptions,
    prepare: PrepareExtensions,
    on_omitted: impl Fn(Vec<String>, &str),
    on_unaccepted: Arc<dyn Fn(&str) + Send + Sync>,
) -> Result<PreparedRequestPayload, LlmError> {
    let request = DeepSeekLlmApiExtensionRequest {
        body: body.clone(),
        provider: options.provider,
        model: options.model,
        purpose: options.purpose,
        session_id: options.session_id,
        signal: options.signal,
    };
    let extensions = prepare(request).await.map_err(|error| {
        LlmError::new(
            format!("DeepSeek request extension preparation failed: {error}"),
            "REQUEST_EXTENSION",
        )
    })?;
    let fields: Vec<String> = extensions.fields.keys().cloned().collect();
    if let Some(base) = body.as_object() {
        for field in &fields {
            if base.contains_key(field) {
                return Err(LlmError::new(
                    format!(
                        "DeepSeek request extension field {} collides with the base request",
                        serde_json::to_string(field).unwrap_or_else(|_| "\"<invalid>\"".into())
                    ),
                    "REQUEST_EXTENSION",
                ));
            }
        }
    }
    let mut merged = body.clone();
    if let (Some(target), source) = (merged.as_object_mut(), &extensions.fields) {
        for (key, value) in source {
            target.insert(key.clone(), value.clone());
        }
    }
    match stringify(&merged) {
        Ok(payload) => {
            let acceptor = extensions.accept;
            Ok(PreparedRequestPayload {
                payload,
                accept: Arc::new(move || {
                    let acceptor = acceptor.clone();
                    let on_unaccepted = on_unaccepted.clone();
                    Box::pin(async move {
                        let result = acceptor().await;
                        if let Err(error) = &result {
                            on_unaccepted(error);
                        }
                        result
                    }) as BoxFutureSend<Result<(), String>>
                }),
            })
        }
        Err(error) => {
            let base = stringify(&body).map_err(|base_error| {
                LlmError::new(
                    format!("DeepSeek Messages request is not serializable: {base_error}"),
                    "INVALID_REQUEST",
                )
            })?;
            on_omitted(fields, &error.to_string());
            Ok(PreparedRequestPayload {
                payload: base,
                accept: Arc::new(|| Box::pin(async { Ok(()) })),
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    use crate::units::u087b::types::PreparedDeepSeekLlmApiExtensions;

    fn prepare(fields: serde_json::Map<String, Value>) -> PrepareExtensions {
        Arc::new(move |_request| {
            let fields = fields.clone();
            Box::pin(async move {
                Ok(PreparedDeepSeekLlmApiExtensions {
                    fields,
                    accept: Arc::new(|| Box::pin(async { Ok(()) })),
                })
            })
        })
    }

    fn options() -> ExtensionCallOptions {
        ExtensionCallOptions {
            provider: "deepseek".into(),
            model: "m".into(),
            purpose: None,
            session_id: None,
            signal: None,
        }
    }

    #[tokio::test]
    async fn merges_extension_fields_and_rejects_collisions() {
        let mut fields = serde_json::Map::new();
        fields.insert("extra".into(), json!(1));
        let prepared = prepare_request_extensions(
            json!({"model":"m"}),
            options(),
            prepare(fields),
            |_fields, _error| panic!("unexpected omission"),
            Arc::new(|_error| panic!("unexpected acceptance failure")),
        )
        .await
        .unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&prepared.payload).unwrap()["extra"],
            json!(1)
        );

        let mut collision = serde_json::Map::new();
        collision.insert("model".into(), json!("other"));
        let error = prepare_request_extensions(
            json!({"model":"m"}),
            options(),
            prepare(collision),
            |_fields, _error| {},
            Arc::new(|_error| {}),
        )
        .await
        .err()
        .expect("collision must fail");
        assert_eq!(error.failure.code, "REQUEST_EXTENSION");
        assert_eq!(
            error.failure.message,
            "DeepSeek request extension field \"model\" collides with the base request"
        );
    }
}
