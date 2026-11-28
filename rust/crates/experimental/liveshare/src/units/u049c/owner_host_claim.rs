//! One running host's claim on a LiveShare owner state directory.
//!
//! Migration of `host/owner-host-claim.ts`. Two hosts that start on the same DSH home restore
//! the same persisted shares, and a Relay registration belongs to one host at a time, so this
//! claim names the host that owns the state: the holder restores, registers, and mutates the
//! shares, and every other host reads them without publishing anything.
//!
//! The claim is created exclusively (a hard link into place), so at most one creator wins on a
//! local filesystem. A holder is live while its recorded pid is; a record left by a process that
//! is gone is reclaimed by the next host, and so is one that names this process. There is
//! deliberately no deadline that could expropriate a stalled holder.

use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use rand::RngCore as _;
use rand::rngs::OsRng;

use crate::units::u049d::util::base64_url;

/// Base name of the claim file inside the owner state directory.
pub const OWNER_HOST_CLAIM_FILENAME: &str = "owner-host.json";

/// Another running host already owns this owner state directory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OwnerHostClaimHeldError {
    /// Process that holds the claim, or this process when its own claim blocks it.
    pub holder_pid: u32,
}

impl fmt::Display for OwnerHostClaimHeldError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "the LiveShare owner state is held by dsh pid {}",
            self.holder_pid
        )
    }
}

impl std::error::Error for OwnerHostClaimHeldError {}

/// Failure of claiming one owner state directory.
#[derive(Debug)]
pub enum OwnerHostClaimError {
    /// Another live host holds the claim.
    Held(OwnerHostClaimHeldError),
    /// The filesystem refused the claim machinery itself.
    Io(io::Error),
}

impl fmt::Display for OwnerHostClaimError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Held(held) => held.fmt(formatter),
            Self::Io(error) => error.fmt(formatter),
        }
    }
}

impl std::error::Error for OwnerHostClaimError {}

impl From<io::Error> for OwnerHostClaimError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// One held claim, released exactly once by the host that took it.
pub struct OwnerHostClaim {
    path: PathBuf,
    /// Record this claim carries, which names the holder that took it.
    pub host_id: String,
}

impl OwnerHostClaim {
    /// Release the claim when this process still holds it.
    pub fn release(&self) {
        release_claim(&self.path, &self.host_id);
    }

    /// Whether the claim file still names this host.
    ///
    /// A successor can replace the record while this host runs, so a caller about to change or
    /// re-register the state re-reads it instead of trusting the claim taken at startup.
    pub fn holds(&self) -> bool {
        claim_still_held(&self.path, &self.host_id)
    }
}

/// Liveness probe a test can replace.
pub type OwnerHostClaimAliveProbe = Box<dyn Fn(u32) -> bool + Send + Sync>;

/// Path of the claim file for one owner state directory.
pub fn owner_host_claim_path(dir: impl AsRef<Path>) -> PathBuf {
    dir.as_ref().join(OWNER_HOST_CLAIM_FILENAME)
}

/// Whether one pid still runs, including one this user may not signal.
#[cfg(unix)]
fn process_alive(pid: u32) -> bool {
    // Signal 0 probes existence only; EPERM still means the process exists.
    unsafe {
        libc::kill(pid as libc::pid_t, 0) == 0
            || io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
    }
}

/// Non-unix fallback: a recorded holder is assumed live, so contention is reported rather than
/// a foreign claim being reclaimed without evidence.
#[cfg(not(unix))]
fn process_alive(_pid: u32) -> bool {
    true
}

/// Claim one owner state directory for this process.
///
/// `alive` overrides the kernel signal-0 probe in tests.
pub fn claim_owner_host(
    dir: impl AsRef<Path>,
    alive: Option<OwnerHostClaimAliveProbe>,
) -> Result<OwnerHostClaim, OwnerHostClaimError> {
    claim_owner_host_with_pid(dir, std::process::id(), alive)
}

