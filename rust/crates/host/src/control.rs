//! Typed shell ↔ Host control channel.
//!
//! Message families and validation follow `apps/desktop/src/host-process.ts`
//! (Host events, checked by the shell) and `apps/desktop-host/src/index.ts`
//! (shell requests, checked by the Host). Frames are newline-delimited JSON on a
//! dedicated channel, never stdout/stderr, so plugin output cannot forge them.

use crate::authentication::DesktopSecret;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::{fmt, io};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt};
use uuid::Uuid;

/// Lifecycle protocol generation recorded in Desktop release metadata.
/// See `apps/desktop/src/host-protocol.ts`.
pub const DESKTOP_HOST_PROTOCOL_VERSION: u32 = 5;

/// Upper bound for one frame, including Index injections.
pub const MAX_FRAME_BYTES: usize = 16 * 1024 * 1024;

const MAX_SAFE_INTEGER: i64 = (1 << 53) - 1;

/// Correlation id for one shell control request (a JavaScript safe integer).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "i64", into = "i64")]
pub struct RequestId(i64);

impl RequestId {
    pub fn new(value: i64) -> Option<Self> {
        (-MAX_SAFE_INTEGER..=MAX_SAFE_INTEGER)
            .contains(&value)
            .then_some(Self(value))
    }

    pub fn get(self) -> i64 {
        self.0
    }
}

impl TryFrom<i64> for RequestId {
    type Error = &'static str;
    fn try_from(value: i64) -> Result<Self, Self::Error> {
        Self::new(value).ok_or("requestId is not a safe integer")
    }
}

impl From<RequestId> for i64 {
    fn from(value: RequestId) -> Self {
        value.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum UpdateTaskAction {
    Inspect,
    Lock,
    Unlock,
}

/// Messages the shell sends to its Host child.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShellMessage {
    DesktopAuth(DesktopSecret),
    Shutdown,
    UpdateTasks {
        request_id: RequestId,
        action: UpdateTaskAction,
    },
    QuitInspection {
        request_id: RequestId,
    },
    FileDragResource {
        request_id: RequestId,
        address: String,
    },
    FileDragCancel {
        request_id: RequestId,
    },
}

#[derive(Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
enum ShellWire {
    DesktopAuth {
        secret: String,
    },
    Shutdown,
    UpdateTasks {
        request_id: RequestId,
        action: UpdateTaskAction,
    },
    QuitInspection {
        request_id: RequestId,
    },
    FileDragResource {
        request_id: RequestId,
        address: String,
    },
    FileDragCancel {
        request_id: RequestId,
    },
}

/// A malformed private credential delivery. Other malformed shell messages are
/// ignored, as in the Host oracle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvalidCredential;

impl fmt::Display for InvalidCredential {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Desktop authentication message is invalid")
    }
}

impl std::error::Error for InvalidCredential {}

impl ShellMessage {
    /// `Ok(None)` for frames the Host ignores; `Err` only for an invalid
    /// `desktop-auth`, which ends the Host's authentication channel.
    pub fn decode(frame: &[u8]) -> Result<Option<Self>, InvalidCredential> {
        let Ok(Value::Object(object)) = serde_json::from_slice::<Value>(frame) else {
            return Ok(None);
        };
        if object.get("type").and_then(Value::as_str) == Some("desktop-auth") {
            let secret = (object.len() == 2)
                .then(|| object.get("secret").and_then(Value::as_str))
                .flatten()
                .and_then(|secret| DesktopSecret::parse(secret).ok())
                .ok_or(InvalidCredential)?;
            return Ok(Some(Self::DesktopAuth(secret)));
        }
        Ok(serde_json::from_value::<ShellWire>(Value::Object(object))
            .ok()
            .map(Self::from_wire))
    }

    fn from_wire(wire: ShellWire) -> Self {
        match wire {
            ShellWire::DesktopAuth { .. } => unreachable!("desktop-auth is decoded separately"),
            ShellWire::Shutdown => Self::Shutdown,
            ShellWire::UpdateTasks { request_id, action } => {
                Self::UpdateTasks { request_id, action }
            }
            ShellWire::QuitInspection { request_id } => Self::QuitInspection { request_id },
            ShellWire::FileDragResource {
                request_id,
                address,
            } => Self::FileDragResource {
                request_id,
                address,
            },
            ShellWire::FileDragCancel { request_id } => Self::FileDragCancel { request_id },
        }
    }

