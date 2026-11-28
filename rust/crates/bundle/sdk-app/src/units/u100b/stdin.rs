//! Non-consuming standard-input EOF observation.
//!
//! The TypeScript application listens for Node's stdin `end` event without
//! reading or resuming the stream. Rust has no passive stdin EOF future, so
//! this adapter polls the file descriptor/handle state and completes only when
//! the transport has drained every buffered byte and the input is at EOF.

use dsh_prelude::tokio::{self, sync::oneshot, task::JoinHandle, time::Duration};
use std::{
    future::Future,
    pin::Pin,
    task::{Context as TaskContext, Poll},
};

const POLL_INTERVAL: Duration = Duration::from_millis(5);

/// A future resolving when process stdin reaches EOF after buffered input is drained.
///
/// Dropping the future stops its polling task. The future never reads stdin, so
/// bytes remain available to the JSON-RPC transport that owns the stream.
pub struct StdinEof {
    receiver: oneshot::Receiver<()>,
    monitor: JoinHandle<()>,
}

impl Future for StdinEof {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<()> {
        match Pin::new(&mut self.receiver).poll(cx) {
            Poll::Ready(Ok(())) => Poll::Ready(()),
            Poll::Ready(Err(_)) | Poll::Pending => Poll::Pending,
        }
    }
}

impl Drop for StdinEof {
    fn drop(&mut self) {
        self.monitor.abort();
    }
}

/// Start observing process stdin without claiming its bytes.
///
/// The caller must be inside a Tokio runtime, as is every Cordis plugin
/// activation in the native launcher.
pub fn stdin_eof() -> StdinEof {
    let (sender, receiver) = oneshot::channel();
    let monitor = tokio::spawn(async move {
        loop {
            if stdin_at_eof() {
                let _ = sender.send(());
                break;
            }
            tokio::time::sleep(POLL_INTERVAL).await;
        }
    });
    StdinEof { receiver, monitor }
}

#[cfg(unix)]
fn stdin_at_eof() -> bool {
    use std::os::fd::AsRawFd;

    fd_at_eof(std::io::stdin().as_raw_fd())
}

#[cfg(unix)]
fn fd_at_eof(fd: libc::c_int) -> bool {
    let mut polled = libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    };
    let ready = unsafe { libc::poll(&mut polled, 1, 0) };
    if ready <= 0 {
        return false;
    }
    if polled.revents & libc::POLLNVAL != 0 {
        return true;
    }
    if polled.revents & (libc::POLLIN | libc::POLLPRI | libc::POLLHUP | libc::POLLERR) == 0 {
        return false;
    }

    let mut available: libc::c_int = 0;
    if unsafe { libc::ioctl(fd, libc::FIONREAD, &mut available) } == 0 {
        return available == 0;
    }

    regular_file_at_end(fd).unwrap_or_else(|| null_device(fd))
}

#[cfg(unix)]
fn regular_file_at_end(fd: libc::c_int) -> Option<bool> {
    let mut stat = unsafe { std::mem::zeroed::<libc::stat>() };
    if unsafe { libc::fstat(fd, &mut stat) } != 0 || (stat.st_mode & libc::S_IFMT) != libc::S_IFREG
    {
        return None;
    }
    let current = unsafe { libc::lseek(fd, 0, libc::SEEK_CUR) };
    if current < 0 {
        return None;
    }
    Some(current >= stat.st_size)
}

#[cfg(unix)]
fn null_device(fd: libc::c_int) -> bool {
    use std::os::unix::fs::MetadataExt;

    let mut fd_stat = unsafe { std::mem::zeroed::<libc::stat>() };
    if unsafe { libc::fstat(fd, &mut fd_stat) } != 0 {
        return false;
    }
    std::fs::metadata("/dev/null").is_ok_and(|metadata| {
        (fd_stat.st_mode & libc::S_IFMT) == libc::S_IFCHR
            && metadata.rdev() == fd_stat.st_rdev as u64
    })
}

#[cfg(windows)]
fn stdin_at_eof() -> bool {
    use windows_sys::Win32::{
        Foundation::{
            ERROR_BROKEN_PIPE, ERROR_INVALID_HANDLE, ERROR_PIPE_NOT_CONNECTED, GetLastError,
            INVALID_HANDLE_VALUE,
        },
        Storage::FileSystem::{
            FILE_CURRENT, FILE_TYPE_DISK, FILE_TYPE_PIPE, GetFileSizeEx, GetFileType,
            SetFilePointerEx,
        },
        System::{Console::GetStdHandle, Console::STD_INPUT_HANDLE, Pipes::PeekNamedPipe},
    };

    let handle = unsafe { GetStdHandle(STD_INPUT_HANDLE) };
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        return true;
    }
    match unsafe { GetFileType(handle) } {
        FILE_TYPE_PIPE => {
            let mut available = 0_u32;
            let ok = unsafe {
                PeekNamedPipe(
                    handle,
                    std::ptr::null_mut(),
                    0,
                    std::ptr::null_mut(),
                    &mut available,
                    std::ptr::null_mut(),
                )
            };
            if ok != 0 {
                return false;
            }
            matches!(
                unsafe { GetLastError() },
                ERROR_BROKEN_PIPE | ERROR_PIPE_NOT_CONNECTED | ERROR_INVALID_HANDLE
            )
        }
        FILE_TYPE_DISK => {
            let mut position = 0_i64;
            let mut size = 0_i64;
            (unsafe { SetFilePointerEx(handle, 0, &mut position, FILE_CURRENT) } != 0)
                && (unsafe { GetFileSizeEx(handle, &mut size) } != 0)
                && position >= size
        }
        _ => false,
    }
}

#[cfg(not(any(unix, windows)))]
fn stdin_at_eof() -> bool {
    false
}

#[cfg(all(test, unix))]
mod tests {
    use super::fd_at_eof;

    #[test]
    fn pipe_eof_waits_for_buffered_bytes_to_drain() {
        unsafe {
            let mut fds = [-1; 2];
            assert_eq!(libc::pipe(fds.as_mut_ptr()), 0);
            let [read, write] = fds;
            assert!(!fd_at_eof(read));

            assert_eq!(libc::write(write, b"x".as_ptr().cast(), 1), 1);
            assert_eq!(libc::close(write), 0);
            assert!(!fd_at_eof(read));

            let mut byte = 0_u8;
            assert_eq!(libc::read(read, (&mut byte as *mut u8).cast(), 1), 1);
            assert_eq!(byte, b'x');
            assert!(fd_at_eof(read));
            assert_eq!(libc::close(read), 0);
        }
    }

    #[test]
    fn empty_pipe_eof_is_observed_without_reading() {
        unsafe {
            let mut fds = [-1; 2];
            assert_eq!(libc::pipe(fds.as_mut_ptr()), 0);
            let [read, write] = fds;
            assert!(!fd_at_eof(read));
            assert_eq!(libc::close(write), 0);
            assert!(fd_at_eof(read));
            assert_eq!(libc::close(read), 0);
        }
    }
}
