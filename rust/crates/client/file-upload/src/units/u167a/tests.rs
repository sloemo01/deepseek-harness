//! Focused behavior tests mirroring the TypeScript oracle specs.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use bytes::Bytes;
use futures::StreamExt;
use serde_json::json;

use super::client::{
    FileUploadBody, FileUploadClientError, FileUploadRemoteFacade, FileUploadRequest,
    FileUploadResponse, FileUploadRuntime, FileUploadTransport, UploadData, encode_query,
    parse_file_upload_response, parse_image_upload_response,
};
use super::error::{CancellationToken, RemoteError, StoreFailure};
use super::host::{
    AgentFacade, AgentRegistryFacade, AgentResolver, AttachmentFacade, FileUploads,
    SaveFileStreamAttachment, UploadImageStreamRequest, UploadStreamRequest,
};
use super::http::{UploadHttpRequest, handle_file_upload_http};
use super::stream::{byte_stream_from_bytes, byte_stream_from_chunks};
use super::types::*;

struct TestAgent {
    session_id: SessionId,
    key: super::host::SessionKey,
    subagent: bool,
}

impl AgentFacade for TestAgent {
    fn session_id(&self) -> SessionId {
        self.session_id.clone()
    }

    fn session_key(&self) -> super::host::SessionKey {
        self.key.clone()
    }

    fn is_subagent(&self) -> bool {
        self.subagent
    }
}

#[derive(Default)]
struct TestRegistry {
    agents: Mutex<HashMap<String, Arc<dyn AgentFacade>>>,
}

impl TestRegistry {
    fn install(&self, agent: Arc<dyn AgentFacade>) {
        self.agents
            .lock()
            .unwrap()
            .insert(agent.session_id().to_string(), agent);
    }

    fn remove(&self, session_id: &SessionId) {
        self.agents.lock().unwrap().remove(session_id.as_str());
    }
}

impl AgentRegistryFacade for TestRegistry {
    fn get(&self, session_id: &SessionId) -> Option<Arc<dyn AgentFacade>> {
        self.agents
            .lock()
            .unwrap()
            .get(session_id.as_str())
            .cloned()
    }
}

struct TestAttachments {
    limits: ImageAttachmentLimits,
    encoded: Mutex<Vec<(String, Option<String>)>>,
    streamed: Mutex<Vec<(u64, Option<String>)>>,
    images: Mutex<Vec<SaveImageAttachment>>,
}

impl TestAttachments {
    fn new() -> Self {
        Self {
            limits: ImageAttachmentLimits {
                max_image_bytes: 4,
                max_images_per_message: 2,
                max_message_image_bytes: 8,
                max_image_pixels: 64,
                max_image_dimension: 8,
                media_types: vec![ImageMediaType::Png],
            },
            encoded: Mutex::new(Vec::new()),
            streamed: Mutex::new(Vec::new()),
            images: Mutex::new(Vec::new()),
        }
    }
}

#[async_trait]
impl AttachmentFacade for TestAttachments {
    fn image_limits(&self) -> ImageAttachmentLimits {
        self.limits.clone()
    }

    async fn admit_encoded_file(
        &self,
        data: String,
        name: Option<String>,
    ) -> Result<FileAttachmentRef, StoreFailure> {
        self.encoded.lock().unwrap().push((data, name.clone()));
        Ok(FileAttachmentRef {
            attachment_id: AttachmentId::new("sha256:cd"),
            name: name.unwrap_or_else(|| "file".to_owned()),
            bytes: 3,
        })
    }

    async fn save_file_stream(
        &self,
        request: SaveFileStreamAttachment,
    ) -> Result<FileAttachmentRef, StoreFailure> {
        let mut data = request.data;
        let mut bytes = 0_u64;
        while let Some(chunk) = data.next().await {
            bytes += chunk.map_err(StoreFailure::internal)?.len() as u64;
        }
        self.streamed
            .lock()
            .unwrap()
            .push((bytes, request.name.clone()));
        Ok(FileAttachmentRef {
            attachment_id: AttachmentId::new("sha256:ef"),
            name: request.name.unwrap_or_else(|| "file".to_owned()),
            bytes,
        })
    }

