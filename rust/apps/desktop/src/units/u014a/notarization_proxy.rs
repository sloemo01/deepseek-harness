//! Temporary macOS system-proxy mutation with crash recovery records.
//!
//! The command execution surface is a narrow local facade because this unit is
//! a library port of a Node packaging script; tests can inject a fake system
//! while production uses the exact `/usr/sbin/networksetup` operations.

use super::support::Result;
use dsh_prelude::serde::{Deserialize, Serialize};
use regex::Regex;
use std::{
    fs::{self, OpenOptions},
    future::Future,
    io::Write,
    net::{TcpStream, ToSocketAddrs},
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};
use url::Url;

pub const RECOVERY: &str = "pnpm --dir apps/desktop run restore:mac-proxy";
pub const NETWORKSETUP: &str = "/usr/sbin/networksetup";

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ProxyState {
    pub enabled: bool,
    pub server: String,
    pub port: u16,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ProxyRecord {
    pub pid: u64,
    pub service: String,
    pub http: ProxyState,
    pub https: ProxyState,
}

/// Host operations required by the proxy transaction. Keeping this seam local
/// avoids owning host-system abstractions that belong to another migration lane.
pub trait ProxyOperations {
    fn command(&self, executable: &str, args: &[&str]) -> Result<String>;
    fn reachable(&self, url: &Url) -> Result<()>;
    fn owner_alive(&self, pid: u64) -> Result<bool>;
}

#[derive(Clone, Copy, Debug, Default)]
pub struct SystemProxyOperations;

impl ProxyOperations for SystemProxyOperations {
    fn command(&self, executable: &str, args: &[&str]) -> Result<String> {
        let output = Command::new(executable)
            .args(args)
            .env_clear()
            .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")
            .env("LANG", "C")
            .output()
            .map_err(|error| format!("desktop package: cannot execute {executable}: {error}"))?;
        if !output.status.success() {
            return Err(format!(
                "desktop package: {} failed with status {}",
                executable, output.status
            ));
        }
        String::from_utf8(output.stdout)
            .map_err(|_| format!("desktop package: {executable} produced non-UTF-8 output"))
    }

    fn reachable(&self, url: &Url) -> Result<()> {
        let host = url
            .host_str()
            .unwrap_or("")
            .trim_matches(|character| character == '[' || character == ']')
            .to_string();
        let port = url.port().unwrap_or(80);
        let address = format!("{host}:{port}");
        let mut last_error = None;
        let addresses = address
            .to_socket_addrs()
            .map_err(|_| "desktop package: notarization proxy is unreachable".to_string())?;
        for address in addresses {
            match TcpStream::connect_timeout(&address, Duration::from_secs(5)) {
                Ok(_) => return Ok(()),
                Err(error) => last_error = Some(error),
            }
        }
        match last_error {
            Some(error) if error.kind() == std::io::ErrorKind::TimedOut => {
                Err("desktop package: notarization proxy connection timed out".to_string())
            }
            _ => Err("desktop package: notarization proxy is unreachable".to_string()),
        }
    }

    fn owner_alive(&self, pid: u64) -> Result<bool> {
        #[cfg(unix)]
        {
            let result = unsafe { libc::kill(pid as libc::pid_t, 0) };
            if result == 0 {
                return Ok(true);
            }
            let error = std::io::Error::last_os_error();
            if error.raw_os_error() == Some(libc::ESRCH) {
                return Ok(false);
            }
            return Err(format!(
                "desktop package: cannot inspect proxy owner: {error}"
            ));
        }
        #[cfg(not(unix))]
        {
            let _ = pid;
            Err("desktop package: proxy owner inspection requires POSIX".to_string())
        }
    }
}

#[cfg(unix)]
mod proxy_signals {
    use std::sync::atomic::{AtomicU64, Ordering};

    static ACTIVE_BITS: AtomicU64 = AtomicU64::new(0);
    static SIGINT_BITS: AtomicU64 = AtomicU64::new(0);
    static SIGTERM_BITS: AtomicU64 = AtomicU64::new(0);
    const MESSAGE: &[u8] = b"desktop package: waiting for notarization work to stop before restoring the system proxy\n";

    extern "C" fn interrupted(signal: libc::c_int) {
        let active = ACTIVE_BITS.load(Ordering::Acquire);
        if active == 0 {
            return;
        }
        match signal {
            libc::SIGINT => {
                SIGINT_BITS.fetch_or(active, Ordering::AcqRel);
            }
            libc::SIGTERM => {
                SIGTERM_BITS.fetch_or(active, Ordering::AcqRel);
            }
            _ => return,
        }
        // write(2) is async-signal-safe. Each registered Node listener in the
        // oracle prints once; repeat for the number of active transactions.
        for _ in 0..active.count_ones() {
            unsafe {
                libc::write(libc::STDERR_FILENO, MESSAGE.as_ptr().cast(), MESSAGE.len());
            }
        }
    }

    pub struct SignalGuard {
        bit: u64,
    }

    impl SignalGuard {
        pub fn install() -> Option<Self> {
            for _ in 0..64 {
                let active = ACTIVE_BITS.load(Ordering::Acquire);
                let free = (!active).trailing_zeros();
                if free >= 64 {
                    return None;
                }
                let bit = 1u64 << free;
                if ACTIVE_BITS
                    .compare_exchange(active, active | bit, Ordering::AcqRel, Ordering::Acquire)
                    .is_ok()
                {
                    if active == 0 {
                        unsafe {
                            libc::signal(
                                libc::SIGINT,
                                interrupted as *const () as libc::sighandler_t,
                            );
                            libc::signal(
                                libc::SIGTERM,
                                interrupted as *const () as libc::sighandler_t,
                            );
                        }
                    }
                    return Some(Self { bit });
                }
            }
            None
        }

        pub fn received(&self) -> Option<&'static str> {
            if SIGINT_BITS.load(Ordering::Acquire) & self.bit != 0 {
                Some("SIGINT")
            } else if SIGTERM_BITS.load(Ordering::Acquire) & self.bit != 0 {
                Some("SIGTERM")
            } else {
                None
            }
        }
    }

    impl Drop for SignalGuard {
        fn drop(&mut self) {
            SIGINT_BITS.fetch_and(!self.bit, Ordering::AcqRel);
            SIGTERM_BITS.fetch_and(!self.bit, Ordering::AcqRel);
            let remaining = ACTIVE_BITS.fetch_and(!self.bit, Ordering::AcqRel) & !self.bit;
            if remaining == 0 {
                unsafe {
                    libc::signal(libc::SIGINT, libc::SIG_DFL);
                    libc::signal(libc::SIGTERM, libc::SIG_DFL);
                }
            }
        }
    }
}

