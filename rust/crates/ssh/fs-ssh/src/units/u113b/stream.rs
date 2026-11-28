use super::{AbortSignal, RemoteFileSystem, SshFsResult, SshTextStreamId};
use dsh_prelude::futures::Stream;
use std::pin::Pin;
use std::task::{Context, Poll};

/// Pull-based remote UTF-8 text iterator.
///
/// The TypeScript provider exposes an async iterable. The migration transport
/// is synchronous, so this adapter preserves the same pull and close state
/// machine as a blocking Rust `Iterator` and `futures::Stream`: empty chunks
/// are not yielded, a final non-empty chunk is yielded, consumer drop or a
/// pull failure closes the remote iterator exactly once, and normal completion
/// does not issue a close request.
pub struct RemoteTextStream {
    filesystem: RemoteFileSystem,
    id: SshTextStreamId,
    signal: Option<AbortSignal>,
    ended: bool,
    terminated: bool,
    close_attempted: bool,
}

impl RemoteTextStream {
    pub(crate) fn new(
        filesystem: RemoteFileSystem,
        id: SshTextStreamId,
        signal: Option<AbortSignal>,
    ) -> Self {
        Self {
            filesystem,
            id,
            signal,
            ended: false,
            terminated: false,
            close_attempted: false,
        }
    }

    pub fn id(&self) -> &SshTextStreamId {
        &self.id
    }

    fn close_quietly(&mut self) {
        if self.close_attempted {
            return;
        }
        self.close_attempted = true;
        let _ = self.filesystem.stream_close(&self.id);
    }

    fn fail(&mut self) {
        self.terminated = true;
        self.close_quietly();
    }
}

impl Iterator for RemoteTextStream {
    type Item = SshFsResult<String>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.ended || self.terminated {
            return None;
        }
        loop {
            if let Err(error) = self.filesystem.check_abort(self.signal.as_ref()) {
                self.fail();
                return Some(Err(error));
            }
            match self.filesystem.stream_next(&self.id, self.signal.as_ref()) {
                Ok(next) => {
                    if next.done {
                        self.ended = true;
                    }
                    if next.value.is_empty() {
                        if self.ended {
                            return None;
                        }
                        continue;
                    }
                    return Some(Ok(next.value));
                }
                Err(error) => {
                    self.fail();
                    return Some(Err(error));
                }
            }
        }
    }
}

impl Stream for RemoteTextStream {
    type Item = SshFsResult<String>;

    fn poll_next(mut self: Pin<&mut Self>, _context: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        Poll::Ready(self.as_mut().get_mut().next())
    }
}

impl Drop for RemoteTextStream {
    fn drop(&mut self) {
        if !self.ended && !self.terminated {
            self.close_quietly();
        }
    }
}
