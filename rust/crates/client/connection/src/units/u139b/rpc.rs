//! Browser caller semantics for generic Connection unary RPC channels.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::pin::Pin;
use std::sync::Arc;

use async_trait::async_trait;
use futures::Stream;
use serde_json::Value;

use crate::units::u139a::ConnectionRpcFailure;

use super::random_uuid::random_uuid;
use super::signal::ClientAbortSignal;

/// Native representation of a decoded JavaScript value. `Bytes` is the exact
/// counterpart of a `Uint8Array` reconstructed from a multipart response;
/// serde_json has no binary leaf, so this enum is intentionally explicit.
#[derive(Clone, Debug, PartialEq)]
pub enum ClientValue {
    Null,
    Bool(bool),
    Number(serde_json::Number),
    String(String),
    Array(Vec<ClientValue>),
    Object(BTreeMap<String, ClientValue>),
    Bytes(Vec<u8>),
}

impl ClientValue {
    pub fn from_json(value: &Value) -> Self {
        match value {
            Value::Null => Self::Null,
            Value::Bool(value) => Self::Bool(*value),
            Value::Number(value) => Self::Number(value.clone()),
            Value::String(value) => Self::String(value.clone()),
            Value::Array(values) => Self::Array(values.iter().map(Self::from_json).collect()),
            Value::Object(values) => Self::Object(
                values
                    .iter()
                    .map(|(key, value)| (key.clone(), Self::from_json(value)))
                    .collect(),
            ),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum ClientRpcResult {
    Ok { value: ClientValue },
    Err { error: ConnectionRpcFailure },
}

impl ClientRpcResult {
    pub fn is_ok(&self) -> bool {
        matches!(self, Self::Ok { .. })
    }
}

#[derive(Clone, Debug)]
pub struct RpcRequestInit {
    pub method: String,
    pub headers: BTreeMap<String, String>,
    pub body: String,
    pub signal: Option<ClientAbortSignal>,
}

/// Transport-neutral Fetch response consumed by the RPC caller.
#[derive(Clone, Debug)]
pub struct RpcTransportResponse {
    pub status: u16,
    pub headers: HashMap<String, String>,
    pub body: Vec<u8>,
}

impl RpcTransportResponse {
    pub fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .get(&name.to_ascii_lowercase())
            .map(String::as_str)
    }
}

/// Transport hook with the same responsibility as the browser `fetch` input.
#[async_trait]
pub trait RpcFetch: Send + Sync {
    async fn fetch(
        &self,
        input: &str,
        init: RpcRequestInit,
    ) -> Result<RpcTransportResponse, String>;
}

pub type ClientItemStream = Pin<Box<dyn Stream<Item = ClientValue> + Send>>;

/// Worker-local opener for decoded Gateway Remote streams.
pub trait RpcStreamOpen: Send + Sync {
    fn open_stream(
        &self,
        endpoint: &str,
        payload: ClientValue,
        signal: ClientAbortSignal,
        uplink: Option<ClientItemStream>,
    ) -> ClientItemStream;
}

/// Generic logical RPC caller owned by Connection.
#[async_trait]
pub trait ClientConnectionRpc: Send + Sync {
    async fn call(
        &self,
        channel: &str,
        endpoint: &str,
        payload: ClientValue,
        signal: Option<ClientAbortSignal>,
    ) -> Result<ClientRpcResult, String>;

    fn open(
        &self,
        channel: &str,
        endpoint: &str,
        payload: ClientValue,
        signal: ClientAbortSignal,
        uplink: Option<ClientItemStream>,
    ) -> Result<ClientItemStream, String> {
        let _ = (channel, endpoint, payload, signal, uplink);
        Err("connection: stream carrier is not available".to_owned())
    }
}

struct UnsupportedFetch;

#[async_trait]
impl RpcFetch for UnsupportedFetch {
    async fn fetch(
        &self,
        _input: &str,
        _init: RpcRequestInit,
    ) -> Result<RpcTransportResponse, String> {
        Err("connection: native RPC carrier requires an explicit fetch transport".to_owned())
    }
}

/// reqwest-backed production carrier. `base_url` performs the duty of the
/// browser document base, which does not exist in a native process.
pub struct ReqwestRpcFetch {
    client: reqwest::Client,
    base_url: Option<String>,
}

impl ReqwestRpcFetch {
    pub fn new(base_url: impl Into<Option<String>>) -> Self {
        Self {
            client: reqwest::Client::new(),
            base_url: base_url.into(),
        }
    }
}

#[async_trait]
impl RpcFetch for ReqwestRpcFetch {
    async fn fetch(
        &self,
        input: &str,
        init: RpcRequestInit,
    ) -> Result<RpcTransportResponse, String> {
        let url = if input.starts_with("http://") || input.starts_with("https://") {
            input.to_owned()
        } else {
            let Some(base) = &self.base_url else {
                return Err("connection: native RPC carrier requires a base URL".to_owned());
            };
            join_url(base, input)?
        };
        let method = match init.method.as_str() {
            "POST" => reqwest::Method::POST,
            "GET" => reqwest::Method::GET,
            "HEAD" => reqwest::Method::HEAD,
            other => return Err(format!("connection: unsupported fetch method {other}")),
        };
        let mut request = self.client.request(method, url).body(init.body);
        for (name, value) in init.headers {
            request = request.header(name, value);
        }
        let send = request.send();
        tokio::pin!(send);
        let response = if let Some(signal) = init.signal {
            tokio::select! {
                response = &mut send => response.map_err(|error| error.to_string())?,
                () = signal.aborted() => return Err(match signal.reason() {
                    Some(reason) => reason,
                    None => "connection operation aborted".to_owned(),
                }),
            }
        } else {
            send.await.map_err(|error| error.to_string())?
        };
        let status = response.status().as_u16();
        let headers = response
            .headers()
            .iter()
            .filter_map(|(name, value)| {
                value
                    .to_str()
                    .ok()
                    .map(|value| (name.as_str().to_ascii_lowercase(), value.to_owned()))
            })
            .collect();
        let body = response
            .bytes()
            .await
            .map_err(|error| error.to_string())?
            .to_vec();
        Ok(RpcTransportResponse {
            status,
            headers,
            body,
        })
    }
}

fn join_url(base: &str, relative: &str) -> Result<String, String> {
    reqwest::Url::parse(base)
        .and_then(|base| base.join(relative))
        .map(|url| url.to_string())
        .map_err(|error| error.to_string())
}

struct WebConnectionRpc {
    fetch: Arc<dyn RpcFetch>,
    open_stream: Option<Arc<dyn RpcStreamOpen>>,
}

/// Create the browser-backed generic RPC caller semantics over an explicit
/// native transport hook.
pub fn create_web_connection_rpc(
    do_fetch: Option<Arc<dyn RpcFetch>>,
    open_stream: Option<Arc<dyn RpcStreamOpen>>,
) -> Arc<dyn ClientConnectionRpc> {
    Arc::new(WebConnectionRpc {
        fetch: do_fetch.unwrap_or_else(|| Arc::new(UnsupportedFetch)),
        open_stream,
    })
}

#[async_trait]
impl ClientConnectionRpc for WebConnectionRpc {
    async fn call(
        &self,
        channel: &str,
        endpoint: &str,
        payload: ClientValue,
        signal: Option<ClientAbortSignal>,
    ) -> Result<ClientRpcResult, String> {
        assert_target(channel, endpoint)?;
        let rpc_id = random_uuid();
        let payload_json = client_value_to_json(&payload);
        let message = serde_json::json!({
            "type": "client-request",
            "rpcId": rpc_id,
            "method": endpoint,
            "payload": payload_json,
        });
        let route = format!("{channel}/{endpoint}")
            .trim_start_matches('/')
            .to_owned();
        let mut headers = BTreeMap::new();
        headers.insert("content-type".to_owned(), "application/json".to_owned());
        let response = self
            .fetch
            .fetch(
                &route,
                RpcRequestInit {
                    method: "POST".to_owned(),
                    headers,
                    body: serde_json::to_string(&message)
                        .expect("request serialization is infallible"),
                    signal: signal.clone(),
                },
            )
            .await?;
        if !response.ok() {
            return Err(format!(
                "transport failure for {channel}/{endpoint}: HTTP {}",
                response.status
            ));
        }
        let media_type = response
            .header("content-type")
            .and_then(|value| value.split(';').next())
            .map(str::trim)
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        let full = if media_type == "multipart/form-data" {
            parse_binary_response(&response)?
        } else {
            let json: Value = serde_json::from_slice(&response.body)
                .map_err(|_| "connection: invalid server-response envelope".to_owned())?;
            parse_connection_response(&json)?
        };
        if signal.as_ref().is_some_and(ClientAbortSignal::is_aborted) {
            return Err("connection operation aborted".to_owned());
        }
        if full.rpc_id != rpc_id {
            return Err(format!(
                "rpcId mismatch for {endpoint}: sent {rpc_id}, got {}",
                full.rpc_id
            ));
        }
        Ok(full.result)
    }

    fn open(
        &self,
        channel: &str,
        endpoint: &str,
        payload: ClientValue,
        signal: ClientAbortSignal,
        uplink: Option<ClientItemStream>,
    ) -> Result<ClientItemStream, String> {
        assert_target(channel, endpoint)?;
        if channel != "/api" {
            return Err(format!(
                "connection: worker-local streams require the /api channel, got {}",
                serde_json::to_string(channel).expect("string serialization is infallible")
            ));
        }
        let Some(open_stream) = &self.open_stream else {
            return Err("connection: stream carrier is not available".to_owned());
        };
        Ok(open_stream.open_stream(endpoint, payload, signal, uplink))
    }
}

fn client_value_to_json(value: &ClientValue) -> Value {
    match value {
        ClientValue::Null => Value::Null,
        ClientValue::Bool(value) => Value::Bool(*value),
        ClientValue::Number(value) => Value::Number(value.clone()),
        ClientValue::String(value) => Value::String(value.clone()),
        ClientValue::Array(values) => {
            Value::Array(values.iter().map(client_value_to_json).collect())
        }
        ClientValue::Object(values) => Value::Object(
            values
                .iter()
                .map(|(key, value)| (key.clone(), client_value_to_json(value)))
                .collect(),
        ),
        // JavaScript serializes typed arrays as their numeric-keyed object view.
        ClientValue::Bytes(bytes) => Value::Object(
            bytes
                .iter()
                .enumerate()
                .map(|(index, byte)| (index.to_string(), Value::from(*byte)))
                .collect(),
        ),
    }
}

#[derive(Debug)]
pub struct ParsedConnectionResponse {
    pub rpc_id: String,
    pub result: ClientRpcResult,
}

fn is_record(value: &Value) -> bool {
    value.is_object()
}

/// Validate one full server-response envelope without accepting structural drift.
pub fn parse_connection_response(value: &Value) -> Result<ParsedConnectionResponse, String> {
    if !is_record(value)
        || value.get("type").and_then(Value::as_str) != Some("server-response")
        || value.get("rpcId").and_then(Value::as_str).is_none()
    {
        return Err("connection: invalid server-response envelope".to_owned());
    }
    let rpc_id = value
        .get("rpcId")
        .and_then(Value::as_str)
        .expect("validated rpcId")
        .to_owned();
    let result = value
        .get("result")
        .ok_or_else(|| "connection: invalid server-response result".to_owned())?;
    if !is_record(result) {
        return Err("connection: invalid server-response result".to_owned());
    }
    if result.get("ok").and_then(Value::as_bool) == Some(true) {
        return Ok(ParsedConnectionResponse {
            rpc_id,
            result: ClientRpcResult::Ok {
                value: result
                    .get("value")
                    .map(ClientValue::from_json)
                    .unwrap_or(ClientValue::Null),
            },
        });
    }
    if result.get("ok").and_then(Value::as_bool) != Some(false) {
        return Err("connection: invalid server-response result".to_owned());
    }
    let error = result
        .get("error")
        .filter(|error| is_record(error))
        .ok_or_else(|| "connection: invalid server-response result".to_owned())?;
    let code = error.get("code").and_then(Value::as_str);
    let message = error.get("message").and_then(Value::as_str);
    let details = error.get("details").filter(|details| is_record(details));
    let (Some(code), Some(message), Some(details)) = (code, message, details) else {
        return Err("connection: invalid server-response failure".to_owned());
    };
    let details = details
        .as_object()
        .expect("validated object")
        .iter()
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    Ok(ParsedConnectionResponse {
        rpc_id,
        result: ClientRpcResult::Err {
            error: ConnectionRpcFailure {
                code: code.to_owned(),
                message: message.to_owned(),
                details,
            },
        },
    })
}

/// Parse a multipart/form-data response and reconstruct every bytes attachment
/// at its validated `null` placeholder.
pub fn parse_binary_response(
    response: &RpcTransportResponse,
) -> Result<ParsedConnectionResponse, String> {
    let content_type = response
        .header("content-type")
        .ok_or_else(|| "connection: invalid binary response fields".to_owned())?;
    let boundary = content_type
        .split(';')
        .filter_map(|part| part.trim().strip_prefix("boundary="))
        .next()
        .ok_or_else(|| "connection: invalid binary response fields".to_owned())?;
    let fields = parse_multipart_fields(&response.body, boundary.as_bytes())?;
    let metadata = fields
        .get("metadata")
        .and_then(|part| std::str::from_utf8(part).ok())
        .ok_or_else(|| "connection: invalid binary response fields".to_owned())?;
    let envelope: Value = serde_json::from_str(metadata)
        .map_err(|_| "connection: invalid binary response fields".to_owned())?;
    let full = parse_connection_response(&envelope)?;
    let attachments = envelope
        .get("attachments")
        .and_then(Value::as_array)
        .filter(|attachments| !attachments.is_empty());
    if !full.result.is_ok() || attachments.is_none() {
        return Err("connection: invalid binary response result".to_owned());
    }
    let ClientRpcResult::Ok { value } = full.result else {
        return Err("connection: invalid binary response result".to_owned());
    };
    let mut root = ClientValue::Object(BTreeMap::from([("value".to_owned(), value)]));
    let mut consumed = HashSet::new();
    for attachment in attachments.expect("validated attachments") {
        let codec = attachment.get("codec").and_then(Value::as_str);
        let part = attachment.get("part").and_then(Value::as_str);
        let path = attachment.get("path").and_then(Value::as_array);
        let (Some("bytes"), Some(part), Some(path)) = (codec, part, path) else {
            return Err("connection: invalid binary response attachment".to_owned());
        };
        if consumed.contains(part) {
            return Err("connection: invalid binary response fields".to_owned());
        }
        let Some(data) = fields.get(part) else {
            return Err("connection: invalid binary response fields".to_owned());
        };
        consumed.insert(part.to_owned());
        insert_binary_placeholder(&mut root, path, data.clone())?;
    }
    if consumed.len() + usize::from(fields.contains_key("metadata")) != fields.len() {
        return Err("connection: invalid binary response fields".to_owned());
    }
    let ClientValue::Object(root) = root else {
        return Err("connection: invalid binary response path".to_owned());
    };
    Ok(ParsedConnectionResponse {
        rpc_id: full.rpc_id,
        result: ClientRpcResult::Ok {
            value: root.get("value").cloned().unwrap_or(ClientValue::Null),
        },
    })
}

fn parse_multipart_fields(
    body: &[u8],
    boundary: &[u8],
) -> Result<HashMap<String, Vec<u8>>, String> {
    let marker = [b"--", boundary].concat();
    if !body.starts_with(&marker) {
        return Err("connection: invalid binary response fields".to_owned());
    }
    let mut fields = HashMap::new();
    let mut cursor = marker.len();
    loop {
        if body[cursor..].starts_with(b"--") {
            return Ok(fields);
        }
        if !body[cursor..].starts_with(b"\r\n") {
            return Err("connection: invalid binary response fields".to_owned());
        }
        cursor += 2;
        let header_end = find_subslice(&body[cursor..], b"\r\n\r\n")
            .ok_or_else(|| "connection: invalid binary response fields".to_owned())?
            + cursor;
        let headers = std::str::from_utf8(&body[cursor..header_end])
            .map_err(|_| "connection: invalid binary response fields".to_owned())?;
        let disposition = headers
            .split("\r\n")
            .find(|line| {
                line.to_ascii_lowercase()
                    .starts_with("content-disposition:")
            })
            .ok_or_else(|| "connection: invalid binary response fields".to_owned())?;
        let name = disposition
            .split(';')
            .filter_map(|part| part.trim().strip_prefix("name="))
            .next()
            .map(|name| name.trim_matches('"').to_owned())
            .ok_or_else(|| "connection: invalid binary response fields".to_owned())?;
        cursor = header_end + 4;
        let next_marker = [b"\r\n".as_slice(), marker.as_slice()].concat();
        let next = find_subslice(&body[cursor..], &next_marker)
            .ok_or_else(|| "connection: invalid binary response fields".to_owned())?
            + cursor;
        if fields.insert(name, body[cursor..next].to_vec()).is_some() {
            return Err("connection: invalid binary response fields".to_owned());
        }
        cursor = next + 2 + marker.len();
        if cursor > body.len() {
            return Err("connection: invalid binary response fields".to_owned());
        }
    }
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn insert_binary_placeholder(
    root: &mut ClientValue,
    path: &[Value],
    bytes: Vec<u8>,
) -> Result<(), String> {
    enum PathSegment {
        Key(String),
        Index(usize),
    }
    fn segment_key(segment: &Value) -> Result<PathSegment, String> {
        if let Some(index) = segment.as_u64() {
            return Ok(PathSegment::Index(index as usize));
        }
        if let Some(key) = segment.as_str() {
            return Ok(PathSegment::Key(key.to_owned()));
        }
        Err("connection: invalid binary response path".to_owned())
    }

    fn child<'a>(
        value: &'a mut ClientValue,
        segment: PathSegment,
    ) -> Result<&'a mut ClientValue, String> {
        match (value, segment) {
            (ClientValue::Object(values), PathSegment::Key(key)) => values
                .get_mut(&key)
                .ok_or_else(|| "connection: invalid binary response path".to_owned()),
            (ClientValue::Array(values), PathSegment::Index(index)) => values
                .get_mut(index)
                .ok_or_else(|| "connection: invalid binary response path".to_owned()),
            (ClientValue::Object(_), PathSegment::Index(_))
            | (ClientValue::Array(_), PathSegment::Key(_)) => {
                Err("connection: invalid binary response path".to_owned())
            }
            _ => Err("connection: invalid binary response path".to_owned()),
        }
    }

    let ClientValue::Object(root_values) = root else {
        return Err("connection: invalid binary response path".to_owned());
    };
    let root_value = root_values
        .get_mut("value")
        .ok_or_else(|| "connection: invalid binary response path".to_owned())?;
    if path.is_empty() {
        if *root_value != ClientValue::Null {
            return Err("connection: invalid binary response placeholder".to_owned());
        }
        *root_value = ClientValue::Bytes(bytes);
        return Ok(());
    }

    let mut current = root_value;
    for segment in &path[..path.len() - 1] {
        current = child(current, segment_key(segment)?)?;
        if matches!(
            current,
            ClientValue::Null
                | ClientValue::Bool(_)
                | ClientValue::Number(_)
                | ClientValue::String(_)
                | ClientValue::Bytes(_)
        ) {
            return Err("connection: invalid binary response path".to_owned());
        }
    }
    let last = segment_key(&path[path.len() - 1])?;
    let target = child(current, last)?;
    if *target != ClientValue::Null {
        return Err("connection: invalid binary response placeholder".to_owned());
    }
    *target = ClientValue::Bytes(bytes);
    Ok(())
}

/// Validate the absolute channel and every endpoint path segment.
pub fn assert_target(channel: &str, endpoint: &str) -> Result<(), String> {
    let valid_channel = channel.len() > 1
        && channel.starts_with('/')
        && channel[1..]
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'~' | b'-'));
    let valid_endpoint = !endpoint.is_empty()
        && endpoint.split('/').all(|segment| {
            !segment.is_empty()
                && segment != "."
                && segment != ".."
                && segment.bytes().all(|byte| {
                    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'$' | b'.' | b'-')
                })
        });
    if valid_channel && valid_endpoint {
        Ok(())
    } else {
        Err(format!(
            "connection: invalid RPC target {}",
            serde_json::to_string(&format!("{channel}/{endpoint}"))
                .expect("string serialization is infallible")
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn validates_targets_with_exact_edge_cases() {
        assert!(assert_target("/api", "goals/create").is_ok());
        for (channel, endpoint) in [
            ("api2", "goals/create"),
            ("/api/path", "goals/create"),
            ("/api", ""),
            ("/api", "."),
            ("/api", ".."),
            ("/api", "goals//create"),
            ("/api", "goals/create?unsafe"),
        ] {
            assert!(
                assert_target(channel, endpoint).is_err(),
                "{channel}/{endpoint}"
            );
        }
    }

    #[test]
    fn parses_success_and_failure_envelopes_strictly() {
        let ok = parse_connection_response(&json!({
            "type":"server-response","rpcId":"r","result":{"ok":true,"value":7}
        }))
        .unwrap();
        assert_eq!(ok.rpc_id, "r");
        assert_eq!(
            ok.result,
            ClientRpcResult::Ok {
                value: ClientValue::Number(7.into())
            }
        );
        for envelope in [
            json!(null),
            json!({"type":"other","rpcId":"r","result":{"ok":true}}),
            json!({"type":"server-response","rpcId":1,"result":{"ok":true}}),
        ] {
            assert_eq!(
                parse_connection_response(&envelope).unwrap_err(),
                "connection: invalid server-response envelope"
            );
        }
        let failure = parse_connection_response(&json!({
            "type":"server-response","rpcId":"r","result":{"ok":false,"error":{"code":"c","message":"m","details":{"retry":false}}}
        }))
        .unwrap();
        assert!(matches!(failure.result, ClientRpcResult::Err { .. }));
    }

    #[test]
    fn rejects_non_object_failure_details() {
        let envelope = json!({
            "type":"server-response","rpcId":"r","result":{"ok":false,"error":{"code":"c","message":"m","details":[]}}
        });
        assert_eq!(
            parse_connection_response(&envelope).unwrap_err(),
            "connection: invalid server-response failure"
        );
    }
    #[test]
    fn binary_response_reconstructs_bytes_at_placeholder() {
        let metadata = json!({
            "type":"server-response","rpcId":"r",
            "result":{"ok":true,"value":{"file":{"content":null}}},
            "attachments":[{"codec":"bytes","part":"p0","path":["file","content"]}]
        });
        let body = [
            b"--b\r\ncontent-disposition: form-data; name=\"metadata\"\r\n\r\n".as_slice(),
            serde_json::to_string(&metadata).unwrap().as_bytes(),
            b"\r\n--b\r\ncontent-disposition: form-data; name=\"p0\"\r\n\r\n".as_slice(),
            &[1, 2, 255],
            b"\r\n--b--\r\n".as_slice(),
        ]
        .concat();
        let response = RpcTransportResponse {
            status: 200,
            headers: HashMap::from([(
                "content-type".into(),
                "multipart/form-data; boundary=b".into(),
            )]),
            body,
        };
        let parsed = parse_binary_response(&response).unwrap();
        let ClientRpcResult::Ok { value } = parsed.result else {
            panic!()
        };
        let ClientValue::Object(value) = value else {
            panic!()
        };
        let Some(ClientValue::Object(file)) = value.get("file") else {
            panic!()
        };
        assert_eq!(
            file.get("content"),
            Some(&ClientValue::Bytes(vec![1, 2, 255]))
        );
    }

    struct EchoFetch;

    #[async_trait]
    impl RpcFetch for EchoFetch {
        async fn fetch(
            &self,
            input: &str,
            init: RpcRequestInit,
        ) -> Result<RpcTransportResponse, String> {
            assert_eq!(input, "api/goals/create");
            let body: Value = serde_json::from_str(&init.body).unwrap();
            assert_eq!(body["type"], "client-request");
            assert_eq!(body["method"], "goals/create");
            assert_eq!(body["payload"], json!({"args":{"agentId":"agent-1"}}));
            let response = json!({
                "type":"server-response", "rpcId":body["rpcId"],
                "result":{"ok":true,"value":{"ref":"goal-1"}}
            });
            Ok(RpcTransportResponse {
                status: 200,
                headers: HashMap::from([("content-type".into(), "application/json".into())]),
                body: serde_json::to_vec(&response).unwrap(),
            })
        }
    }

    #[tokio::test]
    async fn rpc_call_posts_exact_envelope_and_returns_business_result() {
        let rpc = create_web_connection_rpc(Some(Arc::new(EchoFetch)), None);
        let payload = ClientValue::Object(BTreeMap::from([(
            "args".into(),
            ClientValue::Object(BTreeMap::from([(
                "agentId".into(),
                ClientValue::String("agent-1".into()),
            )])),
        )]));
        let result = rpc
            .call("/api", "goals/create", payload, None)
            .await
            .unwrap();
        let ClientRpcResult::Ok { value } = result else {
            panic!()
        };
        let ClientValue::Object(value) = value else {
            panic!()
        };
        assert_eq!(
            value.get("ref"),
            Some(&ClientValue::String("goal-1".into()))
        );
    }
}
