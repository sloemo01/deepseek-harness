//! Webworker image codecs and tunnel transport primitives.
//!
//! This unit owns the lane's Rust implementation of `storage/tar.ts`,
//! `storage/image-gzip.ts`, `transport/frames.ts`, and
//! `transport/synthetic-http.ts`. The JavaScript execution bridge consumes
//! these primitives through narrow host functions; parsing and archive behavior
//! itself is native Rust.

use flate2::read::GzDecoder;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::io::Read;

/// Request identifier minted by the page.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(untagged)]
pub enum TunnelRequestId {
    Text(String),
    Number(i64),
}

impl TunnelRequestId {
    fn from_value(value: &Value) -> Option<Self> {
        match value {
            Value::String(text) => Some(Self::Text(text.clone())),
            Value::Number(number) => number.as_i64().map(Self::Number),
            _ => None,
        }
    }
}

/// One request; body bytes are transported outside the JSON envelope by the
/// postMessage bridge.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TunnelRequestFrame {
    pub id: TunnelRequestId,
    pub method: String,
    pub url: String,
    pub headers: BTreeMap<String, String>,
    pub body: Option<Vec<u8>>,
}

/// Frames the worker accepts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t")]
pub enum TunnelInboundFrame {
    #[serde(rename = "init")]
    Init {
        image: String,
        overlays: Vec<String>,
    },
    #[serde(rename = "req")]
    Request {
        id: TunnelRequestId,
        method: String,
        url: String,
        headers: BTreeMap<String, String>,
    },
    #[serde(rename = "stream-open")]
    StreamOpen {
        id: TunnelRequestId,
        endpoint: String,
        payload: Value,
    },
    #[serde(rename = "stream-uplink-item")]
    StreamUplinkItem {
        id: TunnelRequestId,
        value: Option<Value>,
    },
    #[serde(rename = "stream-uplink-end")]
    StreamUplinkEnd { id: TunnelRequestId },
    #[serde(rename = "abort")]
    Abort { id: TunnelRequestId },
}

fn object_field<'a>(object: &'a Map<String, Value>, name: &str) -> Option<&'a Value> {
    object.get(name).filter(|value| !value.is_null())
}

/// Validate a `postMessage` payload as a tunnel frame. Malformed input fails
/// loud because the worker would otherwise leave a page request unanswered.
pub fn parse_inbound_frame(data: &Value) -> Result<TunnelInboundFrame, String> {
    let object = data
        .as_object()
        .ok_or_else(|| format!("webworker tunnel: message is not a frame: {data}"))?;
    match object.get("t").and_then(Value::as_str) {
        Some("init") => {
            let image = object_field(object, "image")
                .and_then(Value::as_str)
                .ok_or("webworker tunnel: init frame needs a string image url")?;
            let overlays = object_field(object, "overlays")
                .and_then(Value::as_array)
                .filter(|items| items.iter().all(Value::is_string))
                .ok_or("webworker tunnel: init frame needs an array of string overlay urls")?;
            Ok(TunnelInboundFrame::Init {
                image: image.to_owned(),
                overlays: overlays
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect(),
            })
        }
        Some(kind) => {
            let id = object
                .get("id")
                .and_then(TunnelRequestId::from_value)
                .ok_or_else(|| {
                    format!(
                        "webworker tunnel: frame has no usable id: {}",
                        object.get("id").unwrap_or(&Value::Null)
                    )
                })?;
            match kind {
                "abort" => Ok(TunnelInboundFrame::Abort { id }),
                "stream-uplink-end" => Ok(TunnelInboundFrame::StreamUplinkEnd { id }),
                "stream-uplink-item" => Ok(TunnelInboundFrame::StreamUplinkItem {
                    id,
                    value: object.get("value").cloned(),
                }),
                "stream-open" => {
                    let endpoint = object_field(object, "endpoint")
                        .and_then(Value::as_str)
                        .filter(|endpoint| !endpoint.is_empty())
                        .ok_or("webworker tunnel: stream-open frame needs an endpoint")?;
                    Ok(TunnelInboundFrame::StreamOpen {
                        id,
                        endpoint: endpoint.to_owned(),
                        payload: object.get("payload").cloned().unwrap_or(Value::Null),
                    })
                }
                "req" => {
                    let method = object_field(object, "method")
                        .and_then(Value::as_str)
                        .filter(|method| !method.is_empty())
                        .ok_or("webworker tunnel: request frame needs a method")?;
                    let url = object_field(object, "url")
                        .and_then(Value::as_str)
                        .filter(|url| !url.is_empty())
                        .ok_or("webworker tunnel: request frame needs a url")?;
                    let headers = object_field(object, "headers")
                        .and_then(Value::as_object)
                        .ok_or("webworker tunnel: request frame needs a headers object")?;
                    let mut owned = BTreeMap::new();
                    for (key, value) in headers {
                        let Some(text) = value.as_str() else {
                            return Err(format!(
                                "webworker tunnel: request header {key:?} is not a string"
                            ));
                        };
                        owned.insert(key.to_ascii_lowercase(), text.to_owned());
                    }
                    Ok(TunnelInboundFrame::Request {
                        id,
                        method: method.to_ascii_uppercase(),
                        url: url.to_owned(),
                        headers: owned,
                    })
                }
                _ => Err(format!(
                    "webworker tunnel: unknown inbound frame type {kind:?}"
                )),
            }
        }
        None => Err("webworker tunnel: frame has no type".to_owned()),
    }
}

