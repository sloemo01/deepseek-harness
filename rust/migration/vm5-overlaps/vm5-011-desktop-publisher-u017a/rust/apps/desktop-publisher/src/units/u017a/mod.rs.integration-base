//! Migration unit `u017a`: Desktop release publication primitives.
//!
//! Implements strict CI route/config validation, retained release identity,
//! object digests, rollout metadata, idempotent publication decisions,
//! publication records, purge state recovery, and bounded COS operation
//! diagnostics. Cloud/API/network adapters remain narrow integration seams.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use dsh_prelude::serde_json::{Map, Value, json};

pub const DESKTOP_COS_REGION: &str = "ap-beijing";
pub const TRANSFER_TIMEOUT_MS: u64 = 900_000;
pub const PURGE_POLL_INTERVAL_MS: u64 = 15_000;
pub const PURGE_TIMEOUT_MS: u64 = 15 * 60_000;

/// Strict positive decimal workflow id, matching the publisher schemas.
pub fn positive_id(value: &str) -> bool {
    !value.is_empty() && !value.starts_with('0') && value.bytes().all(|byte| byte.is_ascii_digit())
}

/// Strict single-line value required for secrets and cloud names.
pub fn single_line(value: &str) -> bool {
    !value.is_empty() && !value.bytes().any(|byte| matches!(byte, b'\r' | b'\n' | 0))
}

/// Publication config after validation. Paths are absolute and every scalar
/// is a single nonempty line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DesktopPublishConfig {
    pub releases_root: PathBuf,
    pub bucket: String,
    pub region: String,
    pub edge_one_zone_id: Option<String>,
    pub secret_id: String,
    pub secret_key: String,
}

pub fn validate_publish_config(
    releases_root: &Path,
    bucket: &str,
    region: &str,
    edge_one_zone_id: Option<&str>,
    secret_id: &str,
    secret_key: &str,
) -> Result<DesktopPublishConfig, String> {
    if !releases_root.is_absolute() {
        return Err("expected an absolute path".into());
    }
    for (name, value) in [
        ("bucket", bucket),
        ("region", region),
        ("secretId", secret_id),
        ("secretKey", secret_key),
    ] {
        if !single_line(value) {
            return Err(format!("{name}: expected a single-line value"));
        }
    }
    if let Some(zone) = edge_one_zone_id {
        if !single_line(zone) {
            return Err("edgeOneZoneId: expected a single-line value".into());
        }
    }
    Ok(DesktopPublishConfig {
        releases_root: releases_root.to_path_buf(),
        bucket: bucket.into(),
        region: region.into(),
        edge_one_zone_id: edge_one_zone_id.map(str::to_owned),
        secret_id: secret_id.into(),
        secret_key: secret_key.into(),
    })
}

pub fn require_edge_one_zone_id(config: &DesktopPublishConfig) -> Result<&str, String> {
    config
        .edge_one_zone_id
        .as_deref()
        .ok_or_else(|| "Desktop publication requires an EdgeOne zone id".into())
}

/// Workflow route selected from repository inputs and run/job facts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DesktopPublishRoute {
    pub run_id: String,
    pub attempt: String,
    pub target: String,
    pub runners: BTreeMap<String, String>,
}

/// Parse and validate route JSON used by CI automation.
pub fn parse_publish_route(value: &Value) -> Result<DesktopPublishRoute, String> {
    let object = value.as_object().ok_or("publish route must be an object")?;
    let run_id = object
        .get("runId")
        .and_then(Value::as_str)
        .filter(|value| positive_id(value))
        .ok_or("publish route requires a positive runId")?;
    let attempt = object
        .get("attempt")
        .and_then(Value::as_str)
        .filter(|value| positive_id(value))
        .ok_or("publish route requires a positive attempt")?;
    let target = object
        .get("target")
        .and_then(Value::as_str)
        .filter(|value| matches!(*value, "mac-arm64" | "mac-x64" | "win-x64"))
        .ok_or("publish route target must be mac-arm64, mac-x64, or win-x64")?;
    let mut runners = BTreeMap::new();
    if let Some(entries) = object.get("runners").and_then(Value::as_object) {
        for (target, runner) in entries {
            let Some(name) = runner
                .get("runnerName")
                .and_then(Value::as_str)
                .or_else(|| runner.as_str())
            else {
                return Err("runner entries require a runnerName".into());
            };
            runners.insert(target.clone(), name.to_owned());
        }
    }
    Ok(DesktopPublishRoute {
        run_id: run_id.into(),
        attempt: attempt.into(),
        target: target.into(),
        runners,
    })
}