    async fn save_images(
        &self,
        inputs: Vec<SaveImageAttachment>,
    ) -> Result<Vec<ImageAttachmentRef>, StoreFailure> {
        self.images.lock().unwrap().extend(inputs.clone());
        Ok(inputs
            .into_iter()
            .map(|input| ImageAttachmentRef {
                attachment_id: AttachmentId::new("sha256:ab"),
                media_type: input.media_type,
                bytes: input.data.len() as u64,
                width: 1,
                height: 1,
                name: input.name,
                original_dimensions: None,
            })
            .collect())
    }
}

fn harness() -> (
    FileUploads,
    Arc<dyn AgentFacade>,
    Arc<TestAttachments>,
    Arc<TestRegistry>,
) {
    let session_id = SessionId::new("s1");
    let agent: Arc<dyn AgentFacade> = Arc::new(TestAgent {
        session_id: session_id.clone(),
        key: super::host::SessionKey("session-object-1".to_owned()),
        subagent: false,
    });
    let registry = Arc::new(TestRegistry::default());
    registry.install(agent.clone());
    let attachments = Arc::new(TestAttachments::new());
    (
        FileUploads::new(attachments.clone(), registry.clone()),
        agent,
        attachments,
        registry,
    )
}

#[tokio::test]
async fn host_stages_binds_commits_and_retires_receipts() {
    let (uploads, agent, attachments, _) = harness();
    let value = uploads
        .upload_stream(UploadStreamRequest {
            session_id: SessionId::new("s1"),
            data: byte_stream_from_chunks(vec![
                Bytes::from_static(&[1, 2]),
                Bytes::from_static(&[3]),
            ]),
            signal: None,
            name: Some("notes.pdf".to_owned()),
        })
        .await
        .unwrap();
    assert_eq!(value.file.bytes, 3);
    assert_eq!(value.file.name, "notes.pdf");
    assert_eq!(
        attachments.streamed.lock().unwrap().as_slice(),
        &[(3, Some("notes.pdf".to_owned()))]
    );
    assert_eq!(
        uploads.resolve(&agent, &value.receipt_id),
        Some(StagedAttachment::File {
            attachment: value.file.clone(),
        })
    );

    let binding = uploads
        .bind_prompt(&agent, &[value.receipt_id.clone()], "req-1")
        .unwrap();
    binding.commit();
    uploads.retire_prompt(&agent, "other");
    assert!(uploads.resolve(&agent, &value.receipt_id).is_some());
    uploads.retire_prompt(&agent, "req-1");
    assert!(uploads.resolve(&agent, &value.receipt_id).is_none());
}

#[tokio::test]
async fn dropped_prompt_binding_restores_an_unbound_receipt() {
    let (uploads, agent, _, _) = harness();
    let value = uploads
        .upload(
            agent.clone(),
            EncodedFileUploadRequest {
                data: "AAAA".to_owned(),
                name: None,
            },
            None,
        )
        .await
        .unwrap();
    {
        let _binding = uploads
            .bind_prompt(&agent, &[value.receipt_id.clone()], "req-1")
            .unwrap();
    }
    uploads.retire_prompt(&agent, "req-1");
    assert_eq!(
        uploads.resolve(&agent, &value.receipt_id),
        Some(StagedAttachment::File {
            attachment: value.file,
        })
    );
}

