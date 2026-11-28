//! Verification orchestration for one retained Windows installed-update package.

use std::path::{Path, PathBuf};

use dsh_prelude::{
    anyhow::{Result, anyhow, ensure},
    async_trait,
    serde_json::{Value, json},
    tokio::{process::Command, time::timeout},
};

use super::windows_timestamp::digest;

/// Reject nonrelative archive names and link entries before extraction into a new directory.
pub fn validate_installed_update_archive_paths(listing: &str) -> Result<usize> {
    let mut paths = Vec::new();
    for line in listing.lines() {
        if let Some(path) = line.strip_prefix("Path = ") {
            paths.push(path.strip_suffix('\r').unwrap_or(path).replace('\\', "/"));
        }
    }
    let has_links = listing.lines().any(|line| {
        line.starts_with("Symbolic Link = ")
            || line.starts_with("Hard Link = ")
            || line.starts_with("Reparse Point = ")
            || (line.starts_with("Attributes = ") && line.contains("lrwx"))
    });
    ensure!(
        !paths.is_empty() && !has_links,
        "installed update: archive links or missing entries are not accepted"
    );
    let mut seen = std::collections::HashSet::new();
    for path in &paths {
        ensure!(
            seen.insert(path.to_ascii_lowercase()),
            "installed update: archive contains duplicate Windows paths"
        );
        let unsafe_character = path.chars().any(|character| {
            character.is_control() || matches!(character, ':' | '*' | '?' | '"' | '<' | '>' | '|')
        });
        let unsafe_part = path.split('/').any(|part| {
            part.is_empty()
                || part == "."
                || part == ".."
                || part.ends_with(['.', ' '])
                || windows_device_name(part)
        });
        ensure!(
            !unsafe_character && !unsafe_part,
            "installed update: archive contains an unsafe path"
        );
    }
    Ok(paths.len())
}

fn windows_device_name(part: &str) -> bool {
    let stem = part.split('.').next().unwrap_or(part).to_ascii_uppercase();
    if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL") {
        return true;
    }
    for prefix in ["COM", "LPT"] {
        if let Some(rest) = stem.strip_prefix(prefix) {
            if rest.len() == 1 && rest.as_bytes()[0].is_ascii_digit() && rest != "0" {
                return true;
            }
        }
    }
    false
}

/// SHA-512 file hashes are supplied by the installed-update signature owner in
/// the original package. The update verifier needs the same base64 identity,
/// so this local implementation uses the platform `sha2` primitive.
pub async fn installed_update_file_hash_sha256(path: &Path) -> Result<String> {
    digest(path).await
}

fn archive_process_environment() -> std::collections::HashMap<String, String> {
    std::env::vars()
        .filter(|(name, _)| {
            let upper = name.to_ascii_uppercase();
            !upper.contains("KEY")
                && !upper.contains("SECRET")
                && !upper.contains("TOKEN")
                && !upper.contains("PASSWORD")
                && upper != "NODE_OPTIONS"
                && upper != "NODE_PATH"
        })
        .collect()
}

fn write_exclusive(path: &Path, contents: impl AsRef<[u8]>) -> Result<()> {
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    file.write_all(contents.as_ref())?;
    file.flush()?;
    Ok(())
}

/// Cross-lane package verification operations owned by installed-update and
/// signing units. Values retain their exact JSON evidence representation.
#[async_trait]
pub trait InstalledUpdateVerificationBackend: Send + Sync {
    async fn read_run(&self, manifest: &Path) -> Result<Value>;
    async fn plan_distribution(&self, manifest: &Path, version: &str) -> Result<Value>;
    async fn verify_signature(
        &self,
        path: &Path,
        publisher: &str,
        evidence: &Path,
    ) -> Result<Value>;
    async fn verify_content(
        &self,
        manifest: &Path,
        version: &str,
        payload: &Path,
        publisher: &str,
    ) -> Result<Value>;
    async fn file_hash(&self, path: &Path) -> Result<String>;
    fn publisher_from_certificate(&self, certificate: &Path) -> Result<String>;
    fn record_event(&self, record: &Path, event: Value);
}