/// Location of one retained release attempt.
pub fn retained_desktop_path(root: &Path, run_id: &str, attempt: &str) -> Result<PathBuf, String> {
    if !positive_id(run_id) || !positive_id(attempt) {
        return Err("retained release path requires positive decimal run and attempt ids".into());
    }
    Ok(root.join(run_id).join(attempt))
}

/// Safe release filename accepted into retention.
pub fn safe_release_filename(name: &str) -> bool {
    let mut bytes = name.bytes();
    matches!(bytes.next(), Some(first) if first.is_ascii_alphanumeric())
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

/// Retained-source metadata written before copying release artifacts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DesktopRetainedSource {
    pub repository: String,
    pub workflow: String,
    pub run_id: String,
    pub attempt: String,
    pub target: String,
}

pub fn validate_retained_source(source: &DesktopRetainedSource) -> Result<(), String> {
    if !single_line(&source.repository)
        || !single_line(&source.workflow)
        || !single_line(&source.target)
    {
        return Err("retained source fields must be single-line values".into());
    }
    if !positive_id(&source.run_id) || !positive_id(&source.attempt) {
        return Err("retained source ids must be positive decimal strings".into());
    }
    Ok(())
}

/// Exact SHA-512 implementation (FIPS 180-4) for artifact object identity.
pub fn sha512_hex(data: &[u8]) -> String {
    const K: [u64; 80] = [
        0x428a2f98d728ae22,
        0x7137449123ef65cd,
        0xb5c0fbcfec4d3b2f,
        0xe9b5dba58189dbbc,
        0x3956c25bf348b538,
        0x59f111f1b605d019,
        0x923f82a4af194f9b,
        0xab1c5ed5da6d8118,
        0xd807aa98a3030242,
        0x12835b0145706fbe,
        0x243185be4ee4b28c,
        0x550c7dc3d5ffb4e2,
        0x72be5d74f27b896f,
        0x80deb1fe3b1696b1,
        0x9bdc06a725c71235,
        0xc19bf174cf692694,
        0xe49b69c19ef14ad2,
        0xefbe4786384f25e3,
        0x0fc19dc68b8cd5b5,
        0x240ca1cc77ac9c65,
        0x2de92c6f592b0275,
        0x4a7484aa6ea6e483,
        0x5cb0a9dcbd41fbd4,
        0x76f988da831153b5,
        0x983e5152ee66dfab,
        0xa831c66d2db43210,
        0xb00327c898fb213f,
        0xbf597fc7beef0ee4,
        0xc6e00bf33da88fc2,
        0xd5a79147930aa725,
        0x06ca6351e003826f,
        0x142929670a0e6e70,
        0x27b70a8546d22ffc,
        0x2e1b21385c26c926,
        0x4d2c6dfc5ac42aed,
        0x53380d139d95b3df,
        0x650a73548baf63de,
        0x766a0abb3c77b2a8,
        0x81c2c92e47edaee6,
        0x92722c851482353b,
        0xa2bfe8a14cf10364,
        0xa81a664bbc423001,
        0xc24b8b70d0f89791,
        0xc76c51a30654be30,
        0xd192e819d6ef5218,
        0xd69906245565a910,
        0xf40e35855771202a,
        0x106aa07032bbd1b8,
        0x19a4c116b8d2d0c8,
        0x1e376c085141ab53,
        0x2748774cdf8eeb99,
        0x34b0bcb5e19b48a8,
        0x391c0cb3c5c95a63,
        0x4ed8aa4ae3418acb,
        0x5b9cca4f7763e373,
        0x682e6ff3d6b2b8a3,
        0x748f82ee5defb2fc,
        0x78a5636f43172f60,
        0x84c87814a1f0ab72,
        0x8cc702081a6439ec,
        0x90befffa23631e28,
        0xa4506cebde82bde9,
        0xbef9a3f7b2c67915,
        0xc67178f2e372532b,
        0xca273eceea26619c,
        0xd186b8c721c0c207,
        0xeada7dd6cde0eb1e,
        0xf57d4f7fee6ed178,
        0x06f067aa72176fba,
        0x0a637dc5a2c898a6,
        0x113f9804bef90dae,
        0x1b710b35131c471b,
        0x28db77f523047d84,
        0x32caab7b40c72493,
        0x3c9ebe0a15c9bebc,
        0x431d67c49c100d4c,
        0x4cc5d4becb3e42b6,
        0x597f299cfc657e2a,
        0x5fcb6fab3ad6faec,
        0x6c44198c4a475817,
    ];
    let mut h = [
        0x6a09e667f3bcc908u64,
        0xbb67ae8584caa73b,
        0x3c6ef372fe94f82b,
        0xa54ff53a5f1d36f1,
        0x510e527fade682d1,
        0x9b05688c2b3e6c1f,
        0x1f83d9abfb41bd6b,
        0x5be0cd19137e2179,
    ];
    let bit_len = (data.len() as u128) * 8;
    let mut padded = data.to_vec();
    padded.push(0x80);
    while padded.len() % 128 != 112 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());
    for block in padded.chunks_exact(128) {
        let mut w = [0u64; 80];
        for i in 0..16 {
            w[i] = u64::from_be_bytes(block[i * 8..i * 8 + 8].try_into().expect("eight bytes"));
        }
        for i in 16..80 {
            let s0 = w[i - 15].rotate_right(1) ^ w[i - 15].rotate_right(8) ^ (w[i - 15] >> 7);
            let s1 = w[i - 2].rotate_right(19) ^ w[i - 2].rotate_right(61) ^ (w[i - 2] >> 6);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..80 {
            let s1 = e.rotate_right(14) ^ e.rotate_right(18) ^ e.rotate_right(41);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(28) ^ a.rotate_right(34) ^ a.rotate_right(39);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }
    h.iter().map(|word| format!("{word:016x}")).collect()
}

/// Size/digest identity of a remote object or local artifact.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DesktopObjectDigest {
    pub size: u64,
    pub sha512: String,
}

