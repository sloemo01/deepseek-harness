//! JSON file-tree storage backend (`single` and `per-record` layouts, atomic writes,
//! and corrupt-record `backup-and-skip`).
//!
//! Ported from `packages/storage/storage-json/src/{atomic,format,single-unit,per-record-unit,index}.ts`.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{self, Value};

/// Errors from JSON storage operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JsonStorageError {
    VersionMismatch {
        unit: String,
        expected: u32,
        actual: u32,
    },
    Corrupt(String),
    Io(String),
}

impl std::fmt::Display for JsonStorageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::VersionMismatch {
                unit,
                expected,
                actual,
            } => write!(
                f,
                "storage unit `{unit}` version mismatch: expected {expected}, found {actual}"
            ),
            Self::Corrupt(msg) => write!(f, "corrupt json storage: {msg}"),
            Self::Io(msg) => write!(f, "io error: {msg}"),
        }
    }
}

impl std::error::Error for JsonStorageError {}

/// Atomic file write using temp file in parent directory + rename.
pub fn atomic_write_pretty_json<T: Serialize>(
    path: &Path,
    value: &T,
) -> Result<(), JsonStorageError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| JsonStorageError::Io(e.to_string()))?;
    }
    let mut encoded = serde_json::to_string_pretty(value)
        .map_err(|e| JsonStorageError::Corrupt(e.to_string()))?;
    encoded.push('\n');
    let tmp = path.with_extension(format!(
        "tmp.{}",
        dsh_prelude::uuid::Uuid::new_v4().simple()
    ));
    fs::write(&tmp, encoded.as_bytes()).map_err(|e| JsonStorageError::Io(e.to_string()))?;
    fs::rename(&tmp, path).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        JsonStorageError::Io(e.to_string())
    })?;
    Ok(())
}

/// Header block inside a `single`-layout JSON unit file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct SingleUnitMeta {
    pub name: String,
    pub version: u32,
}

/// Wire format of a `single`-layout JSON unit (`<root>/<unit>.json`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct SingleUnitFile {
    pub unit: SingleUnitMeta,
    pub global: Option<Value>,
    pub tables: BTreeMap<String, BTreeMap<String, Value>>,
}

/// Wire format of a `per-record`-layout file (`global.json` or `<table>/<key>.json`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct PerRecordFile {
    pub version: u32,
    pub record: Value,
}

/// Single-file JSON unit store (`<root>/<unit>.json`).
#[derive(Debug, Clone)]
pub struct SingleJsonUnit {
    path: PathBuf,
    name: String,
    version: u32,
}

impl SingleJsonUnit {
    pub fn new(root: impl AsRef<Path>, name: impl Into<String>, version: u32) -> Self {
        let name = name.into();
        let path = root.as_ref().join(format!("{name}.json"));
        Self {
            path,
            name,
            version,
        }
    }

    pub fn load(&self) -> Result<SingleUnitFile, JsonStorageError> {
        if !self.path.exists() {
            return Ok(SingleUnitFile {
                unit: SingleUnitMeta {
                    name: self.name.clone(),
                    version: self.version,
                },
                global: None,
                tables: BTreeMap::new(),
            });
        }
        let raw =
            fs::read_to_string(&self.path).map_err(|e| JsonStorageError::Io(e.to_string()))?;
        let parsed: SingleUnitFile =
            serde_json::from_str(&raw).map_err(|e| JsonStorageError::Corrupt(e.to_string()))?;
        if parsed.unit.version != self.version {
            return Err(JsonStorageError::VersionMismatch {
                unit: self.name.clone(),
                expected: self.version,
                actual: parsed.unit.version,
            });
        }
        Ok(parsed)
    }

    pub fn save(&self, file: &SingleUnitFile) -> Result<(), JsonStorageError> {
        atomic_write_pretty_json(&self.path, file)
    }
}

/// Per-record JSON unit store (`<root>/<unit>/global.json`, `<root>/<unit>/<table>/<key>.json`).
#[derive(Debug, Clone)]
pub struct PerRecordJsonUnit {
    dir: PathBuf,
    version: u32,
    compatible_versions: Vec<u32>,
    backup_corrupt: bool,
}

impl PerRecordJsonUnit {
    pub fn new(
        root: impl AsRef<Path>,
        name: &str,
        version: u32,
        compatible_versions: Vec<u32>,
        backup_corrupt: bool,
    ) -> Self {
        Self {
            dir: root.as_ref().join(name),
            version,
            compatible_versions,
            backup_corrupt,
        }
    }

    fn record_path(&self, table: &str, key: &str) -> PathBuf {
        self.dir.join(table).join(format!("{key}.json"))
    }

    pub fn write_record(
        &self,
        table: &str,
        key: &str,
        record: Value,
    ) -> Result<(), JsonStorageError> {
        let envelope = PerRecordFile {
            version: self.version,
            record,
        };
        atomic_write_pretty_json(&self.record_path(table, key), &envelope)
    }

    /// Read a per-record file. Malformed or incompatible-version files read as `None`
    /// and (when `backup_corrupt` is true) are moved to `<key>.json.bak.<stamp>`.
    pub fn read_record(&self, table: &str, key: &str) -> Result<Option<Value>, JsonStorageError> {
        let path = self.record_path(table, key);
        if !path.exists() {
            return Ok(None);
        }
        let raw = fs::read_to_string(&path).map_err(|e| JsonStorageError::Io(e.to_string()))?;
        match serde_json::from_str::<PerRecordFile>(&raw) {
            Ok(env)
                if env.version == self.version
                    || self.compatible_versions.contains(&env.version) =>
            {
                Ok(Some(env.record))
            }
            _ => {
                if self.backup_corrupt {
                    let stamp = dsh_prelude::chrono::Utc::now().timestamp_millis();
                    let bak = path.with_extension(format!("json.bak.{stamp}"));
                    let _ = fs::rename(&path, bak);
                }
                Ok(None)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn single_and_per_record_roundtrip_and_corrupt_backup() {
        let dir = std::env::temp_dir().join(format!(
            "dsh-storage-json-test-{}",
            dsh_prelude::uuid::Uuid::new_v4().simple()
        ));
        let single = SingleJsonUnit::new(&dir, "workspace", 2);
        let mut file = single.load().unwrap();
        file.global = Some(json!({ "initialized": true }));
        single.save(&file).unwrap();
        assert_eq!(single.load().unwrap().global.unwrap()["initialized"], true);

        // Version mismatch rejects whole single unit.
        let wrong_ver = SingleJsonUnit::new(&dir, "workspace", 3);
        assert!(matches!(
            wrong_ver.load(),
            Err(JsonStorageError::VersionMismatch { .. })
        ));

        // Per-record corrupt file is backed up and read as absent.
        let pr = PerRecordJsonUnit::new(&dir, "session_projcache", 7, vec![6], true);
        pr.write_record("rows", "s1", json!({ "ok": 1 })).unwrap();
        assert_eq!(pr.read_record("rows", "s1").unwrap().unwrap()["ok"], 1);
        fs::write(dir.join("session_projcache/rows/bad.json"), "{not json").unwrap();
        assert!(pr.read_record("rows", "bad").unwrap().is_none());
        assert!(!dir.join("session_projcache/rows/bad.json").exists());

        let _ = fs::remove_dir_all(&dir);
    }
}
