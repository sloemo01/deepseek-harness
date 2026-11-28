//! Client SourceBackend over the bounded browser source-catalog transport.

use dsh_prelude::async_trait;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use crate::units::u046a::cdp::RuntimeScript;
use crate::units::u046a::ids::{ClientSourceSessionId, RuntimeScriptKey};
use crate::units::u047b::realm::{BackendDisposer, RealmBackendResult, SourceBackend};
use crate::units::u047b::sources::{
    ClientScriptDescriptor, ClientSourceCommand, ClientSourceContentKind, ClientSourceResult,
};

use super::client_runtime::ClientScriptIdentity;
use super::realm_model::{ClientRuntimeTarget, ClientSourceRouterFacade};

#[derive(Clone, Debug)]
struct ClientScriptRoute {
    local_key: RuntimeScriptKey,
}

/// Presents one Client bundle catalog through the common read-only source model.
pub struct ClientSourceBackend {
    target: ClientRuntimeTarget,
    session_id: ClientSourceSessionId,
    router: Arc<dyn ClientSourceRouterFacade>,
    script_ids: Arc<ClientScriptIdentity>,
    scripts: Mutex<HashMap<RuntimeScriptKey, ClientScriptRoute>>,
    catalog: dsh_prelude::tokio::sync::Mutex<Option<RealmBackendResult<Vec<RuntimeScript>>>>,
    closed: AtomicBool,
}

impl ClientSourceBackend {
    pub fn new(
        target: ClientRuntimeTarget,
        session_id: ClientSourceSessionId,
        router: Arc<dyn ClientSourceRouterFacade>,
        script_ids: Arc<ClientScriptIdentity>,
    ) -> Self {
        Self {
            target,
            session_id,
            router,
            script_ids,
            scripts: Mutex::new(HashMap::new()),
            catalog: dsh_prelude::tokio::sync::Mutex::new(None),
            closed: AtomicBool::new(false),
        }
    }

    /// Reject pending reads owned by this DevTools connection.
    pub fn close(&self) {
        if self.closed.swap(true, Ordering::SeqCst) {
            return;
        }
        self.router
            .close_session(&self.target.source, &self.session_id);
        self.scripts
            .lock()
            .expect("client source route table poisoned")
            .clear();
    }

    async fn load_catalog(&self) -> RealmBackendResult<Vec<RuntimeScript>> {
        let result = self
            .router
            .request(
                &self.target.source,
                &self.session_id,
                ClientSourceCommand::ListScripts,
            )
            .await?;
        let scripts = match result {
            ClientSourceResult::ListScripts { scripts } => scripts,
            other => {
                return Err(format!(
                    "Client source returned {} for list-scripts",
                    client_source_result_op(&other)
                ));
            }
        };
        Ok(scripts.iter().map(|script| self.register(script)).collect())
    }

    fn register(&self, script: &ClientScriptDescriptor) -> RuntimeScript {
        let script_key = self.script_ids.to_runtime(script.script_key.clone());
        let descriptor = RuntimeScript {
            script_key: script_key.clone(),
            url: script.url.clone(),
            hash: script.hash.clone(),
            build_id: script.build_id.clone(),
            source_map_url: script.source_map_url.clone(),
            start_line: script.start_line,
            start_column: script.start_column,
            end_line: script.end_line,
            end_column: script.end_column,
            // CROSS-LANE: `u046a` currently types this CDP number as u64 while
            // TypeScript synthetic Client contexts are negative. Negative values stay
            // absent here so CDP projection uses the realm's exact synthetic-context
            // fallback instead of emitting a corrupt positive/zero id; the shared type
            // still must be widened by that lane for direct catalog consumers.
            execution_context_id: u64::try_from(self.target.context_id).ok(),
            is_module: script.is_module,
            length: script.length,
        };
        self.scripts
            .lock()
            .expect("client source route table poisoned")
            .insert(
                script_key,
                ClientScriptRoute {
                    local_key: script.script_key.clone(),
                },
            );
        descriptor
    }

    async fn route(&self, script_key: &RuntimeScriptKey) -> RealmBackendResult<ClientScriptRoute> {
        self.list_scripts().await?;
        self.scripts
            .lock()
            .expect("client source route table poisoned")
            .get(script_key)
            .cloned()
            .ok_or_else(|| "Client script is no longer available".to_owned())
    }