#[tokio::test]
async fn image_upload_enforces_type_and_smaller_byte_limit() {
    let (uploads, _, attachments, _) = harness();
    let rejected = uploads
        .upload_image_stream(UploadImageStreamRequest {
            session_id: SessionId::new("s1"),
            data: byte_stream_from_bytes(Bytes::from_static(&[1])),
            media_type: "image/bmp".to_owned(),
            signal: None,
            name: None,
        })
        .await
        .unwrap_err();
    let remote = rejected.remote_error().unwrap();
    assert_eq!(remote.code, "session/attachment-invalid");
    assert_eq!(remote.details["reason"], "UNSUPPORTED_IMAGE_TYPE");
    assert!(attachments.images.lock().unwrap().is_empty());

    let too_large = uploads
        .upload_image_stream(UploadImageStreamRequest {
            session_id: SessionId::new("s1"),
            data: byte_stream_from_chunks(vec![
                Bytes::from_static(&[1, 2, 3]),
                Bytes::from_static(&[4, 5]),
            ]),
            media_type: "image/png".to_owned(),
            signal: None,
            name: None,
        })
        .await
        .unwrap_err();
    assert_eq!(
        too_large.remote_error().unwrap().details["reason"],
        "IMAGE_TOO_LARGE"
    );
    assert!(attachments.images.lock().unwrap().is_empty());

    let image = uploads
        .upload_image_stream(UploadImageStreamRequest {
            session_id: SessionId::new("s1"),
            data: byte_stream_from_chunks(vec![
                Bytes::from_static(&[1, 2]),
                Bytes::from_static(&[3, 4]),
            ]),
            media_type: "image/png".to_owned(),
            signal: None,
            name: Some("shot.png".to_owned()),
        })
        .await
        .unwrap();
    assert_eq!(image.image.bytes, 4);
    assert_eq!(image.image.media_type, ImageMediaType::Png);
    assert_eq!(
        attachments.images.lock().unwrap()[0].data,
        Bytes::from_static(&[1, 2, 3, 4])
    );
}

#[tokio::test]
async fn subagent_uploads_are_rejected_before_storage() {
    let (uploads, agent, attachments, _) = harness();
    let subagent: Arc<dyn AgentFacade> = Arc::new(TestAgent {
        session_id: SessionId::new("s1"),
        key: agent.session_key(),
        subagent: true,
    });
    let error = uploads
        .upload(
            subagent,
            EncodedFileUploadRequest {
                data: "AAAA".to_owned(),
                name: None,
            },
            None,
        )
        .await
        .unwrap_err();
    assert_eq!(
        error.remote_error().unwrap().code,
        "subagent/attachment-invalid"
    );
    assert!(attachments.encoded.lock().unwrap().is_empty());
}

#[tokio::test]
async fn http_route_validates_and_serializes_file_results() {
    let (uploads, _, _, _) = harness();
    let wrong_method = handle_file_upload_http(
        &uploads,
        UploadHttpRequest::new(
            "GET",
            reqwest::Url::parse("http://host/api/session/uploadFileBinary").unwrap(),
            super::stream::empty_byte_stream(),
        ),
    )
    .await;
    assert_eq!(wrong_method.status, 405);
    assert_eq!(wrong_method.headers["allow"], "POST");

    let response = handle_file_upload_http(
        &uploads,
        UploadHttpRequest::new(
            "POST",
            reqwest::Url::parse(
                "http://host/api/session/uploadFileBinary?sessionId=s1&name=large+%26+final.bin",
            )
            .unwrap(),
            byte_stream_from_bytes(Bytes::from_static(&[1, 2, 3])),
        )
        .header("content-type", "application/octet-stream; charset=binary"),
    )
    .await;
    assert_eq!(response.status, 200);
    assert_eq!(
        response.headers["content-type"],
        "application/json; charset=utf-8"
    );
    assert_eq!(response.headers["cache-control"], "no-store");
    let body: serde_json::Value = serde_json::from_str(&response.body).unwrap();
    assert_eq!(body["ok"], true);
    assert_eq!(body["value"]["file"]["name"], "large & final.bin");
    assert_eq!(body["value"]["file"]["bytes"], 3);
    assert!(!body["value"]["receiptId"].as_str().unwrap().is_empty());
}

struct TestAgentResolver {
    registry: Arc<TestRegistry>,
    agent: Arc<dyn AgentFacade>,
    calls: Mutex<Vec<SessionId>>,
}

#[async_trait]
impl AgentResolver for TestAgentResolver {
    async fn resolve(
        &self,
        session_id: SessionId,
    ) -> Result<Arc<dyn AgentFacade>, super::host::HostUploadError> {
        self.calls.lock().unwrap().push(session_id);
        self.registry.install(self.agent.clone());
        Ok(self.agent.clone())
    }
}

