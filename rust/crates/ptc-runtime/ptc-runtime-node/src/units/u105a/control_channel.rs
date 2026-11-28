//! Async birpc control endpoint over one bounded byte stream.

use super::birpc::{
    BirpcMessage, decode_birpc_message, encode_call, encode_event, encode_rejection, encode_result,
};
use super::rpc::{RpcFailureKind, RpcFrameDecoder, serialize_rpc_message};
use serde_json::Value;
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::{Mutex, oneshot};
use tokio::task::JoinHandle;

pub type BoxedHandlerFuture = Pin<Box<dyn Future<Output = Result<Value, String>> + Send + 'static>>;
pub type BirpcHandler = Arc<dyn Fn(String, Vec<Value>, bool) -> BoxedHandlerFuture + Send + Sync>;

#[derive(Debug, Clone, PartialEq)]
pub enum ControlFailure {
    Transport(String),
    Protocol(String),
    Remote(String),
    Closed,
}

impl std::fmt::Display for ControlFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Transport(message) | Self::Protocol(message) | Self::Remote(message) => {
                write!(f, "{message}")
            }
            Self::Closed => write!(f, "control channel closed"),
        }
    }
}

impl std::error::Error for ControlFailure {}

struct SharedControl {
    pending: Mutex<HashMap<u64, oneshot::Sender<Result<Value, ControlFailure>>>>,
    writer: Mutex<Box<dyn AsyncWrite + Unpin + Send>>,
    max_message_bytes: usize,
}

/// One endpoint of the program control channel. Incoming calls are dispatched
/// to the installed handler; calls with ids receive settlements, while event
/// calls invoke the same handler without a response.
pub struct BirpcControl {
    shared: Arc<SharedControl>,
    next_id: AtomicU64,
    reader_task: JoinHandle<()>,
}

impl BirpcControl {
    pub fn connect<T>(stream: T, max_message_bytes: usize, handler: BirpcHandler) -> Self
    where
        T: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    {
        let (mut reader, writer) = tokio::io::split(stream);
        let shared = Arc::new(SharedControl {
            pending: Mutex::new(HashMap::new()),
            writer: Mutex::new(Box::new(writer)),
            max_message_bytes,
        });
        let reader_shared = shared.clone();
        let reader_task = tokio::spawn(async move {
            let mut decoder = match RpcFrameDecoder::new(reader_shared.max_message_bytes) {
                Ok(decoder) => decoder,
                Err(_) => {
                    Self::close_pending(
                        &reader_shared,
                        ControlFailure::Protocol("invalid control message limit".into()),
                    )
                    .await;
                    return;
                }
            };
            let mut chunk = [0u8; 8192];
            loop {
                let count = match reader.read(&mut chunk).await {
                    Ok(0) => {
                        let failure = if decoder.finish().is_ok() {
                            ControlFailure::Closed
                        } else {
                            ControlFailure::Protocol("incomplete RPC message".into())
                        };
                        Self::close_pending(&reader_shared, failure).await;
                        break;
                    }
                    Ok(count) => count,
                    Err(error) => {
                        Self::close_pending(
                            &reader_shared,
                            ControlFailure::Transport(format!(
                                "control channel I/O failed: {error}"
                            )),
                        )
                        .await;
                        break;
                    }
                };
                let lines = match decoder.push(&chunk[..count]) {
                    Ok(lines) => lines,
                    Err(error) => {
                        let kind = if error.kind == RpcFailureKind::Io {
                            ControlFailure::Transport(error.message)
                        } else {
                            ControlFailure::Protocol(error.message)
                        };
                        Self::close_pending(&reader_shared, kind).await;
                        break;
                    }
                };
                for line in lines {
                    let message = match decode_birpc_message(&line) {
                        Ok(message) => message,
                        Err(error) => {
                            Self::close_pending(&reader_shared, ControlFailure::Protocol(error))
                                .await;
                            return;
                        }
                    };
                    match message {
                        BirpcMessage::Result { id, value } => {
                            if let Some(sender) = reader_shared.pending.lock().await.remove(&id) {
                                let _ = sender.send(Ok(value));
                            }
                        }
                        BirpcMessage::Rejection { id, message } => {
                            if let Some(sender) = reader_shared.pending.lock().await.remove(&id) {
                                let _ = sender.send(Err(ControlFailure::Remote(message)));
                            }
                        }
                        BirpcMessage::Call { id, method, args } => {
                            let response_shared = reader_shared.clone();
                            let response_handler = handler.clone();
                            tokio::spawn(async move {
                                let result = response_handler(method, args, false).await;
                                let message = match result {
                                    Ok(value) => encode_result(id, &value),
                                    Err(message) => encode_rejection(id, &message),
                                };
                                let _ = response_shared.write_message(&message).await;
                            });
                        }
                        BirpcMessage::Event { method, args } => {
                            let event_handler = handler.clone();
                            tokio::spawn(async move {
                                let _ = event_handler(method, args, true).await;
                            });
                        }
                    }
                }
            }
        });
        Self {
            shared,
            next_id: AtomicU64::new(1),
            reader_task,
        }
    }