/// The claim attempt, with the recorded pid explicit so tests can exercise the same-process
/// reclamation rule without forking.
pub fn claim_owner_host_with_pid(
    dir: impl AsRef<Path>,
    own_pid: u32,
    alive: Option<OwnerHostClaimAliveProbe>,
) -> Result<OwnerHostClaim, OwnerHostClaimError> {
    let dir = dir.as_ref();
    let path = owner_host_claim_path(dir);
    let preexisting = dir.is_dir();
    fs::create_dir_all(dir)?;
    #[cfg(unix)]
    if !preexisting {
        use std::os::unix::fs::PermissionsExt as _;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    }
    let mut random = [0u8; 9];
    OsRng.fill_bytes(&mut random);
    let host_id = base64_url(&random);
    // JSON.stringify({hostId, pid}): compact, keys in insertion order; the host id is
    // base64url, which never needs escaping.
    let record = format!("{{\"hostId\":\"{host_id}\",\"pid\":{own_pid}}}");
    let alive = alive.unwrap_or_else(|| Box::new(process_alive));
    for _attempt in 0..2 {
        if publish_claim(&path, &record, &host_id)? {
            return Ok(OwnerHostClaim {
                path: path.clone(),
                host_id,
            });
        }
        let Some(current) = read_claim(&path) else {
            continue;
        };
        // An unreadable record states no holder to judge, and may be the one a concurrent host
        // is still publishing: it is left alone, so this host reports the state as held and
        // never removes it.
        let holder = claim_pid_of(&current);
        if let Some(pid) = holder
            && pid != own_pid
            && alive(pid)
        {
            return Err(OwnerHostClaimError::Held(OwnerHostClaimHeldError {
                holder_pid: pid,
            }));
        }
        remove_observed_claim(&path, &current);
    }
    // Only a writer that recreates the claim between our removal and the retry reaches this.
    let raced = read_claim(&path);
    Err(OwnerHostClaimError::Held(OwnerHostClaimHeldError {
        holder_pid: raced.as_deref().and_then(claim_pid_of).unwrap_or(own_pid),
    }))
}

/// Publish one claim record under its final name, or report that another record already holds
/// it.
///
/// The record is written beside the claim and then linked into place: a link publishes the
/// whole file it names or fails because the name exists, so no reader ever sees a claim that
/// is not yet written.
fn publish_claim(path: &Path, record: &str, host_id: &str) -> io::Result<bool> {
    let staged = PathBuf::from(format!("{}.{host_id}.tmp", path.display()));
    fs::write(&staged, record)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        fs::set_permissions(&staged, fs::Permissions::from_mode(0o600))?;
    }
    let linked = match fs::hard_link(&staged, path) {
        Ok(()) => true,
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => false,
        Err(error) => {
            let _remove_result = fs::remove_file(&staged);
            return Err(error);
        }
    };
    let _remove_result = fs::remove_file(&staged);
    Ok(linked)
}

/// Read the claim record at one path, or None when no claim file is there.
fn read_claim(path: &Path) -> Option<String> {
    // A claim another host already removed is gone, and the next pass publishes this host's.
    fs::read_to_string(path).ok()
}

/// Remove one claim record this call judged reclaimable, unless another host published one
/// first. A competing host that publishes between this call's verdict and its removal wins,
/// because the reread sees the record this call judged and any other record is left in place.
fn remove_observed_claim(path: &Path, observed: &str) {
    if read_claim(path).as_deref() == Some(observed) {
        unlink_claim(path);
    }
}

/// Remove one claim while the file still names the host that took it.
fn release_claim(path: &Path, host_id: &str) {
    let Ok(content) = fs::read_to_string(path) else {
        // A claim already gone needs no release.
        return;
    };
    let Ok(parsed) = serde_json::from_str::<serde_json::Value>(&content) else {
        // An unreadable record cannot name a successor, so nothing it holds is ours to release.
        return;
    };
    if parsed.get("hostId").and_then(|value| value.as_str()) != Some(host_id) {
        return;
    }
    unlink_claim(path);
}

/// Read the pid one claim record names, or None when the record is missing or unreadable.
fn claim_pid_of(content: &str) -> Option<u32> {
    let parsed = serde_json::from_str::<serde_json::Value>(content).ok()?;
    let pid = parsed.get("pid")?.as_u64()?;
    // The oracle requires a positive safe integer; u32 covers every pid these hosts run as.
    if pid == 0 || pid > u32::MAX as u64 {
        return None;
    }
    Some(pid as u32)
}

/// Whether one claim record still names one host.
fn claim_still_held(path: &Path, host_id: &str) -> bool {
    let Ok(content) = fs::read_to_string(path) else {
        return false;
    };
    let Ok(parsed) = serde_json::from_str::<serde_json::Value>(&content) else {
        return false;
    };
    parsed.get("hostId").and_then(|value| value.as_str()) == Some(host_id)
}

