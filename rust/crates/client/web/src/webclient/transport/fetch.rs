//! Browser Fetch carrier for canonical unary `POST /api/<endpoint>` RPC.

use serde_json::Value;

use super::wire::{WireError, parse_unary_server_response};

/// Unary transport failure visible to browser client composition.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum UnaryTransportError {
    #[error(transparent)]
    Wire(#[from] WireError),
    #[error("connection: request aborted")]
    Aborted,
    #[error("transport failure for {target}: HTTP {status}")]
    Http { target: String, status: u16 },
    #[error("transport failure for {target}: unsupported response content type")]
    ContentType { target: String },
    #[error("transport failure for {target}: {message}")]
    Transport { target: String, message: String },
    #[error("rpcId mismatch for {endpoint}: sent {sent}, got {got}")]
    RpcIdMismatch {
        endpoint: String,
        sent: String,
        got: String,
    },
}

/// Correlate one response with the request id minted by the caller.
pub fn ensure_rpc_id(
    response_rpc_id: &str,
    sent_rpc_id: &str,
    endpoint: &str,
) -> Result<(), UnaryTransportError> {
    if response_rpc_id == sent_rpc_id {
        Ok(())
    } else {
        Err(UnaryTransportError::RpcIdMismatch {
            endpoint: endpoint.to_owned(),
            sent: sent_rpc_id.to_owned(),
            got: response_rpc_id.to_owned(),
        })
    }
}

/// Parse a JSON unary response body.
pub fn parse_json_unary_body(text: &str) -> Result<super::wire::UnaryServerResponse, WireError> {
    let value: Value = serde_json::from_str(text).map_err(|_| WireError::InvalidEnvelope)?;
    parse_unary_server_response(&value)
}

#[cfg(target_arch = "wasm32")]
mod browser {
    use super::{UnaryTransportError, ensure_rpc_id, parse_json_unary_body};
    use crate::webclient::transport::wire::{
        UnaryResult, parse_multipart_response, validate_target,
    };
    use serde_json::Value;
    use wasm_bindgen::JsCast;
    use wasm_bindgen_futures::JsFuture;
    use web_sys::{AbortSignal, Headers, RequestCredentials, RequestInit, Response};

    /// Transport-neutral unary carrier face implemented by browser Fetch.
    /// Browser futures are affine to the single-page event loop and therefore
    /// intentionally not `Send`.
    #[async_trait::async_trait(?Send)]
    pub trait UnaryCall {
        async fn call(
            &self,
            channel: &str,
            endpoint: &str,
            payload: Value,
            signal: Option<&AbortSignal>,
        ) -> Result<UnaryResult, UnaryTransportError>;
    }

    /// Fetch carrier using document-relative routes and same-origin cookies.
    #[derive(Clone, Debug, Default)]
    pub struct BrowserFetchUnary;

    impl BrowserFetchUnary {
        pub fn new() -> Self {
            Self
        }
    }

    fn throw_if_aborted(signal: Option<&AbortSignal>) -> Result<(), UnaryTransportError> {
        if signal.is_some_and(AbortSignal::aborted) {
            Err(UnaryTransportError::Aborted)
        } else {
            Ok(())
        }
    }

    fn content_essence(response: &Response) -> Option<String> {
        response
            .headers()
            .get("content-type")
            .ok()
            .flatten()
            .and_then(|value| {
                value
                    .split(';')
                    .next()
                    .map(|part| part.trim().to_ascii_lowercase())
            })
    }

    async fn response_bytes(response: &Response) -> Result<Vec<u8>, String> {
        let promise = response
            .array_buffer()
            .map_err(|error| format!("{error:?}"))?;
        let buffer = JsFuture::from(promise)
            .await
            .map_err(|error| format!("{error:?}"))?;
        Ok(js_sys::Uint8Array::new(&buffer).to_vec())
    }

