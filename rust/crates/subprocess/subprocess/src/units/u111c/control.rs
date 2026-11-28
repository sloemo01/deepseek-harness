//! Inherited byte-channel protocol shared by subprocess launchers and children.

use std::env;
use std::io;

use tokio::io::{AsyncRead, AsyncWrite};

/// Child descriptor reserved for the optional subprocess control channel.
pub const SUBPROCESS_CONTROL_FD: i32 = 7;

/// Private launch marker consumed before a child executes application code.
pub const SUBPROCESS_CONTROL_ENV: &str = "DSH_SUBPROCESS_CONTROL";

/// Byte-mode duplex endpoint of the inherited control channel.
pub trait DuplexStream: AsyncRead + AsyncWrite + Unpin + Send {}

impl<T> DuplexStream for T where T: AsyncRead + AsyncWrite + Unpin + Send {}

/// Owned control-channel endpoint.
pub type ControlDuplex = Box<dyn DuplexStream>;

#[cfg(unix)]
fn open_control_fd() -> io::Result<ControlDuplex> {
    use std::os::fd::FromRawFd;

    // SAFETY: the launch marker was present, so the launcher contract states
    // that descriptor 7 is open, uniquely owned by this process, and not owned
    // by any other Rust object. Adopting it mirrors Node's `new Socket({ fd })`.
    let stream = unsafe { std::os::unix::net::UnixStream::from_raw_fd(SUBPROCESS_CONTROL_FD) };
    stream.set_nonblocking(true)?;
    Ok(Box::new(tokio::net::UnixStream::from_std(stream)?))
}

#[cfg(windows)]
fn open_control_fd() -> io::Result<ControlDuplex> {
    use std::os::windows::io::{FromRawHandle, RawHandle};

    unsafe extern "C" {
        fn _get_osfhandle(fd: i32) -> isize;
    }

    // Node/libuv numbers inherited Windows pipes through the CRT descriptor
    // table. Convert fd 7 back to its owned OS handle before adopting it.
    // SAFETY: `_get_osfhandle` only queries the CRT table; `from_raw_handle`
    // takes ownership solely after the marker contract has proven fd 7 valid.
    let handle = unsafe { _get_osfhandle(SUBPROCESS_CONTROL_FD) };
    if handle == -1 {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "inherited subprocess control descriptor is not open",
        ));
    }
    // SAFETY: the marker contract states that this handle is open and owned by
    // this process; the returned File closes it exactly once.
    let file = unsafe { std::fs::File::from_raw_handle(handle as RawHandle) };
    Ok(Box::new(tokio::fs::File::from_std(file)))
}

#[cfg(not(any(unix, windows)))]
fn open_control_fd() -> io::Result<ControlDuplex> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "inherited subprocess control channels are unsupported on this platform",
    ))
}

/// Consume the launch marker and open the inherited control pipe at fd 7.
///
/// The marker is removed before validation, exactly like the oracle: an absent
/// or invalid marker is consumed and every later open reports not inherited.
/// The returned stream owns the descriptor. Messages remain untrusted even
/// though the endpoint was inherited.
pub fn open_inherited_control_channel() -> io::Result<ControlDuplex> {
    let marker = env::var_os(SUBPROCESS_CONTROL_ENV);
    // SAFETY: this deliberately mutates process-global environment state to
    // implement the consume-once launch-marker protocol. Rust cannot prove the
    // process is single-threaded; callers must use it during child startup
    // before launching untrusted work, just as in the TypeScript oracle.
    unsafe { env::remove_var(SUBPROCESS_CONTROL_ENV) };
    if marker.as_deref() != Some(std::ffi::OsStr::new("pipe")) {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "subprocess control channel was not inherited",
        ));
    }
    open_control_fd()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Mutex, MutexGuard};

    static ENV_LOCK: Mutex<()> = Mutex::new(());

    fn env_lock() -> MutexGuard<'static, ()> {
        ENV_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    #[test]
    fn absent_or_invalid_launch_marker_is_consumed_before_rejection() {
        let _guard = env_lock();
        for marker in [None, Some("invalid")] {
            // SAFETY: the mutex serializes this test's process-environment use.
            unsafe {
                match marker {
                    Some(value) => env::set_var(SUBPROCESS_CONTROL_ENV, value),
                    None => env::remove_var(SUBPROCESS_CONTROL_ENV),
                }
            }
            let error = match open_inherited_control_channel() {
                Err(error) => error,
                Ok(_) => panic!("absent or invalid marker unexpectedly opened a control channel"),
            };
            assert_eq!(
                error.to_string(),
                "subprocess control channel was not inherited"
            );
            assert!(env::var_os(SUBPROCESS_CONTROL_ENV).is_none());
        }
    }
}
