//! Transport-neutral client Connection protocol.

pub mod recovery;

use std::collections::{BTreeMap, BTreeSet};

use dsh_prelude::{
    bytes::Bytes,
    serde::{self, Deserialize, Serialize},
    serde_json::{self, Value},
    uuid::Uuid,
};

pub const API_PATH: &str = "/api";
pub const CONNECT_PATH: &str = "/connect";
pub const STREAM_MUX_PATH: &str = "/api/remote.mux";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "serde", transparent)]
pub struct RpcId(String);

#[derive(Clone, Debug, PartialEq, Eq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(crate = "serde", transparent)]
pub struct StreamId(String);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProtocolError {
    InvalidTarget,
    InvalidResponse,
    IdMismatch,
    InvalidBinary,
    InvalidFrame,
}

impl std::fmt::Display for ProtocolError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::InvalidTarget => "invalid RPC target",
            Self::InvalidResponse => "invalid server response envelope",
            Self::IdMismatch => "response correlation id does not match the request",
            Self::InvalidBinary => "invalid binary response fields",
            Self::InvalidFrame => "invalid stream frame",
        })
    }
}

impl std::error::Error for ProtocolError {}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(crate = "serde")]
pub struct Failure {
    pub code: String,
    pub message: String,
    pub details: BTreeMap<String, Value>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Target {
    channel: String,
    endpoint: String,
}

impl Target {
    pub fn new(channel: &str, endpoint: &str) -> Result<Self, ProtocolError> {
        let channel_valid = channel.strip_prefix('/').is_some_and(|key| {
            !key.is_empty()
                && key
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'~' | b'-'))
        });
        let endpoint_valid = endpoint.split('/').all(|segment| {
            !matches!(segment, "" | "." | "..")
                && segment
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'$' | b'.' | b'-'))
        });
        if !channel_valid || !endpoint_valid {
            return Err(ProtocolError::InvalidTarget);
        }
        Ok(Self {
            channel: channel.into(),
            endpoint: endpoint.into(),
        })
    }

    pub fn route(&self) -> String {
        format!("{}/{}", self.channel, self.endpoint)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(crate = "serde", tag = "type", rename_all_fields = "camelCase")]
enum Request {
    #[serde(rename = "client-request")]
    Call {
        rpc_id: RpcId,
        method: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        payload: Option<Value>,
    },
}

pub struct UnaryCall {
    target: Target,
    request: Request,
}

impl UnaryCall {
    pub fn new(target: Target, payload: Option<Value>) -> Self {
        let request = Request::Call {
            rpc_id: RpcId(Uuid::new_v4().to_string()),
            method: target.endpoint.clone(),
            payload,
        };
        Self { target, request }
    }

    pub fn route(&self) -> String {
        self.target.route()
    }

    pub fn body(&self) -> serde_json::Result<Vec<u8>> {
        serde_json::to_vec(&self.request)
    }

    pub fn response(&self, value: Value) -> Result<RpcResult, ProtocolError> {
        let request_id = match &self.request {
            Request::Call { rpc_id, .. } => rpc_id,
        };
        if value["type"].as_str() != Some("server-response") {
            return Err(ProtocolError::InvalidResponse);
        }
        let rpc_id = value["rpcId"]
            .as_str()
            .ok_or(ProtocolError::InvalidResponse)?;
        let result = value["result"]
            .as_object()
            .ok_or(ProtocolError::InvalidResponse)?;
        let response = match result.get("ok").and_then(Value::as_bool) {
            Some(true) => RpcResult::Ok(result.get("value").cloned()),
            Some(false) => {
                let error = result.get("error").ok_or(ProtocolError::InvalidResponse)?;
                RpcResult::Failed(
                    serde_json::from_value(error.clone())
                        .map_err(|_| ProtocolError::InvalidResponse)?,
                )
            }
            None => return Err(ProtocolError::InvalidResponse),
        };
        if rpc_id != request_id.0 {
            return Err(ProtocolError::IdMismatch);
        }
        Ok(response)
    }