    pub fn encode(&self) -> Vec<u8> {
        let wire = match self {
            Self::DesktopAuth(secret) => ShellWire::DesktopAuth {
                secret: secret.expose().to_owned(),
            },
            Self::Shutdown => ShellWire::Shutdown,
            Self::UpdateTasks { request_id, action } => ShellWire::UpdateTasks {
                request_id: *request_id,
                action: *action,
            },
            Self::QuitInspection { request_id } => ShellWire::QuitInspection {
                request_id: *request_id,
            },
            Self::FileDragResource {
                request_id,
                address,
            } => ShellWire::FileDragResource {
                request_id: *request_id,
                address: address.clone(),
            },
            Self::FileDragCancel { request_id } => ShellWire::FileDragCancel {
                request_id: *request_id,
            },
        };
        serde_json::to_vec(&wire).expect("shell control messages serialize")
    }
}

/// Embedded Platform view credentials. Shape and header rules follow
/// `isDesktopHostEvent` in the shell oracle; account semantics stay external.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlatformSession {
    pub origin: String,
    pub token: String,
    pub user_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub embedded_page_dist: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_headers: Option<Map<String, Value>>,
}

const RESERVED_SESSION_HEADERS: [&str; 7] = [
    "authorization",
    "x-dsh-auth-token",
    "host",
    "content-length",
    "transfer-encoding",
    "connection",
    "content-type",
];

impl PlatformSession {
    fn is_valid(&self) -> bool {
        if self.token.is_empty() || self.user_id.as_deref() == Some("") {
            return false;
        }
        let headers_valid = self.request_headers.as_ref().is_none_or(|headers| {
            headers.iter().all(|(name, value)| {
                value
                    .as_str()
                    .is_some_and(|value| !value.contains(['\r', '\n']))
                    && *name == name.to_lowercase()
                    && !RESERVED_SESSION_HEADERS.contains(&name.as_str())
            })
        });
        let Ok(url) = url::Url::parse(&self.origin) else {
            return false;
        };
        let loopback = matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
        headers_valid
            && url.origin().ascii_serialization() == self.origin
            && url.username().is_empty()
            && url.password().is_none()
            && (url.scheme() == "https" || (url.scheme() == "http" && loopback))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DragResource {
    pub path: String,
    pub sha256: String,
    pub size: u64,
}

/// Events the Host child sends to the shell.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum HostEvent {
    Starting {
        run_id: Uuid,
    },
    Ready {
        url: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        injections: Option<Vec<Value>>,
    },
    Fatal {
        message: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        diagnostic: Option<String>,
    },
    PlatformSession {
        session: Option<PlatformSession>,
    },
    ShutdownComplete,
    FileDragResource {
        request_id: RequestId,
        resource: Option<DragResource>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
    UpdateTasks {
        request_id: RequestId,
        active: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
    QuitInspection {
        request_id: RequestId,
        active_tasks: bool,
        scheduled_tasks: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
    /// Diagnostic record; the shell drops malformed ones without failing the Host.
    PluginOperation {
        record: Value,
    },
}

/// A Host event the shell must treat as a protocol failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvalidHostEvent;

impl fmt::Display for InvalidHostEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("dsh desktop host sent an invalid IPC event")
    }
}

impl std::error::Error for InvalidHostEvent {}

impl HostEvent {
    pub fn decode(frame: &[u8]) -> Result<Self, InvalidHostEvent> {
        let event: Self = serde_json::from_slice(frame).map_err(|_| InvalidHostEvent)?;
        event.is_valid().then_some(event).ok_or(InvalidHostEvent)
    }

    pub fn encode(&self) -> Vec<u8> {
        serde_json::to_vec(self).expect("host events serialize")
    }

    /// The correlated request this event answers, if any.
    pub fn request_id(&self) -> Option<RequestId> {
        match self {
            Self::FileDragResource { request_id, .. }
            | Self::UpdateTasks { request_id, .. }
            | Self::QuitInspection { request_id, .. } => Some(*request_id),
            _ => None,
        }
    }

    fn is_valid(&self) -> bool {
        match self {
            Self::Ready { url, .. } => is_owned_host_url(url),
            Self::PlatformSession { session } => session.as_ref().is_none_or(|s| s.is_valid()),
            Self::FileDragResource { resource, .. } => resource.as_ref().is_none_or(|resource| {
                resource.sha256.len() == 64
                    && resource
                        .sha256
                        .bytes()
                        .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
                    && resource.size <= MAX_SAFE_INTEGER as u64
            }),
            Self::Starting { .. }
            | Self::Fatal { .. }
            | Self::ShutdownComplete
            | Self::UpdateTasks { .. }
            | Self::QuitInspection { .. }
            | Self::PluginOperation { .. } => true,
        }
    }
}

/// Ready must name an owned loopback origin with no credentials or path state.
pub fn is_owned_host_url(value: &str) -> bool {
    url::Url::parse(value).is_ok_and(|url| {
        matches!(url.scheme(), "http" | "https")
            && url.host_str() == Some("127.0.0.1")
            && url.username().is_empty()
            && url.password().is_none()
            && url.path() == "/"
            && url.query().is_none()
            && url.fragment().is_none()
    })
}

#[derive(Debug)]
pub enum FrameError {
    Io(io::Error),
    TooLarge,
}

impl fmt::Display for FrameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "control channel failed: {error}"),
            Self::TooLarge => write!(f, "control frame exceeds {MAX_FRAME_BYTES} bytes"),
        }
    }
}