/// Frames the worker emits.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t")]
pub enum TunnelOutboundFrame {
    #[serde(rename = "view-text")]
    ViewText { path: String, text: String },
    #[serde(rename = "res")]
    Response {
        id: TunnelRequestId,
        status: u16,
        headers: BTreeMap<String, String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        body: Option<Vec<u8>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        message: Option<String>,
    },
    #[serde(rename = "res-head")]
    ResponseHead {
        id: TunnelRequestId,
        status: u16,
        headers: BTreeMap<String, String>,
    },
    #[serde(rename = "res-chunk")]
    ResponseChunk { id: TunnelRequestId, chunk: Vec<u8> },
    #[serde(rename = "res-end")]
    ResponseEnd { id: TunnelRequestId },
    #[serde(rename = "res-err")]
    ResponseError {
        id: TunnelRequestId,
        message: String,
    },
    #[serde(rename = "stream-item")]
    StreamItem {
        id: TunnelRequestId,
        value: Option<Value>,
    },
    #[serde(rename = "stream-end")]
    StreamEnd { id: TunnelRequestId },
    #[serde(rename = "stream-error")]
    StreamError {
        id: TunnelRequestId,
        failure: StreamFailure,
    },
}

/// Stable Host failure or worker-carrier failure for one logical stream.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum StreamFailure {
    Remote {
        code: String,
        message: String,
        details: Map<String, Value>,
    },
    Carrier {
        message: String,
    },
}

/// One file or directory in a ustar image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TarEntry {
    pub name: String,
    pub bytes: Vec<u8>,
    pub directory: bool,
    pub mode: u32,
}

const BLOCK: usize = 512;

fn parse_octal(field: &[u8], label: &str, name: &str) -> Result<u64, String> {
    let end = field
        .iter()
        .position(|byte| *byte == 0 || *byte == b' ')
        .unwrap_or(field.len());
    let text = std::str::from_utf8(&field[..end])
        .map_err(|_| format!("vfs tar: invalid octal {label} for {name:?}"))?;
    if text.is_empty() {
        return Ok(0);
    }
    u64::from_str_radix(text, 8).map_err(|_| format!("vfs tar: invalid octal {label} for {name:?}"))
}

fn split_name(header: &[u8]) -> Result<String, String> {
    let read = |start: usize, len: usize| {
        let field = &header[start..start + len];
        let end = field.iter().position(|byte| *byte == 0).unwrap_or(len);
        std::str::from_utf8(&field[..end]).unwrap_or("").to_owned()
    };
    let name = read(0, 100);
    let prefix = read(345, 155);
    Ok(if prefix.is_empty() {
        name
    } else {
        format!("{prefix}/{name}")
    })
}

