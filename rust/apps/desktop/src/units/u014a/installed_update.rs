//! Local-only installed-update qualification allocation, journal inspection,
//! and immutable evidence collection.

use super::support::{Result, valid_semver};
use dsh_prelude::chrono::{DateTime, SecondsFormat, Utc};
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{Map, Value, json};
use rand::RngCore;
use regex::Regex;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct InstalledUpdateSource {
    pub version: String,
    pub commit: String,
    #[serde(rename = "dirtyFiles")]
    pub dirty_files: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct InstalledUpdateRun {
    #[serde(rename = "schemaVersion")]
    pub schema_version: u8,
    pub id: String,
    pub root: String,
    #[serde(rename = "createdAt")]
    pub created_at: String,
    pub source: InstalledUpdateSource,
    pub versions: [String; 2],
    #[serde(rename = "appId")]
    pub app_id: String,
    #[serde(rename = "productName")]
    pub product_name: String,
    pub environment: String,
    pub origin: String,
    pub bucket: String,
    #[serde(rename = "feedKey")]
    pub feed_key: String,
    #[serde(rename = "binPrefix")]
    pub bin_prefix: String,
}

fn iso_now() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn random_hex(bytes: usize) -> String {
    let mut data = vec![0; bytes];
    rand::thread_rng().fill_bytes(&mut data);
    hex::encode(data)
}

fn write_private_new(path: &Path, contents: &str) -> std::io::Result<()> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(contents.as_bytes())?;
    file.sync_all()
}

fn lexical_absolute(path: &Path) -> PathBuf {
    let joined = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("/"))
            .join(path)
    };
    let mut normalized = PathBuf::new();
    for component in joined.components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                normalized.pop();
            }
            other => normalized.push(other.as_os_str()),
        }
    }
    normalized
}

fn make_temp_child(parent: &Path, prefix: &str) -> std::io::Result<PathBuf> {
    for _ in 0..100 {
        let candidate = parent.join(format!("{prefix}{}", random_hex(6)));
        match fs::create_dir(&candidate) {
            Ok(()) => return Ok(candidate),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        "could not allocate a unique temporary directory",
    ))
}

pub fn validate_versions(versions: &[String; 2]) -> Result<()> {
    let pattern =
        Regex::new(r"^\d+\.\d+\.\d+-(?:nightly\.[0-9.]+|[0-9A-Za-z.-]+\.\d{8}\.[1-9]\d*)$")
            .unwrap();
    let valid = versions.iter().all(|version| {
        valid_semver(version).as_deref() == Some(version.as_str()) && pattern.is_match(version)
    });
    let ordered = match (
        valid_semver(&versions[0]).and_then(|version| semver::Version::parse(&version).ok()),
        valid_semver(&versions[1]).and_then(|version| semver::Version::parse(&version).ok()),
    ) {
        (Some(first), Some(second)) => second > first,
        _ => false,
    };
    if !valid || !ordered {
        return Err(
            "installed update: two increasing dated test versions are required".to_string(),
        );
    }
    Ok(())
}

