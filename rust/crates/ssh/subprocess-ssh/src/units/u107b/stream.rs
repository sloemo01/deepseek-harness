use dsh_prelude::tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use std::{
    io,
    pin::Pin,
    task::{Context, Poll},
};

use dsh_prelude::tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

type Message = io::Result<Vec<u8>>;

#[derive(Clone)]
pub(crate) struct CloseNotification(UnboundedSender<Message>);

impl CloseNotification {
    pub(crate) async fn wait(self) {
        self.0.closed().await;
    }
}

/// Unbounded byte writer with Node-stream-like nonblocking `write` semantics.
/// Backpressure is reported by the channel endpoints that consume the bytes;
/// user writes never suspend merely because allocation is still in progress.
pub struct ChannelWriter {
    sender: Option<UnboundedSender<Message>>,
}

impl ChannelWriter {
    pub(crate) fn peer_closed(&self) -> bool {
        self.sender
            .as_ref()
            .map_or(true, UnboundedSender::is_closed)
    }

    pub(crate) fn close_notification(&self) -> Option<CloseNotification> {
        self.sender.clone().map(CloseNotification)
    }

    pub(crate) fn send_error(&self, error: io::Error) {
        if let Some(sender) = &self.sender {
            let _ = sender.send(Err(error));
        }
    }
}

impl AsyncWrite for ChannelWriter {
    fn poll_write(
        mut self: Pin<&mut Self>,
        _cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        if buf.is_empty() {
            return Poll::Ready(Ok(0));
        }
        let Some(sender) = &self.sender else {
            return Poll::Ready(Err(io::Error::new(
                io::ErrorKind::WriteZero,
                "stream is closed",
            )));
        };
        match sender.send(Ok(buf.to_vec())) {
            Ok(()) => Poll::Ready(Ok(buf.len())),
            Err(_) => Poll::Ready(Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "stream peer is closed",
            ))),
        }
    }

    fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.sender = None;
        Poll::Ready(Ok(()))
    }
}

/// Unbounded byte reader. Dropping it immediately closes the peer writer,
/// which is the transport-closing signal the SSH stream contract relies on.
pub struct ChannelReader {
    receiver: UnboundedReceiver<Message>,
    current: Vec<u8>,
    position: usize,
    failed: bool,
}

impl ChannelReader {
    fn fill(&mut self, bytes: Vec<u8>) {
        self.current = bytes;
        self.position = 0;
    }
}

impl AsyncRead for ChannelReader {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        loop {
            if self.position < self.current.len() {
                let available = self.current.len() - self.position;
                let count = available.min(buf.remaining());
                buf.put_slice(&self.current[self.position..self.position + count]);
                self.position += count;
                if self.position == self.current.len() {
                    self.current.clear();
                    self.position = 0;
                }
                return Poll::Ready(Ok(()));
            }
            if self.failed {
                return Poll::Ready(Ok(()));
            }
            match self.receiver.poll_recv(cx) {
                Poll::Pending => return Poll::Pending,
                Poll::Ready(Some(Ok(bytes))) => {
                    if bytes.is_empty() {
                        continue;
                    }
                    self.fill(bytes);
                }
                Poll::Ready(Some(Err(error))) => {
                    self.failed = true;
                    return Poll::Ready(Err(error));
                }
                Poll::Ready(None) => return Poll::Ready(Ok(())),
            }
        }
    }
}

pub(crate) fn byte_channel() -> (ChannelWriter, ChannelReader) {
    let (sender, receiver) = unbounded_channel();
    (
        ChannelWriter {
            sender: Some(sender),
        },
        ChannelReader {
            receiver,
            current: Vec::new(),
            position: 0,
            failed: false,
        },
    )
}

/// Byte-mode duplex endpoint used for the optional fd-7 control channel.
pub struct ControlEndpoint {
    reader: ChannelReader,
    writer: ChannelWriter,
}

impl ControlEndpoint {
    pub(crate) fn into_split(self) -> (ChannelReader, ChannelWriter) {
        (self.reader, self.writer)
    }
}

impl AsyncRead for ControlEndpoint {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.reader).poll_read(cx, buf)
    }
}

impl AsyncWrite for ControlEndpoint {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.writer).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.writer).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.writer).poll_shutdown(cx)
    }
}

pub(crate) fn control_pair() -> (ControlEndpoint, ControlEndpoint) {
    let (first_write, first_read) = byte_channel();
    let (second_write, second_read) = byte_channel();
    (
        ControlEndpoint {
            reader: second_read,
            writer: first_write,
        },
        ControlEndpoint {
            reader: first_read,
            writer: second_write,
        },
    )
}