/// Parse one deterministic ustar archive. GNU long-name entries, pax metadata,
/// sparse files, devices, links, and non-file objects are refused rather than
/// silently mounted with the wrong behavior.
pub fn parse_tar(archive: &[u8]) -> Result<Vec<TarEntry>, String> {
    let mut entries = Vec::new();
    let mut offset = 0;
    while offset + BLOCK <= archive.len() {
        let header = &archive[offset..offset + BLOCK];
        if header.iter().all(|byte| *byte == 0) {
            break;
        }
        if &header[257..262] != b"ustar" {
            return Err("vfs tar: entry is not ustar".to_owned());
        }
        let name = split_name(header)?;
        if name.is_empty() || name.starts_with('/') || name.split('/').any(|part| part == "..") {
            return Err(format!("vfs tar: unsafe entry name {name:?}"));
        }
        let size = parse_octal(&header[124..136], "size", &name)? as usize;
        let mode = parse_octal(&header[100..108], "mode", &name)? as u32 & 0o777;
        let typeflag = header[156];
        let directory = match typeflag {
            b'0' | 0 => false,
            b'5' => true,
            other => {
                return Err(format!(
                    "vfs tar: unsupported entry type {} for {name:?}",
                    other as char
                ));
            }
        };
        let data_start = offset + BLOCK;
        let data_end = data_start
            .checked_add(size)
            .filter(|end| *end <= archive.len())
            .ok_or_else(|| format!("vfs tar: truncated entry {name:?}"))?;
        entries.push(TarEntry {
            name,
            bytes: if directory {
                Vec::new()
            } else {
                archive[data_start..data_end].to_vec()
            },
            directory,
            mode,
        });
        offset = data_start + size.div_ceil(BLOCK) * BLOCK;
    }
    Ok(entries)
}

fn write_octal(field: &mut [u8], value: u64) {
    let text = format!("{:0width$}", value, width = field.len() - 1);
    field[..text.len()].copy_from_slice(text.as_bytes());
    field[field.len() - 1] = 0;
}

fn write_name(header: &mut [u8], name: &str) -> Result<(), String> {
    if name.len() <= 100 {
        header[..name.len()].copy_from_slice(name.as_bytes());
        return Ok(());
    }
    let Some(split) = name.rmatch_indices('/').find_map(|(index, _)| {
        let (prefix, leaf) = name.split_at(index);
        (prefix.len() <= 155 && leaf.len() - 1 <= 100).then_some(index)
    }) else {
        return Err(format!(
            "vfs tar: entry name is too long for ustar: {name:?}"
        ));
    };
    let (prefix, leaf) = name.split_at(split);
    header[..leaf.len() - 1].copy_from_slice(leaf[1..].as_bytes());
    header[345..345 + prefix.len()].copy_from_slice(prefix.as_bytes());
    Ok(())
}

/// Build the deterministic uncompressed ustar image the packer compresses.
pub fn build_tar(entries: &[TarEntry]) -> Result<Vec<u8>, String> {
    let mut output = Vec::new();
    for entry in entries {
        let mut header = [0u8; BLOCK];
        write_name(&mut header, &entry.name)?;
        write_octal(&mut header[100..108], u64::from(entry.mode & 0o777));
        write_octal(&mut header[108..116], 0);
        write_octal(&mut header[116..124], 0);
        write_octal(&mut header[124..136], entry.bytes.len() as u64);
        write_octal(&mut header[136..148], 0);
        header[148..156].fill(b' ');
        header[156] = if entry.directory { b'5' } else { b'0' };
        header[257..262].copy_from_slice(b"ustar");
        header[263] = b'0';
        header[264] = b'0';
        let checksum: u64 = header.iter().map(|byte| u64::from(*byte)).sum();
        let text = format!("{checksum:06o}\0 ");
        header[148..156].copy_from_slice(text.as_bytes());
        output.extend_from_slice(&header);
        output.extend_from_slice(&entry.bytes);
        let padding = (BLOCK - entry.bytes.len() % BLOCK) % BLOCK;
        output.resize(output.len() + padding, 0);
    }
    output.resize(output.len() + BLOCK * 2, 0);
    Ok(output)
}

/// Inflate a packed VFS image held in memory.
pub fn inflate_image(bytes: &[u8], source: &str) -> Result<Vec<u8>, String> {
    if bytes.len() < 2 || bytes[0] != 0x1f || bytes[1] != 0x8b {
        let head = bytes
            .iter()
            .take(8)
            .map(|byte| format!("{byte:02x}"))
            .collect::<Vec<_>>()
            .join(" ");
        let read = if bytes.is_empty() {
            "an empty body".to_owned()
        } else {
            head
        };
        return Err(format!(
            "webworker image: {source} is not the gzip-compressed tar this deployment serves as its image (expected a member starting 1f 8b, read {read})"
        ));
    }
    let mut decoder = GzDecoder::new(bytes);
    let mut output = Vec::new();
    decoder
        .read_to_end(&mut output)
        .map_err(|error| format!("webworker image: {source} is corrupt gzip: {error}"))?;
    Ok(output)
}

