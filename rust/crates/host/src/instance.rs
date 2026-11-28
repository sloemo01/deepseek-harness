//! Process-lifetime desktop ownership and activation routing.
//!
//! Oracles: `apps/desktop/src/single-instance.ts` (Electron
//! `requestSingleInstanceLock` plus `second-instance`) and the `open-url` and
//! `activate` handlers in `apps/desktop/src/main.ts`. A later launch never
//! carries workspace state; the owner only focuses its existing window.

use std::{
    fs::{self, File},
    io::{self, BufRead, BufReader, Write},
    path::{Path, PathBuf},
};

/// URL scheme the desktop shell registers.
pub const DEEP_LINK_SCHEME: &str = "dsh";

/// Activation requested by the platform or by a later launch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Activation {
    /// Focus (or recreate) the primary window.
    Focus,
}

/// Map a platform URL to an activation. Unknown `dsh:` URLs are accepted by
/// the platform registration but intentionally ignored.
pub fn deep_link(url: &str) -> Option<Activation> {
    matches!(url, "dsh://open" | "dsh://open/").then_some(Activation::Focus)
}

/// Wire message a later launch sends to the owner. URLs are forwarded only
/// after validation so the owner never parses untrusted argv.
fn encode(activation: &Activation) -> &'static [u8] {
    match activation {
        Activation::Focus => b"focus\n",
    }
}

fn decode(line: &str) -> Option<Activation> {
    (line == "focus").then_some(Activation::Focus)
}

/// Outcome of claiming desktop ownership.
pub enum Claim {
    /// This process owns the desktop profile; accept later launches with it.
    Primary(Owner),
    /// Another process owns it and was asked to focus.
    Forwarded,
}

/// Held for the lifetime of the owning process.
pub struct Owner {
    _lock: File,
    #[cfg(unix)]
    listener: std::os::unix::net::UnixListener,
    socket: PathBuf,
}

impl Owner {
    /// Serve later launches on a dedicated thread until the process exits.
    #[cfg(unix)]
    pub fn accept(self, mut on_activation: impl FnMut(Activation) + Send + 'static) {
        std::thread::Builder::new()
            .name("dsh-single-instance".into())
            .spawn(move || {
                for stream in self.listener.incoming() {
                    let Ok(stream) = stream else { continue };
                    let mut line = String::new();
                    let read = BufReader::new(stream.take_limit()).read_line(&mut line);
                    if read.is_ok()
                        && let Some(activation) = decode(line.trim_end())
                    {
                        on_activation(activation);
                    }
                }
                let _keep = &self;
            })
            .expect("spawn single-instance listener");
    }

    pub fn socket(&self) -> &Path {
        &self.socket
    }
}

impl Drop for Owner {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.socket);
    }
}

#[cfg(unix)]
trait TakeLimit {
    fn take_limit(self) -> io::Take<std::os::unix::net::UnixStream>;
}

#[cfg(unix)]
impl TakeLimit for std::os::unix::net::UnixStream {
    fn take_limit(self) -> io::Take<Self> {
        use std::io::Read;
        let _ = self.set_read_timeout(Some(std::time::Duration::from_secs(2)));
        self.take(64)
    }
}

/// Claim ownership under `directory` (created with owner-only permissions),
/// or forward `activation` to the current owner.
///
/// An advisory lock decides ownership atomically; the socket only carries
/// activation, so a stale socket from a crashed owner is replaced safely.
#[cfg(unix)]
pub fn claim(directory: &Path, activation: &Activation) -> io::Result<Claim> {
    use std::os::{fd::AsRawFd, unix::fs::DirBuilderExt, unix::net::UnixListener};
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(directory)?;
    let lock = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(directory.join("instance.lock"))?;
    let socket = socket_path(directory);
    // SAFETY: flock on a descriptor we own.
    if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::WouldBlock {
            return Err(error);
        }
        let mut stream = std::os::unix::net::UnixStream::connect(&socket)?;
        stream.write_all(encode(activation))?;
        return Ok(Claim::Forwarded);
    }
    match fs::remove_file(&socket) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    let listener = UnixListener::bind(&socket)?;
    fs::set_permissions(&socket, std::os::unix::fs::PermissionsExt::from_mode(0o600))?;
    Ok(Claim::Primary(Owner {
        _lock: lock,
        listener,
        socket,
    }))
}

/// `sockaddr_un` paths are limited to about 104 bytes; long profile
/// directories use a per-user, per-directory name under `/tmp` instead.
#[cfg(unix)]
fn socket_path(directory: &Path) -> PathBuf {
    use std::os::unix::ffi::OsStrExt;
    const MAX_SOCKET_PATH: usize = 100;
    let preferred = directory.join("instance.sock");
    if preferred.as_os_str().len() < MAX_SOCKET_PATH {
        return preferred;
    }
    let hash = directory
        .as_os_str()
        .as_bytes()
        .iter()
        .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
            (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
        });
    // SAFETY: getuid has no preconditions.
    let uid = unsafe { libc::getuid() };
    PathBuf::from(format!("/tmp/dsh-{uid}-{hash:016x}.sock"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::mpsc, time::Duration};

    #[test]
    fn only_open_deep_links_focus() {
        assert_eq!(deep_link("dsh://open"), Some(Activation::Focus));
        assert_eq!(deep_link("dsh://open/"), Some(Activation::Focus));
        for url in [
            "dsh://open/session/1",
            "dsh://settings",
            "https://open",
            "dsh:open",
        ] {
            assert_eq!(deep_link(url), None, "{url}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn later_launches_forward_focus_to_the_owner() {
        let directory = std::env::temp_dir().join(format!("dsh-instance-{}", uuid::Uuid::new_v4()));
        let Claim::Primary(owner) = claim(&directory, &Activation::Focus).unwrap() else {
            panic!("first claim must own the profile");
        };
        let (sender, received) = mpsc::channel();
        owner.accept(move |activation| {
            let _ = sender.send(activation);
        });
        assert!(matches!(
            claim(&directory, &Activation::Focus).unwrap(),
            Claim::Forwarded
        ));
        assert_eq!(
            received.recv_timeout(Duration::from_secs(5)).unwrap(),
            Activation::Focus
        );
        let _ = fs::remove_dir_all(directory);
    }
}