    async fn read(
        &self,
        script_key: RuntimeScriptKey,
        content: ClientSourceContentKind,
    ) -> RealmBackendResult<Option<String>> {
        let mut chunks: Vec<Vec<u8>> = Vec::new();
        let mut offset = 0_u64;
        loop {
            let result = self
                .router
                .request(
                    &self.target.source,
                    &self.session_id,
                    ClientSourceCommand::GetContentChunk {
                        script_key: script_key.clone(),
                        content,
                        offset,
                        max_bytes: self.router.chunk_bytes() as u64,
                    },
                )
                .await?;
            let chunk = match result {
                ClientSourceResult::GetContentChunkUnavailable { .. } => return Ok(None),
                ClientSourceResult::GetContentChunk {
                    offset: result_offset,
                    next_offset,
                    data,
                    eof,
                    ..
                } => (result_offset, next_offset, data, eof),
                other => {
                    return Err(format!(
                        "Client source returned {} for get-content-chunk",
                        client_source_result_op(&other)
                    ));
                }
            };
            let (_result_offset, next_offset, data, eof) = chunk;
            let bytes = decode_base64(&data)
                .ok_or_else(|| "Client source returned an invalid content chunk".to_owned())?;
            if bytes.len() > self.router.chunk_bytes()
                || next_offset != offset + bytes.len() as u64
                || (!eof && next_offset == offset)
                || next_offset > self.router.max_content_bytes() as u64
            {
                return Err("Client source returned an invalid content chunk".to_owned());
            }
            chunks.push(bytes);
            offset = next_offset;
            if eof {
                break;
            }
        }
        let total = chunks.iter().map(Vec::len).sum();
        let mut combined = Vec::with_capacity(total);
        for chunk in chunks {
            combined.extend_from_slice(&chunk);
        }
        String::from_utf8(combined)
            .map(Some)
            .map_err(|_| "The encoded data was not valid.".to_owned())
    }
}

#[async_trait]
impl SourceBackend for ClientSourceBackend {
    async fn list_scripts(&self) -> RealmBackendResult<Vec<RuntimeScript>> {
        if self.closed.load(Ordering::SeqCst) {
            return Err("Client source session is closed".to_owned());
        }
        let mut catalog = self.catalog.lock().await;
        if let Some(cached) = &*catalog {
            return cached.clone();
        }
        let loaded = self.load_catalog().await;
        *catalog = Some(loaded.clone());
        loaded
    }

    async fn get_script_source(&self, script_key: &RuntimeScriptKey) -> RealmBackendResult<String> {
        let route = self.route(script_key).await?;
        self.read(route.local_key, ClientSourceContentKind::Source)
            .await?
            .ok_or_else(|| "Client script source is unavailable".to_owned())
    }

    async fn get_source_map(
        &self,
        script_key: &RuntimeScriptKey,
    ) -> RealmBackendResult<Option<String>> {
        let route = self.route(script_key).await?;
        self.read(route.local_key, ClientSourceContentKind::SourceMap)
            .await
    }

    fn subscribe(&self, _listener: Box<dyn Fn(RuntimeScript) + Send + Sync>) -> BackendDisposer {
        Box::new(|| {})
    }
}

fn client_source_result_op(result: &ClientSourceResult) -> &'static str {
    result.op()
}

/// Decode the exact base64 grammar accepted by the wire codec. The router should already
/// have validated it; this strict decoder protects direct facade implementors too.
pub fn decode_base64(value: &str) -> Option<Vec<u8>> {
    if !crate::units::u047b::sources::is_base64(value) {
        return None;
    }
    let mut output = Vec::with_capacity(value.len() / 4 * 3);
    for group in value.as_bytes().chunks(4) {
        if group.is_empty() {
            break;
        }
        let mut word = 0_u32;
        let mut padding = 0_usize;
        for (index, byte) in group.iter().enumerate() {
            let digit = match byte {
                b'A'..=b'Z' => u32::from(*byte - b'A'),
                b'a'..=b'z' => u32::from(*byte - b'a') + 26,
                b'0'..=b'9' => u32::from(*byte - b'0') + 52,
                b'+' => 62,
                b'/' => 63,
                b'=' => {
                    padding += 1;
                    0
                }
                _ => return None,
            };
            word |= digit << (18 - index * 6);
        }
        output.push(((word >> 16) & 0xff) as u8);
        if padding < 2 {
            output.push(((word >> 8) & 0xff) as u8);
        }
        if padding < 1 {
            output.push((word & 0xff) as u8);
        }
    }
    Some(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_exact_base64() {
        assert_eq!(decode_base64("YWJj"), Some(b"abc".to_vec()));
        assert_eq!(decode_base64("YWI="), Some(b"ab".to_vec()));
        assert_eq!(decode_base64("YQ=="), Some(b"a".to_vec()));
        assert_eq!(decode_base64(""), Some(Vec::new()));
        assert_eq!(decode_base64("!!!!"), None);
    }
}