    #[async_trait::async_trait(?Send)]
    impl UnaryCall for BrowserFetchUnary {
        async fn call(
            &self,
            channel: &str,
            endpoint: &str,
            payload: Value,
            signal: Option<&AbortSignal>,
        ) -> Result<UnaryResult, UnaryTransportError> {
            validate_target(channel, endpoint)?;
            throw_if_aborted(signal)?;
            let target = format!("{channel}/{endpoint}");
            let rpc_id = uuid::Uuid::new_v4().to_string();
            let text = super::super::wire::client_request_text(&rpc_id, endpoint, &payload);
            let route = target.trim_start_matches('/').to_owned();

            let headers = Headers::new().map_err(|error| UnaryTransportError::Transport {
                target: target.clone(),
                message: format!("{error:?}"),
            })?;
            headers
                .set("content-type", "application/json")
                .map_err(|error| UnaryTransportError::Transport {
                    target: target.clone(),
                    message: format!("{error:?}"),
                })?;
            let init = RequestInit::new();
            init.set_method("POST");
            init.set_credentials(RequestCredentials::SameOrigin);
            init.set_headers_headers(&headers);
            init.set_body_opt_str(Some(&text));
            if let Some(signal) = signal {
                init.set_signal(Some(signal));
            }

            let window = web_sys::window().ok_or_else(|| UnaryTransportError::Transport {
                target: target.clone(),
                message: "browser window is unavailable".into(),
            })?;
            let response = JsFuture::from(window.fetch_with_str_and_init(&route, &init))
                .await
                .map_err(|error| {
                    if signal.is_some_and(AbortSignal::aborted) {
                        UnaryTransportError::Aborted
                    } else {
                        UnaryTransportError::Transport {
                            target: target.clone(),
                            message: format!("{error:?}"),
                        }
                    }
                })?
                .dyn_into::<Response>()
                .map_err(|error| UnaryTransportError::Transport {
                    target: target.clone(),
                    message: format!("fetch did not return a Response: {error:?}"),
                })?;
            throw_if_aborted(signal)?;
            if !response.ok() {
                return Err(UnaryTransportError::Http {
                    target,
                    status: response.status(),
                });
            }
            let essence =
                content_essence(&response).ok_or_else(|| UnaryTransportError::ContentType {
                    target: target.clone(),
                })?;
            let parsed = if essence == "application/json" {
                let promise = response
                    .text()
                    .map_err(|error| UnaryTransportError::Transport {
                        target: target.clone(),
                        message: format!("{error:?}"),
                    })?;
                let text = JsFuture::from(promise)
                    .await
                    .map_err(|error| UnaryTransportError::Transport {
                        target: target.clone(),
                        message: format!("{error:?}"),
                    })?
                    .as_string()
                    .ok_or_else(|| UnaryTransportError::Transport {
                        target: target.clone(),
                        message: "response text was not a string".into(),
                    })?;
                parse_json_unary_body(&text)?
            } else if essence == "multipart/form-data" {
                let bytes = response_bytes(&response).await.map_err(|message| {
                    UnaryTransportError::Transport {
                        target: target.clone(),
                        message,
                    }
                })?;
                let content_type = response
                    .headers()
                    .get("content-type")
                    .ok()
                    .flatten()
                    .unwrap_or_default();
                parse_multipart_response(&bytes, &content_type)?
            } else {
                return Err(UnaryTransportError::ContentType { target });
            };
            throw_if_aborted(signal)?;
            ensure_rpc_id(&parsed.rpc_id, &rpc_id, endpoint)?;
            Ok(parsed.result)
        }
    }

    pub use super::super::wire::client_request_text;
}

#[cfg(target_arch = "wasm32")]
pub use browser::{BrowserFetchUnary, UnaryCall, client_request_text};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rpc_id_mismatch_rejects() {
        assert_eq!(
            ensure_rpc_id("got", "sent", "session/get"),
            Err(UnaryTransportError::RpcIdMismatch {
                endpoint: "session/get".into(),
                sent: "sent".into(),
                got: "got".into(),
            })
        );
        ensure_rpc_id("same", "same", "session/get").unwrap();
    }

    #[test]
    fn json_envelope_parse_rejects_invalid_json() {
        assert_eq!(
            parse_json_unary_body("{").unwrap_err(),
            WireError::InvalidEnvelope
        );
    }
}