#[tokio::test]
async fn cold_agent_resolver_is_singular_and_released_by_drop() {
    let (uploads, agent, _, registry) = harness();
    registry.remove(&SessionId::new("s1"));
    let missing = uploads
        .upload_stream(UploadStreamRequest {
            session_id: SessionId::new("s1"),
            data: super::stream::empty_byte_stream(),
            signal: None,
            name: None,
        })
        .await
        .unwrap_err();
    assert_eq!(missing.remote_error().unwrap().code, "session/not-found");

    let resolver = Arc::new(TestAgentResolver {
        registry: registry.clone(),
        agent: agent.clone(),
        calls: Mutex::new(Vec::new()),
    });
    let registration = uploads.register_agent_resolver(resolver.clone()).unwrap();
    assert!(uploads.register_agent_resolver(resolver.clone()).is_err());
    let uploaded = uploads
        .upload_stream(UploadStreamRequest {
            session_id: SessionId::new("s1"),
            data: byte_stream_from_bytes(Bytes::from_static(&[1])),
            signal: None,
            name: None,
        })
        .await
        .unwrap();
    assert_eq!(uploaded.file.bytes, 1);
    assert_eq!(resolver.calls.lock().unwrap().len(), 1);
    drop(registration);

    registry.remove(&SessionId::new("s1"));
    let missing_again = uploads
        .upload_stream(UploadStreamRequest {
            session_id: SessionId::new("s1"),
            data: super::stream::empty_byte_stream(),
            signal: None,
            name: None,
        })
        .await
        .unwrap_err();
    assert_eq!(
        missing_again.remote_error().unwrap().code,
        "session/not-found"
    );
}

#[tokio::test]
async fn receipts_are_isolated_by_session_object_and_retired_by_string_rpc_events() {
    let (uploads, agent, _, _) = harness();
    let other: Arc<dyn AgentFacade> = Arc::new(TestAgent {
        session_id: SessionId::new("s1"),
        key: super::host::SessionKey("session-object-2".to_owned()),
        subagent: false,
    });
    let uploaded = uploads
        .upload(
            agent.clone(),
            EncodedFileUploadRequest {
                data: "AAAA".to_owned(),
                name: None,
            },
            None,
        )
        .await
        .unwrap();
    assert!(uploads.resolve(&other, &uploaded.receipt_id).is_none());
    assert!(
        uploads
            .bind_prompt(&other, &[uploaded.receipt_id.clone()], "other")
            .is_err()
    );

    uploads
        .bind_prompt(&agent, &[uploaded.receipt_id.clone()], "req-1")
        .unwrap()
        .commit();
    uploads.observe_session_event_value(
        &agent.session_key(),
        &json!({"type":"user/message","data":{"source":{"kind":"user","rpcId":1}}}),
    );
    assert!(uploads.resolve(&agent, &uploaded.receipt_id).is_some());
    uploads.observe_session_event_value(
        &agent.session_key(),
        &json!({"type":"user/message","data":{"source":{"kind":"user","rpcId":"req-1"}}}),
    );
    assert!(uploads.resolve(&agent, &uploaded.receipt_id).is_none());
}

#[tokio::test]
async fn cancellation_waiter_cannot_miss_a_racing_cancel() {
    let token = CancellationToken::new();
    let waiting = tokio::spawn({
        let token = token.clone();
        async move { token.cancelled().await }
    });
    tokio::task::yield_now().await;
    token.cancel();
    tokio::time::timeout(std::time::Duration::from_secs(1), waiting)
        .await
        .unwrap()
        .unwrap();
}

struct RecordingTransport {
    response_status: u16,
    response_body: String,
    requests: Mutex<Vec<(String, BTreeMap<String, String>, u64)>>,
}

#[async_trait]
impl FileUploadTransport for RecordingTransport {
    async fn post(
        &self,
        request: FileUploadRequest,
    ) -> Result<FileUploadResponse, FileUploadClientError> {
        let mut bytes = 0_u64;
        match request.body {
            FileUploadBody::Blob(body) => bytes = body.len() as u64,
            FileUploadBody::Stream(mut stream) => {
                while let Some(chunk) = stream.next().await {
                    bytes += chunk.map_err(FileUploadClientError::transport)?.len() as u64;
                }
            }
        }
        self.requests
            .lock()
            .unwrap()
            .push((request.path, request.headers, bytes));
        Ok(FileUploadResponse {
            status: self.response_status,
            body: self.response_body.clone(),
        })
    }
}

