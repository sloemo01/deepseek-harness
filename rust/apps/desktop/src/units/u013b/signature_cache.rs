//! Reuse verified standalone signatures by file content and complete signing policy.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use dsh_prelude::async_trait;
use sha2::{Digest, Sha256};

fn digest_bytes(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn digest_file(path: &Path) -> io::Result<String> {
    Ok(digest_bytes(&fs::read(path)?))
}

fn regular(path: &Path) -> io::Result<()> {
    if fs::symlink_metadata(path)?.is_file() {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "macOS signature cache: expected regular file {}",
                path.display()
            ),
        ))
    }
}

fn directory(path: &Path) -> io::Result<()> {
    if fs::symlink_metadata(path)?.is_dir() {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "macOS signature cache: expected directory {}",
                path.display()
            ),
        ))
    }
}

fn ensure_directory(path: &Path) -> io::Result<()> {
    if let Some(parent) = path.parent().filter(|parent| *parent != path) {
        ensure_directory(parent)?;
    }
    if !path.exists() {
        match fs::create_dir(path) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    directory(path)
}

fn read_entry(entry: &Path, key: &str) -> io::Result<(PathBuf, String)> {
    directory(entry)?;
    let record = entry.join("record.json");
    let payload = entry.join("code");
    regular(&record)?;
    regular(&payload)?;
    let metadata: dsh_prelude::serde_json::Value =
        dsh_prelude::serde_json::from_slice(&fs::read(&record)?).map_err(|_| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("macOS signature cache: invalid record {}", entry.display()),
            )
        })?;
    let sha256 = metadata
        .get("sha256")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    if metadata.get("key").and_then(|v| v.as_str()) != Some(key) || sha256.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("macOS signature cache: invalid record {}", entry.display()),
        ));
    }
    if digest_file(&payload)? != sha256 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("macOS signature cache: damaged payload {}", entry.display()),
        ));
    }
    Ok((payload, sha256.to_string()))
}

/// A signer whose verifier checks all policy fields represented by its stable key.
#[async_trait]
pub trait MacOSCachedSigner: Send + Sync {
    fn policy(&self) -> &str;
    async fn sign(&self, path: &Path) -> Result<(), String>;
    fn verify(&self, path: &Path) -> Result<(), String>;
}

fn mode_bits(path: &Path) -> io::Result<u32> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Ok(fs::symlink_metadata(path)?.mode() & 0o777)
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        Ok(0o777)
    }
}

fn set_mode_bits(path: &Path, mode: u32) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(mode))
    }
    #[cfg(not(unix))]
    {
        let _ = (path, mode);
        Ok(())
    }
}

fn tempdir(prefix: &Path) -> io::Result<PathBuf> {
    for attempt in 0..100_u32 {
        let path = prefix.with_file_name(format!(
            ".{}-{}-{attempt}",
            prefix.file_name().unwrap_or_default().to_string_lossy(),
            std::process::id()
        ));
        match fs::create_dir(&path) {
            Ok(()) => return Ok(path),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "could not create temporary directory",
    ))
}