pub fn default_proxy_lock() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("Library")
        .join("Caches")
        .join("com.deepseek.harness")
        .join("notarization-proxy")
}

#[cfg(unix)]
fn lock_file(path: &Path) -> Result<fs::File> {
    use std::os::unix::io::AsRawFd;
    let file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|error| format!("desktop package: cannot open proxy lock: {error}"))?;
    let result = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    if result != 0 {
        let error = std::io::Error::last_os_error();
        let code = error.raw_os_error();
        if code == Some(libc::EAGAIN) || code == Some(libc::EWOULDBLOCK) {
            return Err(
                "desktop package: another run or proxy recovery is active; wait for it to finish"
                    .to_string(),
            );
        }
        return Err(format!(
            "desktop package: cannot lock proxy transaction: {error}"
        ));
    }
    Ok(file)
}

#[cfg(not(unix))]
fn lock_file(_path: &Path) -> Result<fs::File> {
    Err("desktop package: proxy transactions require POSIX flock".to_string())
}

pub async fn with_proxy_lock<T, Fut>(
    lock: impl AsRef<Path>,
    action: impl FnOnce() -> Fut,
) -> Result<T>
where
    Fut: Future<Output = Result<T>>,
{
    let lock = lock.as_ref();
    if let Some(parent) = lock.parent() {
        fs::create_dir_all(parent).map_err(|error| {
            format!("desktop package: cannot create proxy lock directory: {error}")
        })?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(parent, fs::Permissions::from_mode(0o700));
        }
    }
    // Keep this inode across transactions: unlinking it would allow two independent locks.
    let flock_path = PathBuf::from(format!("{}.flock", lock.to_string_lossy()));
    let _held = lock_file(&flock_path)?;
    action().await
}