    pub fn binary_response(
        &self,
        fields: impl IntoIterator<Item = (String, MultipartField)>,
    ) -> Result<BinaryResponse, ProtocolError> {
        let mut parts = BTreeMap::new();
        for (name, part) in fields {
            if parts.insert(name, part).is_some() {
                return Err(ProtocolError::InvalidBinary);
            }
        }
        let Some(MultipartField::Text(metadata)) = parts.remove("metadata") else {
            return Err(ProtocolError::InvalidBinary);
        };
        let metadata: Value =
            serde_json::from_str(&metadata).map_err(|_| ProtocolError::InvalidBinary)?;
        let RpcResult::Ok(Some(value)) = self.response(metadata.clone())? else {
            return Err(ProtocolError::InvalidBinary);
        };
        let attachments = metadata["attachments"]
            .as_array()
            .filter(|a| !a.is_empty())
            .ok_or(ProtocolError::InvalidBinary)?;
        let mut replacements = BTreeMap::new();
        for attachment in attachments {
            if attachment["codec"].as_str() != Some("bytes") {
                return Err(ProtocolError::InvalidBinary);
            }
            let path = attachment["path"]
                .as_array()
                .ok_or(ProtocolError::InvalidBinary)?;
            let part = attachment["part"]
                .as_str()
                .ok_or(ProtocolError::InvalidBinary)?;
            let Some(MultipartField::Bytes(bytes)) = parts.remove(part) else {
                return Err(ProtocolError::InvalidBinary);
            };
            let mut location = &value;
            let mut resolved = Vec::new();
            for segment in path {
                let step = match location {
                    Value::Object(object) => {
                        let key = segment.as_str().ok_or(ProtocolError::InvalidBinary)?;
                        location = object.get(key).ok_or(ProtocolError::InvalidBinary)?;
                        PathSegment::Key(key.into())
                    }
                    Value::Array(array) => {
                        let index = segment
                            .as_u64()
                            .and_then(|n| usize::try_from(n).ok())
                            .ok_or(ProtocolError::InvalidBinary)?;
                        location = array.get(index).ok_or(ProtocolError::InvalidBinary)?;
                        PathSegment::Index(index)
                    }
                    _ => return Err(ProtocolError::InvalidBinary),
                };
                resolved.push(step);
            }
            if !location.is_null() || replacements.insert(resolved, bytes).is_some() {
                return Err(ProtocolError::InvalidBinary);
            }
        }
        if !parts.is_empty() {
            return Err(ProtocolError::InvalidBinary);
        }
        Ok(BinaryResponse {
            value,
            replacements,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum RpcResult {
    Ok(Option<Value>),
    Failed(Failure),
}

pub enum MultipartField {
    Text(String),
    Bytes(Bytes),
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum PathSegment {
    Key(String),
    Index(usize),
}

#[derive(Clone, Debug, PartialEq)]
pub struct BinaryResponse {
    pub value: Value,
    pub replacements: BTreeMap<Vec<PathSegment>, Bytes>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(
    crate = "serde",
    tag = "type",
    rename_all = "lowercase",
    rename_all_fields = "camelCase"
)]
pub enum Uplink {
    Open {
        stream_id: StreamId,
        endpoint: String,
        payload: Value,
    },
    Item {
        stream_id: StreamId,
        #[serde(skip_serializing_if = "Option::is_none")]
        value: Option<Value>,
    },
    End {
        stream_id: StreamId,
    },
    Cancel {
        stream_id: StreamId,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Downlink {
    Item(Option<Value>),
    Error(Failure),
    End,
}

#[derive(Default)]
pub struct Mux {
    active: BTreeSet<StreamId>,
    ended_uplink: BTreeSet<StreamId>,
}

impl Mux {
    pub fn open(
        &mut self,
        endpoint: &str,
        payload: Value,
    ) -> Result<(StreamId, Uplink), ProtocolError> {
        Target::new(API_PATH, endpoint)?;
        let id = StreamId(Uuid::new_v4().to_string());
        self.active.insert(id.clone());
        Ok((
            id.clone(),
            Uplink::Open {
                stream_id: id,
                endpoint: endpoint.into(),
                payload,
            },
        ))
    }

    pub fn item(&self, stream: &StreamId, value: Option<Value>) -> Option<Uplink> {
        (self.active.contains(stream) && !self.ended_uplink.contains(stream)).then(|| {
            Uplink::Item {
                stream_id: stream.clone(),
                value,
            }
        })
    }

    pub fn end(&mut self, stream: &StreamId) -> Option<Uplink> {
        (self.active.contains(stream) && self.ended_uplink.insert(stream.clone())).then(|| {
            Uplink::End {
                stream_id: stream.clone(),
            }
        })
    }

    pub fn cancel(&mut self, stream: &StreamId) -> Option<Uplink> {
        self.ended_uplink.remove(stream);
        self.active.remove(stream).then(|| Uplink::Cancel {
            stream_id: stream.clone(),
        })
    }

    pub fn receive(&mut self, text: &str) -> Result<Option<(StreamId, Downlink)>, ProtocolError> {
        let value: Value = serde_json::from_str(text).map_err(|_| ProtocolError::InvalidFrame)?;
        let frame = value.as_object().ok_or(ProtocolError::InvalidFrame)?;
        let stream = StreamId(
            frame
                .get("streamId")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .ok_or(ProtocolError::InvalidFrame)?
                .into(),
        );
        let downlink = match frame.get("type").and_then(Value::as_str) {
            Some("item") if frame.len() == 2 || frame.len() == 3 && frame.contains_key("value") => {
                Downlink::Item(frame.get("value").cloned())
            }
            Some("end") if frame.len() == 2 => Downlink::End,
            Some("error") if frame.len() == 3 => {
                let error = frame
                    .get("error")
                    .and_then(Value::as_object)
                    .filter(|error| error.len() == 3)
                    .ok_or(ProtocolError::InvalidFrame)?;
                Downlink::Error(
                    serde_json::from_value(Value::Object(error.clone()))
                        .map_err(|_| ProtocolError::InvalidFrame)?,
                )
            }
            _ => return Err(ProtocolError::InvalidFrame),
        };
        if !self.active.contains(&stream) {
            return Ok(None);
        }
        if !matches!(downlink, Downlink::Item(_)) {
            self.cancel(&stream);
        }
        Ok(Some((stream, downlink)))
    }

    /// A failed carrier returns every still-open stream for terminal failure delivery.
    pub fn disconnect(&mut self) -> Vec<StreamId> {
        self.ended_uplink.clear();
        std::mem::take(&mut self.active).into_iter().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn unary_preserves_undefined_distinct_from_null_and_correlates_responses() {
        assert!(Target::new(API_PATH, "../method").is_err());
        let call = UnaryCall::new(Target::new(API_PATH, "$events/result").unwrap(), None);
        let request: Value = serde_json::from_slice(&call.body().unwrap()).unwrap();
        assert_eq!(call.route(), "/api/$events/result");
        assert_eq!(request["method"], "$events/result");
        assert!(!request.as_object().unwrap().contains_key("payload"));
        let result =
            |value| json!({"type":"server-response", "rpcId":request["rpcId"], "result":value});
        assert_eq!(
            call.response(result(json!({"ok":true}))).unwrap(),
            RpcResult::Ok(None)
        );
        assert_eq!(
            call.response(result(json!({"ok":true,"value":null})))
                .unwrap(),
            RpcResult::Ok(Some(Value::Null))
        );
        let mut wrong = result(json!({"ok":true}));
        wrong["rpcId"] = json!("wrong");
        assert_eq!(call.response(wrong), Err(ProtocolError::IdMismatch));
    }

    #[test]
    fn multipart_restores_typed_paths_without_converting_bytes_to_json_arrays() {
        let call = UnaryCall::new(Target::new(API_PATH, "fixture").unwrap(), None);
        let request: Value = serde_json::from_slice(&call.body().unwrap()).unwrap();
        let fields = [
            (
                "metadata".into(),
                MultipartField::Text(
                    json!({
                        "type":"server-response","rpcId":request["rpcId"],
                        "result":{"ok":true,"value":{"data":[null]}},
                        "attachments":[{"path":["data",0],"codec":"bytes","part":"bytes-0"}]
                    })
                    .to_string(),
                ),
            ),
            (
                "bytes-0".into(),
                MultipartField::Bytes(Bytes::from_static(&[0, 255])),
            ),
        ];
        let response = call.binary_response(fields).unwrap();
        assert_eq!(
            response.replacements[&vec![PathSegment::Key("data".into()), PathSegment::Index(0)]],
            [0, 255][..]
        );
    }

    #[test]
    fn half_close_preserves_downlink_and_cancel_does_not_affect_other_streams() {
        let mut mux = Mux::default();
        let (a, _) = mux.open("$events", json!({"args":{}})).unwrap();
        let (b, _) = mux.open("service/list", json!({})).unwrap();
        assert!(mux.end(&a).is_some());
        assert!(mux.item(&a, None).is_none());
        let frame = |kind, id| json!({"type":kind,"streamId":id}).to_string();
        assert_eq!(
            mux.receive(&frame("item", &a)).unwrap(),
            Some((a.clone(), Downlink::Item(None)))
        );
        assert!(mux.cancel(&a).is_some());
        assert_eq!(mux.receive(&frame("item", &a)), Ok(None));
        assert_eq!(
            mux.receive(r#"{"type":"item","streamId":"x","extra":42}"#),
            Err(ProtocolError::InvalidFrame)
        );
        assert_eq!(mux.disconnect(), [b]);
    }
}