struct RecordingRemote {
    calls: Mutex<Vec<(SessionId, EncodedFileUploadRequest)>>,
}

#[async_trait]
impl FileUploadRemoteFacade for RecordingRemote {
    async fn upload(
        &self,
        session_id: SessionId,
        request: EncodedFileUploadRequest,
        signal: Option<CancellationToken>,
    ) -> Result<FileUploadValue, RemoteError> {
        assert!(signal.is_none());
        self.calls.lock().unwrap().push((session_id, request));
        Ok(FileUploadValue {
            receipt_id: FileUploadReceiptId::new("remote-receipt"),
            file: FileAttachmentRef {
                attachment_id: AttachmentId::new("remote-file"),
                name: "bytes.bin".to_owned(),
                bytes: 3,
            },
        })
    }
}

#[tokio::test]
async fn client_uses_remote_for_exact_bytes_and_raw_route_for_blobs() {
    let remote = Arc::new(RecordingRemote {
        calls: Mutex::new(Vec::new()),
    });
    let transport = Arc::new(RecordingTransport {
        response_status: 200,
        response_body: json!({
            "ok": true,
            "value": {
                "receiptId": "receipt-1",
                "file": { "attachmentId": "file-1", "name": "notes & refs.pdf", "bytes": 4 }
            }
        })
        .to_string(),
        requests: Mutex::new(Vec::new()),
    });
    let runtime = FileUploadRuntime::new(remote.clone(), transport.clone());
    let exact = runtime
        .upload(
            SessionId::new("s1"),
            UploadData::ExactBytes(Bytes::from_static(&[0, 0, 0])),
            Some("bytes.bin".to_owned()),
            None,
            None,
        )
        .await
        .unwrap();
    assert!(exact.is_ok());
    assert_eq!(remote.calls.lock().unwrap()[0].1.data, "AAAA");

    let raw = runtime
        .upload(
            SessionId::new("s1"),
            UploadData::Blob(Bytes::from_static(b"data")),
            Some("notes & refs.pdf".to_owned()),
            None,
            None,
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(raw.receipt_id.as_str(), "receipt-1");
    let requests = transport.requests.lock().unwrap();
    assert_eq!(
        requests[0].0,
        "api/session/uploadFileBinary?sessionId=s1&name=notes+%26+refs.pdf"
    );
    assert_eq!(requests[0].1["content-type"], "application/octet-stream");
    assert_eq!(requests[0].2, 4);
}

#[test]
fn query_encoding_and_receipt_parsing_match_the_wire() {
    assert_eq!(
        encode_query(&[
            ("sessionId".to_owned(), "s 1".to_owned()),
            ("mediaType".to_owned(), "image/png".to_owned()),
        ]),
        "sessionId=s+1&mediaType=image%2Fpng"
    );

    let file = parse_file_upload_response(
        &json!({
            "ok": true,
            "value": {
                "receiptId": "r",
                "file": { "attachmentId": "a", "name": "x", "bytes": 1 }
            }
        })
        .to_string(),
    )
    .unwrap()
    .unwrap();
    assert_eq!(file.file.bytes, 1);

    let image = parse_image_upload_response(
        &json!({
            "ok": true,
            "value": {
                "receiptId": "r",
                "image": {
                    "attachmentId": "i", "mediaType": "image/png", "bytes": 1,
                    "width": 2, "height": 3,
                    "originalDimensions": { "width": 4, "height": 5 }
                }
            }
        })
        .to_string(),
    )
    .unwrap()
    .unwrap();
    assert_eq!(image.image.original_dimensions.unwrap().width, 4);

    assert!(
        parse_image_upload_response(
            &json!({"ok": true, "value": {"receiptId":"r", "image": {"attachmentId":"i", "mediaType":"image/bmp", "bytes":1, "width":1, "height":1}}}).to_string()
        )
        .unwrap_err()
        .to_string()
        .contains("invalid image receipt")
    );
}