pub fn read_proxy(service: &str, secure: bool, ops: &dyn ProxyOperations) -> Result<ProxyState> {
    let output = ops.command(
        NETWORKSETUP,
        &[
            if secure {
                "-getsecurewebproxy"
            } else {
                "-getwebproxy"
            },
            service,
        ],
    )?;
    let enabled = Regex::new(r"(?m)^Enabled: (Yes|No)$")
        .unwrap()
        .captures(&output)
        .and_then(|cap| cap.get(1));
    let server = Regex::new(r"(?m)^Server:[ \t]?(.*)$")
        .unwrap()
        .captures(&output)
        .and_then(|cap| cap.get(1));
    let port = Regex::new(r"(?m)^Port: (\d+)$")
        .unwrap()
        .captures(&output)
        .and_then(|cap| cap.get(1));
    if enabled.is_none()
        || server.is_none()
        || port.is_none()
        || !Regex::new(r"(?m)^Authenticated Proxy Enabled: 0$")
            .unwrap()
            .is_match(&output)
        || port.map_or(65536, |port| port.as_str().parse::<u32>().unwrap_or(65536)) > 65535
    {
        return Err(
            "desktop package: cannot preserve system proxy settings; authenticated proxies are unsupported"
                .to_string(),
        );
    }
    Ok(ProxyState {
        enabled: enabled.expect("checked").as_str() == "Yes",
        server: server.expect("checked").as_str().to_string(),
        port: port.expect("checked").as_str().parse().unwrap_or(0),
    })
}

pub fn active_service(ops: &dyn ProxyOperations) -> Result<String> {
    let route = ops.command("/sbin/route", &["-n", "get", "default"])?;
    let device = Regex::new(r"(?m)^\s*interface: (\S+)$")
        .unwrap()
        .captures(&route)
        .and_then(|captures| captures.get(1).map(|value| value.as_str().to_string()));
    let services = ops.command(NETWORKSETUP, &["-listnetworkserviceorder"])?;
    let pattern =
        Regex::new(r"(?m)^\(\d+\) (.+)\n\(Hardware Port: .+, Device: ([^)]+)\)$").unwrap();
    let matches: Vec<String> = pattern
        .captures_iter(&services)
        .filter(|captures| Some(captures[2].to_string()) == device)
        .map(|captures| captures[1].to_string())
        .collect();
    if device.is_none() || matches.len() != 1 {
        return Err(
            "desktop package: cannot identify one active network service for notarization proxy"
                .to_string(),
        );
    }
    Ok(matches[0].clone())
}

pub fn set_proxy(
    service: &str,
    secure: bool,
    state: &ProxyState,
    ops: &dyn ProxyOperations,
) -> Result<()> {
    let port = state.port.to_string();
    ops.command(
        NETWORKSETUP,
        &[
            if secure {
                "-setsecurewebproxy"
            } else {
                "-setwebproxy"
            },
            service,
            &state.server,
            &port,
            "off",
        ],
    )?;
    ops.command(
        NETWORKSETUP,
        &[
            if secure {
                "-setsecurewebproxystate"
            } else {
                "-setwebproxystate"
            },
            service,
            if state.enabled { "on" } else { "off" },
        ],
    )?;
    let actual = read_proxy(service, secure, ops)?;
    if actual != *state {
        return Err("desktop package: system proxy change did not take effect".to_string());
    }
    Ok(())
}