/// Where a synthesized response writes to.
pub trait ResponseSink {
    fn head(&mut self, status: u16, headers: BTreeMap<String, String>);
    fn chunk(&mut self, bytes: &[u8]);
    fn end(&mut self, payload: Option<SyntheticResponse>);
    fn fail(&mut self, message: &str);
}

/// Complete unary synthetic response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyntheticResponse {
    pub status: u16,
    pub headers: BTreeMap<String, String>,
    pub body: Option<Vec<u8>>,
}

/// Response half of one synthetic HTTP exchange. The request body and route
/// invocation stay in the JS compatibility bridge; this state machine preserves
/// Node's `writeHead`/`write`/`end` settlement behavior exactly.
#[derive(Debug)]
pub struct SyntheticResponseState {
    status: u16,
    headers: BTreeMap<String, String>,
    streaming: bool,
    finished: bool,
    aborted: bool,
}

impl Default for SyntheticResponseState {
    fn default() -> Self {
        Self {
            status: 200,
            headers: BTreeMap::new(),
            streaming: false,
            finished: false,
            aborted: false,
        }
    }
}

impl SyntheticResponseState {
    /// Apply `writeHead`; header names are lower-cased and values stringified by caller.
    pub fn write_head(&mut self, status: u16, headers: Option<BTreeMap<String, String>>) {
        self.status = status;
        if let Some(headers) = headers {
            self.headers = headers;
        }
    }

    /// Apply `write`, returning Node's always-true backpressure answer while open.
    pub fn write(&mut self, bytes: &[u8], sink: &mut dyn ResponseSink) -> bool {
        if self.finished || self.aborted {
            return false;
        }
        if !self.streaming {
            self.streaming = true;
            sink.head(self.status, self.headers.clone());
        }
        sink.chunk(bytes);
        true
    }

    /// Settle the response at `end`.
    pub fn end(&mut self, body: Option<&[u8]>, sink: &mut dyn ResponseSink) {
        if self.finished {
            return;
        }
        self.finished = true;
        if self.streaming {
            if let Some(bytes) = body {
                sink.chunk(bytes);
            }
            sink.end(None);
        } else {
            sink.end(Some(SyntheticResponse {
                status: self.status,
                headers: self.headers.clone(),
                body: body.map(<[u8]>::to_vec),
            }));
        }
    }

    /// Destroy the exchange before completion.
    pub fn destroy(&mut self, method: &str, url: &str, sink: &mut dyn ResponseSink) {
        if self.finished {
            return;
        }
        self.finished = true;
        sink.fail(&format!("response destroyed for {method} {url}"));
    }

    /// Mark the page as gone.
    pub fn abort(&mut self) {
        if self.finished {
            return;
        }
        self.aborted = true;
        self.finished = true;
    }

    pub fn headers_sent(&self) -> bool {
        self.streaming
    }
    pub fn writable_ended(&self) -> bool {
        self.finished
    }
    pub fn aborted(&self) -> bool {
        self.aborted
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tar_round_trips_files_and_directories() {
        let entries = vec![
            TarEntry {
                name: "home".into(),
                bytes: vec![],
                directory: true,
                mode: 0o755,
            },
            TarEntry {
                name: "home/a.txt".into(),
                bytes: b"hello".to_vec(),
                directory: false,
                mode: 0o644,
            },
        ];
        let image = build_tar(&entries).unwrap();
        assert_eq!(parse_tar(&image).unwrap(), entries);
    }

    #[test]
    fn inbound_frames_validate_shape() {
        let value = serde_json::json!({"t":"req","id":1,"method":"post","url":"/api/x","headers":{"A":"b"}});
        let frame = parse_inbound_frame(&value).unwrap();
        assert!(matches!(frame, TunnelInboundFrame::Request { method, .. } if method == "POST"));
    }
}