    async fn close_pending(shared: &Arc<SharedControl>, failure: ControlFailure) {
        for (_, sender) in shared.pending.lock().await.drain() {
            let _ = sender.send(Err(failure.clone()));
        }
    }

    /// Invoke a remote method and await settlement.
    pub async fn call(&self, method: &str, args: &[Value]) -> Result<Value, ControlFailure> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (sender, receiver) = oneshot::channel();
        self.shared.pending.lock().await.insert(id, sender);
        let message = encode_call(id, method, args);
        if let Err(error) = self.shared.write_message(&message).await {
            self.shared.pending.lock().await.remove(&id);
            return Err(error);
        }
        receiver.await.unwrap_or(Err(ControlFailure::Closed))
    }

    /// Invoke a remote event method without a settlement response.
    pub async fn notify(&self, method: &str, args: &[Value]) -> Result<(), ControlFailure> {
        self.shared.write_message(&encode_event(method, args)).await
    }

    pub async fn close(self) {
        self.reader_task.abort();
    }
}

impl SharedControl {
    async fn write_message(&self, message: &Value) -> Result<(), ControlFailure> {
        let line = serialize_rpc_message(message)
            .map_err(|error| ControlFailure::Protocol(error.message))?;
        if line.len() > self.max_message_bytes {
            return Err(ControlFailure::Protocol(format!(
                "control output exceeds {} queued bytes",
                self.max_message_bytes
            )));
        }
        let mut writer = self.writer.lock().await;
        writer
            .write_all(line.as_bytes())
            .await
            .map_err(|error| ControlFailure::Transport(error.to_string()))?;
        writer
            .flush()
            .await
            .map_err(|error| ControlFailure::Transport(error.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn handler<F>(handler: F) -> BirpcHandler
    where
        F: Fn(String, Vec<Value>, bool) -> BoxedHandlerFuture + Send + Sync + 'static,
    {
        Arc::new(handler)
    }

    #[tokio::test]
    async fn endpoints_exchange_calls_and_events() {
        let (left_stream, right_stream) = tokio::io::duplex(8192);
        let events = Arc::new(Mutex::new(Vec::new()));
        let event_target = events.clone();
        let left = BirpcControl::connect(
            left_stream,
            4096,
            handler(move |_method, _args, _event| Box::pin(async { Ok(json!("left")) })),
        );
        let right = BirpcControl::connect(
            right_stream,
            4096,
            handler(move |method, args, event| {
                let event_target = event_target.clone();
                Box::pin(async move {
                    if event {
                        event_target.lock().await.push((method, args));
                        Ok(Value::Null)
                    } else if method == "run" {
                        Ok(json!({"received": args[1]["code"].clone()}))
                    } else {
                        Err("unknown".into())
                    }
                })
            }),
        );
        let result = left
            .call("run", &[json!("cwd"), json!({"code":"1+1"})])
            .await
            .unwrap();
        assert_eq!(result["received"], "1+1");
        left.notify("revoke", &[]).await.unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        assert_eq!(events.lock().await.len(), 1);
        left.close().await;
        right.close().await;
    }
}