pub fn restore(record: &ProxyRecord, ops: &dyn ProxyOperations) -> Result<()> {
    let mut errors = Vec::new();
    for (secure, state) in [(false, &record.http), (true, &record.https)] {
        let result = if !state.enabled && state.server.is_empty() && state.port == 0 {
            ops.command(
                NETWORKSETUP,
                &[
                    if secure {
                        "-setsecurewebproxystate"
                    } else {
                        "-setwebproxystate"
                    },
                    &record.service,
                    "off",
                ],
            )
            .and_then(|_| {
                if read_proxy(&record.service, secure, ops)?.enabled {
                    Err("desktop package: system proxy disable did not take effect".to_string())
                } else {
                    Ok(())
                }
            })
        } else {
            set_proxy(&record.service, secure, state, ops)
        };
        if let Err(error) = result {
            errors.push(error);
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "desktop package: proxy restoration failed; retry {RECOVERY}: {}",
            errors.join("; ")
        ))
    }
}

fn valid_proxy_state(value: &Value) -> bool {
    let Some(state) = value.as_object() else {
        return false;
    };
    state.get("enabled").is_some_and(Value::is_boolean)
        && state
            .get("server")
            .and_then(Value::as_str)
            .is_some_and(|server| {
                !server
                    .chars()
                    .any(|character| matches!(character, '\r' | '\n' | '\0'))
            })
        && state
            .get("port")
            .and_then(Value::as_u64)
            .is_some_and(|port| port <= 65535)
}

use dsh_prelude::serde_json::Value;

pub fn read_record(lock: impl AsRef<Path>) -> Result<ProxyRecord> {
    let text = fs::read_to_string(lock.as_ref().join("original.json"))
        .map_err(|_| "desktop package: invalid proxy recovery record".to_string())?;
    let value: Value = dsh_prelude::serde_json::from_str(&text)
        .map_err(|_| "desktop package: invalid proxy recovery record".to_string())?;
    let Some(record) = value.as_object() else {
        return Err("desktop package: invalid proxy recovery record".to_string());
    };
    let service_valid = record
        .get("service")
        .and_then(Value::as_str)
        .is_some_and(|service| {
            !service.is_empty()
                && !service
                    .chars()
                    .any(|character| matches!(character, '\r' | '\n' | '\0'))
        });
    if record
        .get("pid")
        .and_then(Value::as_u64)
        .is_none_or(|pid| pid == 0)
        || !service_valid
        || !record.get("http").is_some_and(valid_proxy_state)
        || !record.get("https").is_some_and(valid_proxy_state)
    {
        return Err("desktop package: invalid proxy recovery record".to_string());
    }
    dsh_prelude::serde_json::from_value(value)
        .map_err(|_| "desktop package: invalid proxy recovery record".to_string())
}

/// Restore an interrupted run only after its owner exits; active or incomplete
/// records fail closed.
pub async fn restore_macos_notarization_proxy_with_ops(
    lock: impl AsRef<Path>,
    ops: &dyn ProxyOperations,
) -> Result<()> {
    let lock = lock.as_ref().to_path_buf();
    with_proxy_lock(&lock, || async {
        let record = read_record(&lock)?;
        if ops.owner_alive(record.pid)? {
            return Err(
                "desktop package: proxy owner is still running; wait for packaging to finish"
                    .to_string(),
            );
        }
        restore(&record, ops)?;
        fs::remove_dir_all(&lock).map_err(|error| {
            format!("desktop package: cannot remove proxy recovery record: {error}")
        })?;
        Ok(())
    })
    .await
}

pub async fn restore_macos_notarization_proxy(lock: impl AsRef<Path>) -> Result<()> {
    restore_macos_notarization_proxy_with_ops(lock, &SystemProxyOperations).await
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProxyReport {
    NotUsed,
    RestorationPending,
    Enabled,
    Restored,
    RestoreFailed,
}

fn write_private_new(path: &Path, contents: &str) -> Result<()> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .open(path)
        .map_err(|error| format!("desktop package: cannot write proxy recovery record: {error}"))?;
    file.write_all(contents.as_bytes())
        .and_then(|_| file.sync_all())
        .map_err(|error| format!("desktop package: cannot write proxy recovery record: {error}"))
}