/// Allocate a new local test namespace and retain its manifest without
/// reading release credentials or performing any remote operation.
pub async fn create_installed_update_run(
    parent: impl AsRef<Path>,
    versions: [String; 2],
    source: InstalledUpdateSource,
) -> Result<InstalledUpdateRun> {
    validate_versions(&versions)?;
    if valid_semver(&source.version).is_none()
        || !Regex::new(r"^[a-f0-9]{40,64}$")
            .unwrap()
            .is_match(&source.commit)
    {
        return Err(
            "installed update: valid source version and Git commit are required".to_string(),
        );
    }
    let parent = parent.as_ref();
    fs::create_dir_all(parent)
        .map_err(|error| format!("installed update: cannot create material parent: {error}"))?;
    let resolved_parent = lexical_absolute(parent);
    let root = make_temp_child(&resolved_parent, "installed-update-").map_err(|error| {
        format!("installed update: cannot allocate material directory: {error}")
    })?;
    let id = random_hex(12);
    let run = InstalledUpdateRun {
        schema_version: 1,
        app_id: format!("com.deepseek.dsh.qualification.q{id}"),
        product_name: format!("DSH Update Test {id}"),
        environment: "test".to_string(),
        origin: "https://download-test.deepseek.com".to_string(),
        bucket: "bj-toc-download-test-1320056602".to_string(),
        feed_key: format!("dsh-desk/feeds/qualification/{id}/win-x64/nightly.yml"),
        bin_prefix: format!("dsh-desk/bin/qualification/{id}/win-x64"),
        root: root.to_string_lossy().into_owned(),
        created_at: iso_now(),
        source,
        versions,
        id,
    };
    let body = format!(
        "{}\n",
        dsh_prelude::serde_json::to_string_pretty(&run)
            .map_err(|error| format!("installed update: cannot encode run manifest: {error}"))?
    );
    write_private_new(&root.join("run.json"), &body)
        .map_err(|error| format!("installed update: cannot retain run manifest: {error}"))?;
    Ok(run)
}

fn valid_iso_time(value: &str) -> bool {
    DateTime::parse_from_rfc3339(value)
        .ok()
        .is_some_and(|time| time.to_rfc3339_opts(SecondsFormat::Millis, true) == value)
}

fn hex_regex(value: &str, pattern: &str) -> bool {
    Regex::new(pattern).unwrap().is_match(value)
}