pub fn artifact_digest(bytes: &[u8]) -> DesktopObjectDigest {
    DesktopObjectDigest {
        size: bytes.len() as u64,
        sha512: sha512_hex(bytes),
    }
}

pub fn same_digest(
    left: Option<&DesktopObjectDigest>,
    right: Option<&DesktopObjectDigest>,
) -> bool {
    left == right
}

/// One release artifact selected for upload.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DesktopUploadArtifact {
    pub local_path: PathBuf,
    pub object_key: String,
    pub content_type: Option<String>,
    pub content_disposition: Option<String>,
}

/// Publication operation decision for one artifact.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArtifactPublication {
    AlreadyPublished,
    UploadRequired,
    RemoteMismatch,
}

pub fn artifact_publication(
    local: &DesktopObjectDigest,
    remote: Option<&DesktopObjectDigest>,
) -> ArtifactPublication {
    match remote {
        None => ArtifactPublication::UploadRequired,
        Some(remote) if remote == local => ArtifactPublication::AlreadyPublished,
        Some(_) => ArtifactPublication::RemoteMismatch,
    }
}

/// Durable publication record used to resume repeated workflow attempts.
#[derive(Clone, Debug, PartialEq)]
pub struct DesktopPublicationRecord {
    pub repository: String,
    pub workflow: String,
    pub run_id: String,
    pub attempt: String,
    pub target: String,
    pub objects: BTreeMap<String, DesktopObjectDigest>,
    pub completed_at: Option<String>,
}

pub fn publication_record_json(record: &DesktopPublicationRecord) -> Value {
    let objects = record
        .objects
        .iter()
        .map(|(key, digest)| {
            (
                key.clone(),
                json!({"size":digest.size,"sha512":digest.sha512}),
            )
        })
        .collect::<Map<_, _>>();
    json!({
        "repository":record.repository,
        "workflow":record.workflow,
        "runId":record.run_id,
        "attempt":record.attempt,
        "target":record.target,
        "objects":Value::Object(objects),
        "completedAt":record.completed_at,
    })
}

/// Whether an earlier completed record is the same publication attempt.
pub fn was_attempt_published(
    record: &DesktopPublicationRecord,
    run_id: &str,
    attempt: &str,
    target: &str,
) -> bool {
    record.run_id == run_id
        && record.attempt == attempt
        && record.target == target
        && record.completed_at.is_some()
}

/// Rollout metadata in the exact update-feed shape.
#[derive(Clone, Debug, PartialEq)]
pub struct DesktopRolloutMetadata {
    pub version: String,
    pub percentage: u8,
    pub artifacts: BTreeMap<String, DesktopObjectDigest>,
}

pub fn validate_rollout_percentage(percentage: u8) -> Result<u8, String> {
    if percentage <= 100 {
        Ok(percentage)
    } else {
        Err("rollout percentage must be between 0 and 100".into())
    }
}