impl std::error::Error for FrameError {}

impl From<io::Error> for FrameError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// Read one frame. `Ok(None)` is an orderly disconnect.
pub async fn read_frame(
    reader: &mut (impl AsyncBufRead + Unpin),
    buffer: &mut Vec<u8>,
) -> Result<Option<()>, FrameError> {
    buffer.clear();
    loop {
        let available = reader.fill_buf().await?;
        if available.is_empty() {
            return if buffer.is_empty() {
                Ok(None)
            } else {
                Err(FrameError::Io(io::ErrorKind::UnexpectedEof.into()))
            };
        }
        let (chunk, done) = match available.iter().position(|byte| *byte == b'\n') {
            Some(end) => (&available[..end], Some(end + 1)),
            None => (available, None),
        };
        if buffer.len() + chunk.len() > MAX_FRAME_BYTES {
            return Err(FrameError::TooLarge);
        }
        buffer.extend_from_slice(chunk);
        let consumed = done.unwrap_or(available.len());
        reader.consume(consumed);
        if done.is_some() {
            return Ok(Some(()));
        }
    }
}

pub async fn write_frame(
    writer: &mut (impl AsyncWrite + Unpin),
    frame: &[u8],
) -> Result<(), FrameError> {
    if frame.len() > MAX_FRAME_BYTES {
        return Err(FrameError::TooLarge);
    }
    debug_assert!(!frame.contains(&b'\n'));
    writer.write_all(frame).await?;
    writer.write_all(b"\n").await?;
    writer.flush().await?;
    Ok(())
}

/// Inherited control socket for the Host child.
#[cfg(unix)]
pub mod transport {
    use std::{io, os::fd::RawFd, os::unix::net::UnixStream};

    /// File descriptor the shell installs the child end at.
    pub const CHILD_CONTROL_FD: RawFd = 3;

    /// Connected pair: the shell keeps the first end, the child inherits the second.
    pub fn pair() -> io::Result<(UnixStream, UnixStream)> {
        UnixStream::pair()
    }