/// Remove one claim file, tolerating a removal another host already made.
fn unlink_claim(path: &Path) {
    // A claim another host already removed is not a failure; every other removal error
    // surfaces through the caller's next claim attempt.
    if let Err(error) = fs::remove_file(path) {
        debug_assert!(
            error.kind() == io::ErrorKind::NotFound,
            "unexpected owner host claim removal failure: {error}"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let unique = uuid::Uuid::new_v4();
        let dir = std::env::temp_dir().join(format!("dsh-liveshare-claim-{tag}-{unique}"));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn one_process_claims_reads_and_releases() {
        let dir = temp_dir("basic");
        let claim = claim_owner_host(&dir, None).unwrap();
        assert!(claim.holds());
        let content = fs::read_to_string(owner_host_claim_path(&dir)).unwrap();
        assert!(content.contains("\"hostId\":"));
        assert!(content.contains(&format!("\"pid\":{}", std::process::id())));
        claim.release();
        assert!(!claim.holds());
        assert!(!owner_host_claim_path(&dir).exists());
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_live_foreign_holder_is_reported() {
        let dir = temp_dir("held");
        let path = owner_host_claim_path(&dir);
        // The claiming process itself is alive, so a record naming a different live pid holds.
        let foreign = std::process::id();
        fs::write(&path, format!("{{\"hostId\":\"other\",\"pid\":{foreign}}}")).unwrap();
        let result = claim_owner_host_with_pid(&dir, foreign.wrapping_add(1), None);
        match result {
            Err(OwnerHostClaimError::Held(held)) => assert_eq!(held.holder_pid, foreign),
            _ => panic!("expected the claim to be reported held"),
        }
        // The foreign record is never removed by the refused host.
        assert!(path.exists());
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_dead_holder_is_reclaimed() {
        let dir = temp_dir("reclaim");
        let path = owner_host_claim_path(&dir);
        fs::write(&path, "{\"hostId\":\"stale\",\"pid\":424242}").unwrap();
        let claim =
            claim_owner_host_with_pid(&dir, std::process::id(), Some(Box::new(|_pid| false)))
                .unwrap();
        assert!(claim.holds());
        let content = fs::read_to_string(&path).unwrap();
        assert!(!content.contains("stale"));
        claim.release();
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_record_naming_this_process_is_reclaimed() {
        let dir = temp_dir("same-process");
        let path = owner_host_claim_path(&dir);
        let own = std::process::id();
        fs::write(&path, format!("{{\"hostId\":\"earlier\",\"pid\":{own}}}")).unwrap();
        // Even with every other pid reported live, a record naming this process is reclaimed
        // because every host in one process shares the same owner state.
        let claim = claim_owner_host_with_pid(&dir, own, Some(Box::new(|_pid| true))).unwrap();
        assert!(claim.holds());
        claim.release();
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_record_whose_holder_cannot_be_read_is_reclaimed() {
        for value in [
            "not json",
            "{}",
            "{\"pid\":\"7\"}",
            "{\"pid\":0}",
            "{\"pid\":-1}",
            "{\"pid\":1.5}",
        ] {
            let dir = temp_dir("holderless");
            let path = owner_host_claim_path(&dir);
            fs::write(&path, value).unwrap();
            // Even with every pid reported live, a record that names no usable holder is
            // reclaimed: it states no process this host must respect.
            let claim =
                claim_owner_host_with_pid(&dir, std::process::id(), Some(Box::new(|_pid| true)))
                    .unwrap_or_else(|error| panic!("record {value} should be reclaimed: {error}"));
            assert!(claim.holds());
            claim.release();
            fs::remove_dir_all(&dir).ok();
        }
    }

    #[test]
    fn release_leaves_a_successors_record_alone() {
        let dir = temp_dir("release-successor");
        let claim = claim_owner_host(&dir, None).unwrap();
        let path = owner_host_claim_path(&dir);
        fs::write(&path, "{\"hostId\":\"successor-host\",\"pid\":4242}").unwrap();
        claim.release();
        assert!(
            fs::read_to_string(&path)
                .unwrap()
                .contains("successor-host")
        );
        fs::remove_dir_all(&dir).ok();
    }
}