pub fn rollout_feed_json(metadata: &DesktopRolloutMetadata) -> Value {
    let artifacts = metadata
        .artifacts
        .iter()
        .map(|(target, digest)| {
            (
                target.clone(),
                json!({"size":digest.size,"sha512":digest.sha512}),
            )
        })
        .collect::<Map<_, _>>();
    json!({"version":metadata.version,"percentage":metadata.percentage,"artifacts":Value::Object(artifacts)})
}

/// Purge lifecycle statuses retained across CI jobs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DesktopPurgeStatus {
    Pending,
    Processing,
    Complete,
    Failed,
    Timeout,
    Canceled,
}

impl DesktopPurgeStatus {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "pending" => Some(Self::Pending),
            "processing" => Some(Self::Processing),
            "complete" => Some(Self::Complete),
            "failed" => Some(Self::Failed),
            "timeout" => Some(Self::Timeout),
            "canceled" => Some(Self::Canceled),
            _ => None,
        }
    }

    pub fn terminal_failure(self) -> bool {
        matches!(self, Self::Failed | Self::Timeout | Self::Canceled)
    }
}

/// Recovery decision for a previously submitted purge.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PurgeRecovery {
    ReuseComplete,
    AwaitExisting,
    Resubmit(String),
}

pub fn recover_purge(status: Option<&str>, elapsed_ms: u64) -> Result<PurgeRecovery, String> {
    let Some(status) = status else {
        return Ok(PurgeRecovery::Resubmit("no previous purge record".into()));
    };
    let Some(parsed) = DesktopPurgeStatus::parse(status) else {
        return Ok(PurgeRecovery::Resubmit(format!(
            "unknown purge status {status}"
        )));
    };
    if parsed == DesktopPurgeStatus::Complete {
        return Ok(PurgeRecovery::ReuseComplete);
    }
    if parsed.terminal_failure() {
        return Ok(PurgeRecovery::Resubmit(format!("previous purge {status}")));
    }
    if elapsed_ms >= PURGE_TIMEOUT_MS {
        return Err("Desktop purge timed out".into());
    }
    Ok(PurgeRecovery::AwaitExisting)
}

/// Public COS error classification. Credentials and internal details never
/// enter public diagnostics; provider code names are preserved only on allowlist.
pub fn desktop_publication_failure(code: &str, phase: &str) -> (String, String) {
    const PUBLIC_CODES: &[&str] = &[
        "AccessDenied",
        "InternalError",
        "NoSuchBucket",
        "BadDigest",
        "SignatureDoesNotMatch",
        "NoSuchKey",
        "RequestTimeout",
        "ServiceUnavailable",
        "SlowDown",
    ];
    let public_code = if PUBLIC_CODES.contains(&code) {
        code
    } else {
        "CloudOperationFailed"
    };
    (
        public_code.into(),
        format!("Desktop publication failed during {phase}: {public_code}"),
    )
}

/// Website approval key is deliberately derived from immutable artifact
/// identity, not mutable object state.
pub fn website_approval(
    bucket: &str,
    digests: impl IntoIterator<Item = DesktopObjectDigest>,
) -> String {
    let mut combined = bucket.as_bytes().to_vec();
    let mut rows = digests.into_iter().collect::<Vec<_>>();
    rows.sort_by(|left, right| left.sha512.cmp(&right.sha512));
    for digest in rows {
        combined.extend_from_slice(digest.sha512.as_bytes());
        combined.extend_from_slice(&digest.size.to_be_bytes());
    }
    sha512_hex(&combined)[..32].to_owned()
}

/// Deduplicate cache purge paths while preserving root-first lexical order.
pub fn normalized_purge_paths(paths: Vec<String>) -> Vec<String> {
    paths
        .into_iter()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha512_matches_known_vector() {
        assert_eq!(
            sha512_hex(b"abc"),
            "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f"
        );
    }

    #[test]
    fn digest_states_are_exact() {
        let digest = artifact_digest(b"abc");
        assert_eq!(
            artifact_publication(&digest, None),
            ArtifactPublication::UploadRequired
        );
        assert_eq!(
            artifact_publication(&digest, Some(&digest)),
            ArtifactPublication::AlreadyPublished
        );
    }

    #[test]
    fn unknown_purge_status_causes_resubmission() {
        assert!(matches!(
            recover_purge(Some("mystery"), 0),
            Ok(PurgeRecovery::Resubmit(_))
        ));
    }
}