/// Load a retained manifest and reject altered destinations or application identities.
pub async fn read_installed_update_run(path: impl AsRef<Path>) -> Result<InstalledUpdateRun> {
    let path = path.as_ref();
    let text = fs::read_to_string(path)
        .map_err(|error| format!("installed update: cannot read run manifest: {error}"))?;
    let value: Value = dsh_prelude::serde_json::from_str(&text)
        .map_err(|_| "installed update: invalid run manifest".to_string())?;
    let Some(row) = value.as_object() else {
        return Err("installed update: invalid run manifest".to_string());
    };
    let id = row.get("id").and_then(Value::as_str).unwrap_or("");
    let root_matches = row.get("root").and_then(Value::as_str)
        == Some(
            lexical_absolute(path.parent().unwrap_or_else(|| Path::new("")))
                .to_string_lossy()
                .as_ref(),
        );
    let versions_valid = row
        .get("versions")
        .and_then(Value::as_array)
        .is_some_and(|versions| {
            versions.len() == 2 && versions.iter().all(|version| version.is_string())
        });
    if row.get("schemaVersion") != Some(&Value::from(1))
        || !hex_regex(id, r"^[a-f0-9]{24}$")
        || !root_matches
        || row.get("environment").and_then(Value::as_str) != Some("test")
        || row.get("origin").and_then(Value::as_str) != Some("https://download-test.deepseek.com")
        || row.get("bucket").and_then(Value::as_str) != Some("bj-toc-download-test-1320056602")
        || row.get("appId").and_then(Value::as_str)
            != Some(&format!("com.deepseek.dsh.qualification.q{id}"))
        || row.get("productName").and_then(Value::as_str) != Some(&format!("DSH Update Test {id}"))
        || row.get("feedKey").and_then(Value::as_str)
            != Some(&format!(
                "dsh-desk/feeds/qualification/{id}/win-x64/nightly.yml"
            ))
        || row.get("binPrefix").and_then(Value::as_str)
            != Some(&format!("dsh-desk/bin/qualification/{id}/win-x64"))
        || !versions_valid
    {
        return Err(
            "installed update: manifest identity, location, versions, or test destination changed"
                .to_string(),
        );
    }
    let versions_array = row
        .get("versions")
        .and_then(Value::as_array)
        .expect("checked");
    let versions = [
        versions_array[0].as_str().expect("checked").to_string(),
        versions_array[1].as_str().expect("checked").to_string(),
    ];
    validate_versions(&versions)?;
    let Some(source) = row.get("source").and_then(Value::as_object) else {
        return Err("installed update: missing source version and commit".to_string());
    };
    let dirty_valid = source
        .get("dirtyFiles")
        .and_then(Value::as_array)
        .is_some_and(|files| files.iter().all(Value::is_string));
    if source
        .get("version")
        .and_then(Value::as_str)
        .and_then(valid_semver)
        .is_none()
        || source
            .get("commit")
            .and_then(Value::as_str)
            .is_none_or(|commit| !hex_regex(commit, r"^[a-f0-9]{40,64}$"))
        || !dirty_valid
        || row
            .get("createdAt")
            .and_then(Value::as_str)
            .is_none_or(|created| !valid_iso_time(created))
    {
        return Err(
            "installed update: invalid source version, commit, file list, or creation time"
                .to_string(),
        );
    }
    dsh_prelude::serde_json::from_value(value)
        .map_err(|_| "installed update: invalid run manifest".to_string())
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct JournalRecord {
    pub pid: u64,
    pub sequence: u64,
    pub time: String,
    pub version: String,
    pub event: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub phase: Option<String>,
    #[serde(rename = "targetVersion", skip_serializing_if = "Option::is_none")]
    pub target_version: Option<String>,
    #[serde(rename = "failedOperation", skip_serializing_if = "Option::is_none")]
    pub failed_operation: Option<String>,
    #[serde(rename = "errorCode", skip_serializing_if = "Option::is_none")]
    pub error_code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub percent: Option<u64>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct InstalledUpdateObservation {
    pub file: String,
    pub sequence: u64,
    pub time: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct InstalledUpdateEvidence {
    #[serde(rename = "schemaVersion")]
    pub schema_version: u8,
    pub versions: [String; 2],
    #[serde(rename = "filesRead")]
    pub files_read: usize,
    #[serde(rename = "recordedFlow")]
    pub recorded_flow: String,
    pub milestones: Map<String, Value>,
    pub missing: Vec<String>,
    #[serde(rename = "operatorVerificationRequired")]
    pub operator_verification_required: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct JournalRun {
    pub file: String,
    pub text: String,
    pub records: Vec<JournalRecord>,
}

const STAGES: [&str; 10] = [
    "original-workspace",
    "first-download",
    "transfer-started",
    "download-failed",
    "manual-retry",
    "download-ready",
    "install-confirmed",
    "original-quit",
    "successor-started",
    "successor-workspace",
];

fn parse_record(line: &str, sequence: u64) -> Result<JournalRecord> {
    let value: Value = dsh_prelude::serde_json::from_str(line)
        .map_err(|_| "installed update: invalid journal JSON; raw input is withheld".to_string())?;
    let Some(row) = value.as_object() else {
        return Err("installed update: invalid journal record".to_string());
    };
    let fields = [
        "schemaVersion",
        "sequence",
        "time",
        "pid",
        "version",
        "event",
        "phase",
        "targetVersion",
        "percent",
        "failedOperation",
        "errorCode",
    ];
    let actions = [
        "started",
        "workspace-ready",
        "workspace-failed",
        "check-requested",
        "download-requested",
        "install-confirmed",
        "quit-requested",
        "state",
    ];
    let phases = [
        "idle",
        "checking",
        "available",
        "downloading",
        "verifying",
        "installing",
        "ready",
        "error",
    ];
    let operations = ["check", "download", "install"];
    let errors = [
        "ETIMEDOUT",
        "ENOSPC",
        "ERR_INTERNET_DISCONNECTED",
        "ERR_CONNECTION_RESET",
        "ERR_CONNECTION_CLOSED",
        "ERR_NAME_NOT_RESOLVED",
        "ERR_UPDATER_INVALID_SIGNATURE",
        "ERR_UPDATER_CHECKSUM_MISMATCH",
        "UNCLASSIFIED",
    ];
    let event = row.get("event").and_then(Value::as_str).unwrap_or("");
    let valid_optional = |name: &str, allowed: &[&str]| {
        row.get(name)
            .is_none_or(|value| value.as_str().is_some_and(|item| allowed.contains(&item)))
    };
    let phase_valid = if event == "state" {
        row.get("phase")
            .and_then(Value::as_str)
            .is_some_and(|phase| phases.contains(&phase))
    } else {
        valid_optional("phase", &phases)
    };
    let percent_valid = row
        .get("percent")
        .is_none_or(|value| value.as_u64().is_some_and(|percent| percent <= 100));
    let target_valid = row.get("targetVersion").is_none_or(|value| {
        value
            .as_str()
            .is_some_and(|version| valid_semver(version).as_deref() == Some(version))
    });
    if row.keys().any(|key| !fields.contains(&key.as_str()))
        || row.get("schemaVersion") != Some(&Value::from(1))
        || row.get("sequence").and_then(Value::as_u64) != Some(sequence)
        || row
            .get("pid")
            .and_then(Value::as_u64)
            .is_none_or(|pid| pid == 0 || pid > 9_007_199_254_740_991)
        || row
            .get("time")
            .and_then(Value::as_str)
            .is_none_or(|time| !valid_iso_time(time))
        || row
            .get("version")
            .and_then(Value::as_str)
            .is_none_or(|version| valid_semver(version).as_deref() != Some(version))
        || !actions.contains(&event)
        || (sequence == 0 && event != "started")
        || (sequence > 0 && event == "started")
        || !phase_valid
        || !valid_optional("failedOperation", &operations)
        || !valid_optional("errorCode", &errors)
        || !percent_valid
        || !target_valid
    {
        return Err(
            "installed update: unsupported or inconsistent journal record; raw input is withheld"
                .to_string(),
        );
    }
    Ok(JournalRecord {
        pid: row["pid"].as_u64().unwrap(),
        sequence,
        time: row["time"].as_str().unwrap().to_string(),
        version: row["version"].as_str().unwrap().to_string(),
        event: event.to_string(),
        phase: row.get("phase").and_then(Value::as_str).map(str::to_string),
        target_version: row
            .get("targetVersion")
            .and_then(Value::as_str)
            .map(str::to_string),
        failed_operation: row
            .get("failedOperation")
            .and_then(Value::as_str)
            .map(str::to_string),
        error_code: row
            .get("errorCode")
            .and_then(Value::as_str)
            .map(str::to_string),
        percent: row.get("percent").and_then(Value::as_u64),
    })
}

pub async fn read_journal_runs(
    directory: impl AsRef<Path>,
    versions: [String; 2],
) -> Result<Vec<JournalRun>> {
    validate_versions(&versions)?;
    let directory = directory.as_ref();
    let entries = fs::read_dir(directory)
        .map_err(|error| format!("installed update: cannot read journal directory: {error}"))?;
    let mut files = Vec::new();
    for entry in entries {
        let entry = entry
            .map_err(|error| format!("installed update: cannot read journal directory: {error}"))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.ends_with(".jsonl") {
            files.push(name);
        }
    }
    files.sort();
    let filename_pattern = Regex::new(r"^\d+-[a-f0-9-]{36}\.jsonl$").unwrap();
    let mut runs = Vec::new();
    let mut total_bytes = 0usize;
    for file in files {
        if !filename_pattern.is_match(&file) {
            return Err("installed update: unexpected journal filename".to_string());
        }
        let path = directory.join(&file);
        let size = fs::metadata(&path)
            .map_err(|error| format!("installed update: cannot inspect journal: {error}"))?
            .len();
        if size > 10 * 1024 * 1024 {
            return Err("installed update: journal exceeds 10 MiB inspection limit".to_string());
        }
        let text = fs::read_to_string(&path)
            .map_err(|error| format!("installed update: cannot read journal: {error}"))?;
        let bytes = text.len();
        total_bytes += bytes;
        if bytes > 10 * 1024 * 1024 || total_bytes > 50 * 1024 * 1024 {
            return Err("installed update: journal snapshot exceeds inspection limit".to_string());
        }
        if !text.ends_with('\n') {
            return Err("installed update: incomplete journal tail".to_string());
        }
        let mut records = Vec::new();
        for (sequence, line) in text[..text.len() - 1].split('\n').enumerate() {
            records.push(parse_record(line, sequence as u64)?);
        }
        if records.iter().any(|row| {
            row.version != records[0].version
                || row.pid != records[0].pid
                || !versions.contains(&row.version)
        }) {
            return Err("installed update: mixed or unexpected installed versions".to_string());
        }
        runs.push(JournalRun {
            file,
            text,
            records,
        });
    }
    Ok(runs)
}

fn observation(file: &str, record: &JournalRecord) -> Value {
    json!({
        "file": file,
        "sequence": record.sequence,
        "time": record.time,
    })
}

pub fn inspect_journal_runs(
    runs: &[JournalRun],
    versions: [String; 2],
) -> Result<InstalledUpdateEvidence> {
    validate_versions(&versions)?;
    let mut milestones = Map::new();
    for run in runs
        .iter()
        .filter(|run| run.records[0].version == versions[0])
    {
        let mut candidate = Map::new();
        let mut stage = 0usize;
        for record in &run.records {
            if stage >= 6
                && (record.event == "download-requested"
                    || (record.event == "state" && record.phase.as_deref() == Some("error")))
            {
                for key in STAGES.iter().skip(4) {
                    candidate.remove(*key);
                }
                stage = 4;
            }
            let matches = [
                record.event == "workspace-ready",
                record.event == "download-requested",
                record.event == "state"
                    && record.phase.as_deref() == Some("downloading")
                    && record.target_version.as_deref() == Some(versions[1].as_str())
                    && record.percent.is_some_and(|percent| percent > 0),
                record.event == "state"
                    && record.phase.as_deref() == Some("error")
                    && record.failed_operation.as_deref() == Some("download")
                    && record.target_version.as_deref() == Some(versions[1].as_str()),
                record.event == "download-requested",
                record.event == "state"
                    && record.phase.as_deref() == Some("ready")
                    && record.target_version.as_deref() == Some(versions[1].as_str()),
                record.event == "install-confirmed",
                record.event == "quit-requested",
            ];
            if stage < 8 && matches[stage] {
                candidate.insert(STAGES[stage].to_string(), observation(&run.file, record));
                stage += 1;
            }
        }
        if candidate.len() > milestones.len() {
            milestones = candidate;
        }
    }
    if let Some(quit_value) = milestones.get("original-quit") {
        let quit_time = quit_value.get("time").and_then(Value::as_str).unwrap_or("");
        for run in runs
            .iter()
            .filter(|run| run.records[0].version == versions[1])
        {
            let started = &run.records[0];
            let started_millis = DateTime::parse_from_rfc3339(&started.time)
                .map(|time| time.timestamp_millis())
                .unwrap_or(0);
            let quit_millis = DateTime::parse_from_rfc3339(quit_time)
                .map(|time| time.timestamp_millis())
                .unwrap_or(0);
            if started_millis < quit_millis {
                continue;
            }
            let Some(ready) = run
                .records
                .iter()
                .find(|record| record.event == "workspace-ready")
            else {
                continue;
            };
            milestones.insert(
                "successor-started".to_string(),
                observation(&run.file, started),
            );
            milestones.insert(
                "successor-workspace".to_string(),
                observation(&run.file, ready),
            );
            break;
        }
    }
    let missing: Vec<String> = STAGES
        .iter()
        .filter(|stage| !milestones.contains_key(**stage))
        .map(|stage| (*stage).to_string())
        .collect();
    Ok(InstalledUpdateEvidence {
        schema_version: 1,
        versions,
        files_read: runs.len(),
        recorded_flow: if missing.is_empty() {
            "complete"
        } else {
            "incomplete"
        }
        .to_string(),
        milestones,
        missing,
        operator_verification_required: [
            "feed-publication-after-original-startup",
            "network-fault-and-recovery",
            "installer-completion-and-installed-path",
            "test-data-preserved",
            "screenshots-and-user-confirmations",
        ]
        .iter()
        .map(|item| (*item).to_string())
        .collect(),
    })
}

/// Inspect a private evidence directory without changing files or declaring
/// the installation successful.
pub async fn inspect_installed_update_journals(
    directory: impl AsRef<Path>,
    versions: [String; 2],
) -> Result<InstalledUpdateEvidence> {
    let runs = read_journal_runs(directory, versions.clone()).await?;
    inspect_journal_runs(&runs, versions)
}

fn absolute_normalized(path: &Path) -> String {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("/"))
            .join(path)
    };
    fs::canonicalize(&absolute)
        .unwrap_or(absolute)
        .to_string_lossy()
        .replace('\\', "/")
}

/// Retain validated journal bytes and a report from that same snapshot.
pub async fn collect_installed_update_journals(
    manifest: impl AsRef<Path>,
    directory: impl AsRef<Path>,
) -> Result<PathBuf> {
    let run = read_installed_update_run(manifest).await?;
    let directory = directory.as_ref();
    if !absolute_normalized(directory)
        .ends_with(&format!("/dsh-update-qualification/{}/journals", run.id))
    {
        return Err(
            "installed update: matching installed-app journal directory is required".to_string(),
        );
    }
    let snapshots = read_journal_runs(directory, run.versions.clone()).await?;
    let evidence = inspect_journal_runs(&snapshots, run.versions.clone())?;
    let parent = Path::new(&run.root).join("evidence");
    fs::create_dir_all(&parent)
        .map_err(|error| format!("installed update: cannot allocate evidence parent: {error}"))?;
    let collection = make_temp_child(&parent, "collection-").map_err(|error| {
        format!("installed update: cannot allocate evidence collection: {error}")
    })?;
    let outcome = (|| -> Result<()> {
        write_private_new(
            &collection.join("started.json"),
            &format!("{}\n", json!({ "time": iso_now(), "runId": run.id })),
        )
        .map_err(|error| format!("installed update: cannot write collection start: {error}"))?;
        fs::create_dir(collection.join("journals")).map_err(|error| {
            format!("installed update: cannot create journal snapshot directory: {error}")
        })?;
        for snapshot in &snapshots {
            write_private_new(
                &collection.join("journals").join(&snapshot.file),
                &snapshot.text,
            )
            .map_err(|error| {
                format!("installed update: cannot retain journal snapshot: {error}")
            })?;
        }
        let files: Vec<Value> = snapshots
            .iter()
            .map(|snapshot| {
                json!({
                    "path": format!("journals/{}", snapshot.file),
                    "bytes": snapshot.text.len(),
                    "sha256": hex::encode(Sha256::digest(snapshot.text.as_bytes())),
                })
            })
            .collect();
        let result = json!({
            "schemaVersion": 1,
            "runId": run.id,
            "collectedAt": iso_now(),
            "sourceDirectory": absolute_normalized(directory),
            "evidence": evidence,
            "operatorAcceptance": "pending",
            "files": files,
        });
        write_private_new(
            &collection.join("report.json"),
            &format!(
                "{}\n",
                dsh_prelude::serde_json::to_string_pretty(&result).map_err(|error| format!(
                    "installed update: cannot encode collection report: {error}"
                ))?
            ),
        )
        .map_err(|error| format!("installed update: cannot write collection report: {error}"))?;
        Ok(())
    })();
    if outcome.is_err() {
        let _ = write_private_new(
            &collection.join("failed.json"),
            &format!("{}\n", json!({ "failed": true, "time": iso_now() })),
        );
        return Err(format!(
            "installed update: journal collection failed; partial evidence retained at {}",
            collection.display()
        ));
    }
    Ok(collection)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::futures;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn tempdir() -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "dsh-installed-test-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&path).unwrap();
        path
    }

    fn versions() -> [String; 2] {
        [
            "0.1.6-alpha.1.20260916.1".to_string(),
            "0.1.6-alpha.1.20260916.2".to_string(),
        ]
    }

    fn line_at(sequence: u64, second: u64, version: &str, event: &str, extra: &str) -> String {
        format!(
            "{{\"schemaVersion\":1,\"sequence\":{sequence},\"time\":\"2026-09-16T00:00:{second:02}.000Z\",\"pid\":123,\"version\":\"{version}\",\"event\":\"{event}\"{extra}}}"
        )
    }

    fn line(sequence: u64, version: &str, event: &str, extra: &str) -> String {
        line_at(sequence, sequence, version, event, extra)
    }

    #[test]
    fn allocates_test_namespaces() {
        futures::executor::block_on(async {
            let root = tempdir();
            let run = create_installed_update_run(
                &root,
                versions(),
                InstalledUpdateSource {
                    version: "0.1.6-alpha.1".into(),
                    commit: "a".repeat(40),
                    dirty_files: vec![],
                },
            )
            .await
            .unwrap();
            assert_eq!(run.environment, "test");
            assert!(run.feed_key.contains(&run.id));
            assert!(root.join(&run.id).exists() || Path::new(&run.root).exists());
            let read = read_installed_update_run(Path::new(&run.root).join("run.json"))
                .await
                .unwrap();
            assert_eq!(read, run);
            let _ = fs::remove_dir_all(root);
        });
    }

    #[test]
    fn detects_complete_retry_restart_flow() {
        futures::executor::block_on(async {
            let root = tempdir();
            let old = &versions()[0];
            let new = &versions()[1];
            let original = [
                line(0, old, "started", ""),
                line(1, old, "workspace-ready", ""),
                line(2, old, "download-requested", ""),
                line(3, old, "state", &format!(",\"phase\":\"downloading\",\"targetVersion\":\"{new}\",\"percent\":1")),
                line(4, old, "state", &format!(",\"phase\":\"error\",\"targetVersion\":\"{new}\",\"failedOperation\":\"download\",\"errorCode\":\"ERR_CONNECTION_RESET\"")),
                line(5, old, "download-requested", ""),
                line(6, old, "state", &format!(",\"phase\":\"ready\",\"targetVersion\":\"{new}\"")),
                line(7, old, "install-confirmed", ""),
                line(8, old, "quit-requested", ""),
            ].join("\n") + "\n";
            fs::write(
                root.join("1-12345678-1234-1234-1234-123456789abc.jsonl"),
                original,
            )
            .unwrap();
            let successor = [
                line_at(0, 10, new, "started", ""),
                line_at(1, 11, new, "workspace-ready", ""),
            ]
            .join("\n")
                + "\n";
            fs::write(
                root.join("2-12345678-1234-1234-1234-123456789abd.jsonl"),
                successor,
            )
            .unwrap();
            let evidence = inspect_installed_update_journals(&root, versions())
                .await
                .unwrap();
            assert_eq!(evidence.recorded_flow, "complete");
            assert!(evidence.missing.is_empty());
            assert_eq!(evidence.milestones.len(), 10);
            let _ = fs::remove_dir_all(root);
        });
    }

    #[test]
    fn rejects_private_journal_details_without_echoing_them() {
        let error = parse_record("{\"secret\":\"private-value\"}", 0).unwrap_err();
        assert!(!error.contains("private-value"));
    }
}