fn make_check_dir(parent: &Path) -> Result<PathBuf> {
    std::fs::create_dir_all(parent)?;
    for serial in 0..1000_u32 {
        let path = parent.join(format!("check-{}{serial}", std::process::id()));
        match std::fs::create_dir(&path) {
            Ok(()) => return Ok(path),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error.into()),
        }
    }
    Err(anyhow!(
        "installed update: could not allocate verification record"
    ))
}

fn value_string(value: &Value, key: &str) -> Result<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| anyhow!("installed update: run metadata is invalid"))
}

fn value_path_string(value: &Value) -> Result<String> {
    value
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| anyhow!("installed update: distribution plan is invalid"))
}

/// Produce retained signature, extraction, and content evidence for one final installer.
/// The function never executes the installer and writes `result.json` in `finally` semantics.
pub async fn verify_installed_update_package(
    manifest: &Path,
    version: &str,
    certificate: &Path,
    archive_tool: &Path,
    backend: &dyn InstalledUpdateVerificationBackend,
) -> Result<PathBuf> {
    let run = backend.read_run(manifest).await?;
    let versions = run
        .get("versions")
        .and_then(Value::as_array)
        .ok_or_else(|| anyhow!("installed update: run metadata is invalid"))?;
    ensure!(
        versions.iter().any(|entry| entry.as_str() == Some(version)),
        "installed update: verification version is outside the run"
    );
    let root = value_string(&run, "root")?;
    let parent = Path::new(&root).join(version).join("verification");
    let record = make_check_dir(&parent)?;
    let mut result = json!({
        "schemaVersion": 1,
        "runId": run.get("id"),
        "version": version,
        "passed": false,
        "installerExecuted": false,
        "published": false,
        "manualChecks": ["installer-registration", "startup", "upgrade", "data-retention"],
    });
    let write_result = |result: &Value| -> Result<()> {
        write_exclusive(
            &record.join("result.json"),
            format!("{}\n", dsh_prelude::serde_json::to_string_pretty(result)?),
        )?;
        Ok(())
    };
    let outcome = async {
        fn stage(
            result: &mut Value,
            backend: &dyn InstalledUpdateVerificationBackend,
            record: &Path,
            name: &str,
        ) -> Result<()> {
            result["stage"] = Value::String(name.into());
            backend.record_event(
                record,
                json!({ "type": "verification-stage", "stage": name }),
            );
            Ok(())
        }
        stage(&mut result, backend, &record, "local-file-plan")?;
        let plan = backend.plan_distribution(manifest, version).await?;
        let installer = value_path_string(
            plan.get("binaries")
                .and_then(Value::as_array)
                .and_then(|entries| entries.first())
                .and_then(|entry| entry.get("path"))
                .ok_or_else(|| anyhow!("installed update: distribution plan is invalid"))?,
        )?;
        let installer = PathBuf::from(installer);
        let publisher = backend.publisher_from_certificate(certificate)?;
        let tool_hash = backend.file_hash(archive_tool).await?;
        let certificate_hash = backend.file_hash(certificate).await?;
        let manifest_hash = backend.file_hash(manifest).await?;
        write_exclusive(
            &record.join("inputs.json"),
            format!(
                "{}\n",
                dsh_prelude::serde_json::to_string(&json!({
                    "manifestSha512": manifest_hash,
                    "distribution": plan,
                    "certificate": certificate,
                    "certificateSha512": certificate_hash,
                    "archiveTool": archive_tool,
                    "toolHash": tool_hash,
                }))?
            ),
        )?;
        std::fs::create_dir(record.join("installer-signature"))?;
        stage(&mut result, backend, &record, "installer-signature")?;
        result["installerSignature"] = backend
            .verify_signature(&installer, &publisher, &record.join("installer-signature"))
            .await?;
        stage(&mut result, backend, &record, "archive-paths")?;
        let listing = timeout(
            std::time::Duration::from_secs(120),
            Command::new(archive_tool)
                .args(["l", "-slt", "-ba", "-sccUTF-8", "--"])
                .arg(&installer)
                .envs(archive_process_environment())
                .current_dir(&record)
                .output(),
        )
        .await??;
        ensure!(
            listing.status.success(),
            "installed update: archive listing failed"
        );
        let listing_text = String::from_utf8(listing.stdout)?;
        write_exclusive(&record.join("archive-list.txt"), &listing_text)?;
        result["archiveEntries"] =
            Value::from(validate_installed_update_archive_paths(&listing_text)?);
        let payload = record.join("payload");
        std::fs::create_dir(&payload)?;
        stage(&mut result, backend, &record, "extraction")?;
        let extraction = timeout(
            std::time::Duration::from_secs(120),
            Command::new(archive_tool)
                .args(["x", "-y", "-bd", "-bso0", "-bsp0"])
                .arg(format!("-o{}", payload.display()))
                .arg("--")
                .arg(&installer)
                .envs(archive_process_environment())
                .current_dir(&record)
                .output(),
        )
        .await??;
        write_exclusive(
            &record.join("extraction.log"),
            format!(
                "{}\n{}",
                String::from_utf8_lossy(&extraction.stdout),
                String::from_utf8_lossy(&extraction.stderr)
            ),
        )?;
        ensure!(
            extraction.status.success(),
            "installed update: archive extraction failed"
        );
        stage(&mut result, backend, &record, "payload-content")?;
        let contents = backend
            .verify_content(manifest, version, &payload, &publisher)
            .await?;
        result["contents"] = contents.clone();
        std::fs::create_dir(record.join("application-signature"))?;
        stage(&mut result, backend, &record, "application-signature")?;
        let product_name = value_string(&run, "productName")?;
        result["applicationSignature"] = backend
            .verify_signature(
                &payload.join(format!("{product_name}.exe")),
                &publisher,
                &record.join("application-signature"),
            )
            .await?;
        let mut runtime_signatures = Vec::new();
        if let Some(paths) = contents
            .get("resignedExecutables")
            .and_then(Value::as_array)
        {
            for (index, path) in paths.iter().enumerate() {
                stage(
                    &mut result,
                    backend,
                    &record,
                    &format!("runtime-signature-{index}"),
                )?;
                let directory = record.join(format!("runtime-signature-{index}"));
                std::fs::create_dir(&directory)?;
                let path = PathBuf::from(
                    path.as_str()
                        .ok_or_else(|| anyhow!("installed update: content evidence is invalid"))?,
                );
                let mut signature = backend
                    .verify_signature(&path, &publisher, &directory)
                    .await?;
                signature
                    .as_object_mut()
                    .ok_or_else(|| anyhow!("installed update: signature evidence is invalid"))?
                    .insert("path".into(), Value::String(path.display().to_string()));
                runtime_signatures.push(signature);
            }
        }
        result["runtimeSignatures"] = Value::Array(runtime_signatures);
        stage(&mut result, backend, &record, "unchanged-inputs")?;
        let original_hash = plan
            .get("binaries")
            .and_then(Value::as_array)
            .and_then(|entries| entries.first())
            .and_then(|entry| entry.get("sha512"))
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow!("installed update: distribution plan is invalid"))?;
        let unchanged = backend.file_hash(&installer).await? == original_hash
            && backend.file_hash(archive_tool).await? == tool_hash
            && backend.file_hash(certificate).await? == certificate_hash
            && backend.file_hash(manifest).await? == manifest_hash
            && backend.plan_distribution(manifest, version).await? == plan;
        ensure!(unchanged, "installed update: verification input changed");
        stage(&mut result, backend, &record, "complete")?;
        result["passed"] = Value::Bool(true);
        Ok(record.join("result.json"))
    }
    .await;
    if let Err(error) = &outcome {
        result["failure"] = Value::String(error.to_string());
    }
    write_result(&result)?;
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_relative_windows_entries() {
        assert_eq!(
            validate_installed_update_archive_paths(
                "Path = resources\r\nFolder = +\r\n\r\nPath = resources\\app.asar\r\nFolder = -\r\n"
            )
            .unwrap(),
            2
        );
    }

    #[test]
    fn rejects_unsafe_duplicate_and_link_entries() {
        for path in [
            "../escape",
            "/absolute",
            "C:\\absolute",
            "file:stream",
            "a//b",
            "a/./b",
            "a/../b",
            "CON",
            "NUL.txt",
            "name.",
            "name ",
            "a?b",
        ] {
            assert!(
                validate_installed_update_archive_paths(&format!("Path = {path}\n")).is_err(),
                "{path}"
            );
        }
        assert!(validate_installed_update_archive_paths("Path = a\nPath = A\n").is_err());
        assert!(validate_installed_update_archive_paths("Path = a\nSymbolic Link = b\n").is_err());
    }
}