    /// Install `child_end` at [`CHILD_CONTROL_FD`] in the spawned process.
    pub fn inherit(command: &mut tokio::process::Command, child_end: &UnixStream) {
        use std::os::fd::AsRawFd;
        let fd = child_end.as_raw_fd();
        // SAFETY: dup2 and fcntl are async-signal-safe; the closure only uses a
        // descriptor owned by the parent for the duration of spawn.
        unsafe {
            command.pre_exec(move || {
                if fd == CHILD_CONTROL_FD {
                    let flags = libc::fcntl(fd, libc::F_GETFD);
                    if flags < 0 || libc::fcntl(fd, libc::F_SETFD, flags & !libc::FD_CLOEXEC) < 0 {
                        return Err(io::Error::last_os_error());
                    }
                } else if libc::dup2(fd, CHILD_CONTROL_FD) < 0 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
    }

    /// Adopt the inherited control socket in the child.
    ///
    /// # Safety
    /// `fd` must be an open socket owned by nothing else in this process.
    pub unsafe fn adopt(fd: RawFd) -> io::Result<tokio::net::UnixStream> {
        use std::os::fd::FromRawFd;
        // SAFETY: guaranteed by the caller.
        let stream = unsafe { UnixStream::from_raw_fd(fd) };
        stream.set_nonblocking(true)?;
        tokio::net::UnixStream::from_std(stream)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn host(value: Value) -> Result<HostEvent, InvalidHostEvent> {
        HostEvent::decode(value.to_string().as_bytes())
    }

    #[test]
    fn ready_requires_an_owned_loopback_origin() {
        assert!(host(json!({"type":"ready","url":"http://127.0.0.1:4100/"})).is_ok());
        for url in [
            "http://localhost:4100/",
            "http://user@127.0.0.1:4100/",
            "http://127.0.0.1:4100/app",
            "http://127.0.0.1:4100/?q",
            "http://127.0.0.1:4100/#h",
            "file:///",
        ] {
            assert_eq!(
                host(json!({"type":"ready","url":url})),
                Err(InvalidHostEvent),
                "{url}"
            );
        }
    }

    #[test]
    fn host_events_use_the_desktop_wire_shape() {
        let event = HostEvent::QuitInspection {
            request_id: RequestId::new(7).unwrap(),
            active_tasks: true,
            scheduled_tasks: false,
            error: None,
        };
        assert_eq!(
            serde_json::from_slice::<Value>(&event.encode()).unwrap(),
            json!({"type":"quit-inspection","requestId":7,"activeTasks":true,"scheduledTasks":false})
        );
        assert_eq!(HostEvent::decode(&event.encode()), Ok(event));
        assert!(host(json!({"type":"shutdown-complete"})).is_ok());
        assert!(host(json!({"type":"starting","runId":"not-a-uuid"})).is_err());
        assert!(
            host(json!({"type":"update-tasks","requestId":9007199254740992_i64,"active":true}))
                .is_err()
        );
        assert!(host(json!({"type":"unknown"})).is_err());
        assert!(
            host(json!({"type":"file-drag-resource","requestId":1,
            "resource":{"path":"/a","sha256":"A".repeat(64),"size":1}}))
            .is_err()
        );
    }

    #[test]
    fn platform_sessions_reject_unsafe_origins_and_headers() {
        let session = |origin: &str, headers: Value| {
            host(json!({"type":"platform-session","session":{
                "origin":origin,"token":"t","userId":null,"requestHeaders":headers}}))
        };
        assert!(session("https://platform.example", json!({"x-trace":"1"})).is_ok());
        assert!(session("http://127.0.0.1:9000", json!({})).is_ok());
        assert!(session("http://platform.example", json!({})).is_err());
        assert!(session("https://platform.example/", json!({})).is_err());
        assert!(session("https://platform.example", json!({"Authorization":"x"})).is_err());
        assert!(session("https://platform.example", json!({"authorization":"x"})).is_err());
        assert!(session("https://platform.example", json!({"x":"a\nb"})).is_err());
        assert!(host(json!({"type":"platform-session","session":null})).is_ok());
    }

    #[test]
    fn shell_messages_ignore_noise_but_reject_bad_credentials() {
        let secret = DesktopSecret::generate().unwrap();
        let auth = ShellMessage::DesktopAuth(secret.clone());
        assert_eq!(ShellMessage::decode(&auth.encode()), Ok(Some(auth)));
        assert_eq!(
            ShellMessage::decode(br#"{"type":"desktop-auth","secret":"x"}"#),
            Err(InvalidCredential)
        );
        let extra = json!({"type":"desktop-auth","secret":secret.expose(),"x":1}).to_string();
        assert_eq!(
            ShellMessage::decode(extra.as_bytes()),
            Err(InvalidCredential)
        );
        assert_eq!(ShellMessage::decode(b"[]"), Ok(None));
        assert_eq!(
            ShellMessage::decode(br#"{"type":"update-tasks","requestId":1,"action":"x"}"#),
            Ok(None)
        );
        assert_eq!(
            ShellMessage::decode(br#"{"type":"update-tasks","requestId":1,"action":"lock"}"#),
            Ok(Some(ShellMessage::UpdateTasks {
                request_id: RequestId::new(1).unwrap(),
                action: UpdateTaskAction::Lock
            }))
        );
    }

    #[tokio::test]
    async fn frames_are_bounded_and_newline_delimited() {
        let (client, server) = tokio::io::duplex(64);
        let (mut read, _) = tokio::io::split(server);
        let (_, mut write) = tokio::io::split(client);
        let writer = tokio::spawn(async move {
            write_frame(&mut write, br#"{"type":"shutdown"}"#)
                .await
                .unwrap();
            write_frame(&mut write, b"{}").await.unwrap();
        });
        let mut reader = tokio::io::BufReader::new(&mut read);
        let mut buffer = Vec::new();
        assert!(
            read_frame(&mut reader, &mut buffer)
                .await
                .unwrap()
                .is_some()
        );
        assert_eq!(buffer, br#"{"type":"shutdown"}"#);
        assert!(
            read_frame(&mut reader, &mut buffer)
                .await
                .unwrap()
                .is_some()
        );
        assert_eq!(buffer, b"{}");
        writer.await.unwrap();
        assert!(
            read_frame(&mut reader, &mut buffer)
                .await
                .unwrap()
                .is_none()
        );

        let oversized = vec![b'x'; MAX_FRAME_BYTES + 1];
        let mut slice = tokio::io::BufReader::new(&oversized[..]);
        assert!(matches!(
            read_frame(&mut slice, &mut buffer).await,
            Err(FrameError::TooLarge)
        ));
    }
}