/// Sign a private copy or validate a cached copy, then atomically replace an unchanged input.
pub async fn cached_macos_signature(
    path: &Path,
    cache_root: &Path,
    signer: &impl MacOSCachedSigner,
) -> Result<bool, String> {
    let ioerr = |error: io::Error| error.to_string();
    regular(path).map_err(ioerr)?;
    let mode = mode_bits(path).map_err(ioerr)?;
    let input = digest_file(path).map_err(ioerr)?;
    let key = digest_bytes(
        dsh_prelude::serde_json::to_string(&dsh_prelude::serde_json::json!({
            "schema": 1,
            "input": input,
            "mode": mode,
            "policy": signer.policy(),
        }))
        .map_err(|error| error.to_string())?
        .as_bytes(),
    );
    ensure_directory(cache_root).map_err(ioerr)?;
    let entry = cache_root.join(&key);
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let work = tempdir(&parent.join(".dsh-sign")).map_err(ioerr)?;
    let candidate = work.join("code");
    let result = async {
        let unchanged = |when: &str| -> Result<(), String> {
            regular(path).map_err(|e| e.to_string())?;
            if digest_file(path).map_err(|e| e.to_string())? != input
                || mode_bits(path).map_err(|e| e.to_string())? != mode
            {
                return Err(format!(
                    "macOS signature cache: input changed during {when}"
                ));
            }
            Ok(())
        };
        let hit = entry.exists();
        if hit {
            let (payload, sha256) = read_entry(&entry, &key).map_err(|e| e.to_string())?;
            fs::copy(&payload, &candidate).map_err(|e| e.to_string())?;
            if digest_file(&candidate).map_err(|e| e.to_string())? != sha256 {
                return Err(format!(
                    "macOS signature cache: damaged payload {}",
                    entry.display()
                ));
            }
        } else {
            fs::copy(path, &candidate).map_err(|e| e.to_string())?;
            if digest_file(&candidate).map_err(|e| e.to_string())? != input {
                return Err("macOS signature cache: input changed while copying".into());
            }
            signer.sign(&candidate).await?;
        }
        set_mode_bits(&candidate, mode).map_err(|e| e.to_string())?;
        let signed = digest_file(&candidate).map_err(|e| e.to_string())?;
        signer.verify(&candidate)?;
        if digest_file(&candidate).map_err(|e| e.to_string())? != signed {
            return Err("macOS signature cache: candidate changed during verification".into());
        }
        unchanged("signing")?;
        if !hit {
            let staging = tempdir(&cache_root.join(".pending")).map_err(|e| e.to_string())?;
            let staging_result = (|| -> Result<(), String> {
                fs::copy(&candidate, staging.join("code")).map_err(|e| e.to_string())?;
                if digest_file(&staging.join("code")).map_err(|e| e.to_string())? != signed {
                    return Err("macOS signature cache: staged payload changed".into());
                }
                let record = format!(
                    "{}\n",
                    dsh_prelude::serde_json::json!({"key": key, "sha256": signed})
                );
                fs::write(staging.join("record.json"), record).map_err(|e| e.to_string())?;
                match fs::rename(&staging, &entry) {
                    Ok(()) => Ok(()),
                    Err(error)
                        if error.kind() == io::ErrorKind::AlreadyExists
                            || error.raw_os_error() == Some(39) =>
                    {
                        let (winner, _) = read_entry(&entry, &key).map_err(|e| e.to_string())?;
                        signer.verify(&winner)
                    }
                    Err(error) => Err(error.to_string()),
                }
            })();
            let _ = fs::remove_dir_all(&staging);
            staging_result?;
        }
        unchanged("signing")?;
        fs::rename(&candidate, path).map_err(|e| e.to_string())?;
        Ok(hit)
    }
    .await;
    let _ = fs::remove_dir_all(&work);
    result
}

/// Retain newest complete cache entries within a one-GiB payload budget.
pub fn prune_macos_signature_cache(root: &Path) -> io::Result<()> {
    if !root.exists() {
        return Ok(());
    }
    directory(root)?;
    let hex64 = regex::Regex::new(r"^[a-f0-9]{64}$").unwrap();
    let mut entries = Vec::new();
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if !hex64.is_match(&name) {
            continue;
        }
        let path = entry.path();
        directory(&path)?;
        let payload = path.join("code");
        regular(&payload)?;
        let metadata = fs::symlink_metadata(&payload)?;
        entries.push((
            path,
            metadata.len(),
            metadata
                .modified()
                .unwrap_or(std::time::SystemTime::UNIX_EPOCH),
        ));
    }
    entries.sort_by_key(|(_, _, time)| std::cmp::Reverse(*time));
    let mut bytes = 0_u64;
    for (path, size, _) in entries {
        bytes += size;
        if bytes > 1024_u64.pow(3) {
            fs::remove_dir_all(path)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    struct TestSigner {
        signs: Mutex<u32>,
    }

    #[async_trait]
    impl MacOSCachedSigner for TestSigner {
        fn policy(&self) -> &str {
            "test-policy"
        }
        async fn sign(&self, path: &Path) -> Result<(), String> {
            *self.signs.lock().unwrap() += 1;
            fs::write(path, b"signed").map_err(|e| e.to_string())
        }
        fn verify(&self, path: &Path) -> Result<(), String> {
            if fs::read(path).map_err(|e| e.to_string())? == b"signed" {
                Ok(())
            } else {
                Err("bad".into())
            }
        }
    }

    #[dsh_prelude::tokio::test]
    async fn second_matching_input_reuses_verified_signature() {
        let root = std::env::temp_dir().join(format!("dsh-sign-cache-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let input = root.join("input");
        fs::write(&input, b"input").unwrap();
        let cache = root.join("cache");
        let signer = TestSigner {
            signs: Mutex::new(0),
        };
        assert!(
            !cached_macos_signature(&input, &cache, &signer)
                .await
                .unwrap()
        );
        fs::write(&input, b"input").unwrap();
        assert!(
            cached_macos_signature(&input, &cache, &signer)
                .await
                .unwrap()
        );
        assert_eq!(*signer.signs.lock().unwrap(), 1);
        let _ = fs::remove_dir_all(&root);
    }
}