/// Hold the system HTTP/HTTPS proxy until all callback work settles. Signal
/// interruption is represented cooperatively by cancellation of the action
/// future in Rust; restoration still runs in this function's cleanup path.
pub async fn with_macos_notarization_proxy<T, Fut>(
    proxy_url: Option<&str>,
    action: impl FnOnce() -> Fut,
    lock: impl AsRef<Path>,
    ops: &dyn ProxyOperations,
    report: impl Fn(ProxyReport),
) -> Result<T>
where
    Fut: Future<Output = Result<T>>,
{
    let Some(proxy_url) = proxy_url else {
        report(ProxyReport::NotUsed);
        return action().await;
    };
    let url = Url::parse(proxy_url)
        .map_err(|_| "desktop package: notarization proxy must be a valid URL".to_string())?;
    ops.reachable(&url)?;
    let lock = lock.as_ref().to_path_buf();
    with_proxy_lock(&lock, || async {
        match fs::create_dir(&lock) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                return Err(format!(
                    "desktop package: another run or interrupted proxy record exists; after its owner exits, run {RECOVERY}"
                ));
            }
            Err(error) => return Err(format!("desktop package: cannot create proxy recovery directory: {error}")),
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&lock, fs::Permissions::from_mode(0o700));
        }
        let mut original: Option<ProxyRecord> = None;
        let mut saved = false;
        #[cfg(unix)]
        let signal_guard = proxy_signals::SignalGuard::install();
        let outcome: Result<T> = async {
            let service = active_service(ops)?;
            let pac = ops.command(NETWORKSETUP, &["-getautoproxyurl", &service])?;
            let discovery = ops.command(NETWORKSETUP, &["-getproxyautodiscovery", &service])?;
            let socks = ops.command(NETWORKSETUP, &["-getsocksfirewallproxy", &service])?;
            if !Regex::new(r"(?m)^Enabled: No$").unwrap().is_match(&pac)
                || !Regex::new(r"(?m)^Auto Proxy Discovery: Off$").unwrap().is_match(&discovery)
                || !Regex::new(r"(?m)^Enabled: No$").unwrap().is_match(&socks)
            {
                return Err(
                    "desktop package: disable PAC, proxy discovery and SOCKS on the active service before configuring a notarization proxy"
                        .to_string(),
                );
            }
            let record = ProxyRecord {
                pid: std::process::id() as u64,
                service: service.clone(),
                http: read_proxy(&service, false, ops)?,
                https: read_proxy(&service, true, ops)?,
            };
            write_private_new(
                &lock.join("original.json"),
                &format!(
                    "{}\n",
                    dsh_prelude::serde_json::to_string(&record)
                        .map_err(|error| format!("desktop package: cannot encode proxy recovery record: {error}"))?
                ),
            )?;
            saved = true;
            original = Some(record);
            report(ProxyReport::RestorationPending);
            let state = ProxyState {
                enabled: true,
                server: url.host_str().unwrap_or("").trim_matches(|character| character == '[' || character == ']').to_string(),
                port: url.port().unwrap_or(80),
            };
            set_proxy(&service, false, &state, ops)?;
            set_proxy(&service, true, &state, ops)?;
            report(ProxyReport::Enabled);
            let result = action().await?;
            #[cfg(unix)]
            if let Some(signal) = signal_guard.as_ref().and_then(|guard| guard.received()) {
                return Err(format!("desktop package: interrupted by {signal}"));
            }
            Ok(result)
        }
        .await;

        let mut cleanup_error = None;
        if saved {
            if let Some(original) = &original {
                if let Err(error) = restore(original, ops) {
                    report(ProxyReport::RestoreFailed);
                    cleanup_error = Some(error);
                } else {
                    report(ProxyReport::Restored);
                }
            }
        }
        if cleanup_error.is_none() {
            if let Err(error) = fs::remove_dir_all(&lock) {
                cleanup_error = Some(format!("desktop package: cannot remove proxy recovery record: {error}"));
            }
        }
        match (outcome, cleanup_error) {
            (Ok(value), None) => Ok(value),
            (Err(work), None) => Err(work),
            (Ok(_), Some(cleanup)) => Err(cleanup),
            (Err(work), Some(cleanup)) => Err(format!(
                "desktop package: work and proxy cleanup failed; run {RECOVERY}: {work}; {cleanup}"
            )),
        }
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::futures;
    use std::{cell::RefCell, collections::HashMap, rc::Rc};

    struct Fake {
        states: Rc<RefCell<HashMap<&'static str, ProxyState>>>,
    }

    impl ProxyOperations for Fake {
        fn command(&self, executable: &str, args: &[&str]) -> Result<String> {
            if executable == "/sbin/route" {
                return Ok("  interface: en9\n".into());
            }
            if args[0] == "-listnetworkserviceorder" {
                return Ok("(1) Ethernet\n(Hardware Port: USB LAN, Device: en9)\n".into());
            }
            let key = if args[0].contains("secure") {
                "https"
            } else {
                "http"
            };
            let mut states = self.states.borrow_mut();
            let state = states.get_mut(key).unwrap();
            if args[0].starts_with("-get")
                && !matches!(
                    args[0],
                    "-getautoproxyurl" | "-getproxyautodiscovery" | "-getsocksfirewallproxy"
                )
            {
                return Ok(format!(
                    "Enabled: {}\nServer: {}\nPort: {}\nAuthenticated Proxy Enabled: 0\n",
                    if state.enabled { "Yes" } else { "No" },
                    state.server,
                    state.port
                ));
            }
            if args[0] == "-getautoproxyurl" {
                return Ok("URL: \nEnabled: No\n".into());
            }
            if args[0] == "-getproxyautodiscovery" {
                return Ok("Auto Proxy Discovery: Off\n".into());
            }
            if args[0] == "-getsocksfirewallproxy" {
                return Ok("Enabled: No\n".into());
            }
            if args[0].ends_with("state") {
                state.enabled = args[2] == "on";
            } else {
                state.server = args[2].into();
                state.port = args[3].parse().unwrap();
                state.enabled = true;
            }
            Ok(String::new())
        }
        fn reachable(&self, _url: &Url) -> Result<()> {
            Ok(())
        }
        fn owner_alive(&self, _pid: u64) -> Result<bool> {
            Ok(false)
        }
    }

    #[test]
    fn proxy_parser_accepts_networksetup_shape() {
        let fake = Fake {
            states: Rc::new(RefCell::new(HashMap::new())),
        };
        fake.states.borrow_mut().insert(
            "http",
            ProxyState {
                enabled: false,
                server: "old".into(),
                port: 3128,
            },
        );
        fake.states.borrow_mut().insert(
            "https",
            ProxyState {
                enabled: true,
                server: "secure".into(),
                port: 8080,
            },
        );
        assert_eq!(read_proxy("Ethernet", false, &fake).unwrap().port, 3128);
        assert_eq!(active_service(&fake).unwrap(), "Ethernet");
    }

    #[test]
    fn restoration_round_trips_state() {
        futures::executor::block_on(async {
            let root = std::env::temp_dir().join(format!("dsh-proxy-test-{}", std::process::id()));
            let _ = fs::remove_dir_all(&root);
            let lock = root.join("lock");
            let fake = Fake {
                states: Rc::new(RefCell::new(HashMap::new())),
            };
            fake.states.borrow_mut().insert(
                "http",
                ProxyState {
                    enabled: false,
                    server: "old".into(),
                    port: 3128,
                },
            );
            fake.states.borrow_mut().insert(
                "https",
                ProxyState {
                    enabled: true,
                    server: "secure".into(),
                    port: 8080,
                },
            );
            let original = fake.states.borrow().clone();
            with_macos_notarization_proxy(
                Some("http://localhost:8888"),
                || async { Ok(42) },
                &lock,
                &fake,
                |_| {},
            )
            .await
            .unwrap();
            assert_eq!(fake.states.borrow().clone(), original);
            assert!(!lock.exists());
            let _ = fs::remove_dir_all(root);
        });
    }
}
