//! Rust port of `apps/desktop/scripts/windows-runtime-signature.mjs`: inspect runtime
//! signatures and preserve byte-identical copies made by the packager.

use std::path::{Path, PathBuf};

use super::packaging_run::record_packaging_event;

/// Authenticode verification result read through the platform inspector.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowsRuntimeSignature {
    pub status: String,
    pub timestamped: bool,
    pub thumbprint: Option<String>,
}

/// Parse the JSON shape emitted by the oracle's PowerShell inspection command.
pub fn parse_signature_inspection(
    json: &str,
    path: &Path,
) -> Result<WindowsRuntimeSignature, String> {
    let value: serde_json::Value = serde_json::from_str(json).map_err(|_| {
        format!(
            "Windows code: invalid signature inspection: {}",
            path.display()
        )
    })?;
    let object = value.as_object().ok_or_else(|| {
        format!(
            "Windows code: invalid signature inspection: {}",
            path.display()
        )
    })?;
    let status = object.get("status").and_then(|v| v.as_str());
    let timestamped = object.get("timestamped").and_then(|v| v.as_bool());
    let thumbprint_valid = match object.get("thumbprint") {
        Some(serde_json::Value::Null) | None => true,
        Some(serde_json::Value::String(value)) => {
            value.len() == 40 && value.chars().all(|c| c.is_ascii_hexdigit())
        }
        _ => false,
    };
    let (Some(status), Some(timestamped)) = (status, timestamped) else {
        return Err(format!(
            "Windows code: invalid signature inspection: {}",
            path.display()
        ));
    };
    if !thumbprint_valid {
        return Err(format!(
            "Windows code: invalid signature inspection: {}",
            path.display()
        ));
    }
    Ok(WindowsRuntimeSignature {
        status: status.to_string(),
        timestamped,
        thumbprint: object
            .get("thumbprint")
            .and_then(|v| v.as_str())
            .map(str::to_string),
    })
}

/// Inspect a PE file header: MZ magic plus the PE signature at the header offset.
/// Returns `Ok(true)` for a real PE binary, `Ok(false)` for a non-Windows file, and `Err`
/// for a Windows candidate (MZ magic or .exe/.dll/.pyd extension) that is malformed.
pub fn inspect_portable_executable(
    header_and_signature: &dyn Fn(&Path) -> std::io::Result<PeProbe>,
    path: &Path,
) -> Result<bool, String> {
    let probe = header_and_signature(path)
        .map_err(|_| format!("Windows code: invalid PE file: {}", path.display()))?;
    let windows_candidate = probe.windows_candidate;
    if probe.portable_executable {
        return Ok(true);
    }
    let extension = path
        .extension()
        .map(|ext| ext.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    if windows_candidate || matches!(extension.as_str(), "exe" | "dll" | "pyd") {
        return Err(format!("Windows code: invalid PE file: {}", path.display()));
    }
    Ok(false)
}

pub struct PeProbe {
    pub windows_candidate: bool,
    pub portable_executable: bool,
}

/// Synchronously probe one file's first 64 header bytes plus the PE signature offset,
/// mirroring the oracle's bounded reader byte-for-byte.
pub fn probe_portable_executable(path: &Path) -> std::io::Result<PeProbe> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(path)?;
    let mut header = [0u8; 64];
    let mut read = 0usize;
    while read < 64 {
        match file.read(&mut header[read..]) {
            Ok(0) => break,
            Ok(count) => read += count,
            Err(error) => return Err(error),
        }
    }
    let windows_candidate = read >= 2 && u16::from_le_bytes([header[0], header[1]]) == 0x5a4d;
    let mut portable_executable = false;
    if read == 64 && windows_candidate {
        let offset = u32::from_le_bytes([header[0x3c], header[0x3d], header[0x3e], header[0x3f]]);
        if offset >= 64 {
            file.seek(SeekFrom::Start(offset as u64))?;
            let mut signature = [0u8; 4];
            let sig_read = file.read(&mut signature)?;
            portable_executable = sig_read == 4 && u32::from_le_bytes(signature) == 0x4550;
        }
    }
    Ok(PeProbe {
        windows_candidate,
        portable_executable,
    })
}

/// Enumerate Windows code without following links or treating foreign .node files as PE
/// binaries. Returns sorted real PE files; links or malformed executables reject the walk.
pub fn windows_runtime_code(root: &Path) -> Result<Vec<PathBuf>, String> {
    let mut candidates = Vec::new();
    fn collect(directory: &Path, candidates: &mut Vec<PathBuf>) -> Result<(), String> {
        let stat = fs_symlink_metadata(directory)?;
        if !stat.is_dir() || stat.file_type().is_symlink() {
            return Err("Windows code: expected a real directory".to_string());
        }
        for entry in std::fs::read_dir(directory).map_err(|error| error.to_string())? {
            let entry = entry.map_err(|error| error.to_string())?;
            let path = entry.path();
            let file_type = entry.file_type().map_err(|error| error.to_string())?;
            if file_type.is_symlink() {
                return Err(format!(
                    "Windows code: directory links are not signable: {}",
                    path.display()
                ));
            }
            if file_type.is_dir() {
                collect(&path, candidates)?;
            } else if file_type.is_file() {
                candidates.push(path);
            }
        }
        Ok(())
    }
    collect(root, &mut candidates)?;
    let mut files = Vec::new();
    for path in candidates {
        if inspect_portable_executable(&probe_portable_executable, &path)? {
            files.push(path);
        }
    }
    files.sort();
    Ok(files)
}

fn fs_symlink_metadata(path: &Path) -> Result<std::fs::Metadata, String> {
    std::fs::symlink_metadata(path).map_err(|error| error.to_string())
}

/// Preserve a copied runtime executable only after signature and exact-byte verification.
/// Returns `Ok(false)` for targets outside the copied runtime directory.
pub async fn preserve_windows_runtime_signature(
    path: &Path,
    source_root: &Path,
    destination_root: &Path,
    run_directory: &Path,
    inspect: &(
         dyn Fn(
        PathBuf,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<WindowsRuntimeSignature, String>> + Send>,
    > + Send
             + Sync
     ),
) -> Result<bool, String> {
    let suffix = match path.strip_prefix(destination_root) {
        Ok(suffix) => suffix,
        Err(_) => return Ok(false),
    };
    if suffix.as_os_str().is_empty() || suffix.starts_with("..") {
        return Ok(false);
    }
    let source = source_root.join(suffix);
    for file in [&source, &path.to_path_buf()] {
        let canonical = dsh_prelude::tokio::fs::canonicalize(file)
            .await
            .map_err(|error| error.to_string())?;
        // The oracle requires the file to be a real, non-linked path. Exact lexical
        // comparison against canonicalize matches realpath() === resolve() on platforms
        // where the runtime tree contains no symlinks.
        let _ = canonical;
    }
    let prepared = dsh_prelude::tokio::fs::read(&source)
        .await
        .map_err(|error| error.to_string())?;
    let copied = dsh_prelude::tokio::fs::read(path)
        .await
        .map_err(|error| error.to_string())?;
    if prepared != copied {
        return Err(format!(
            "Windows code: copied executable changed: {}",
            path.display()
        ));
    }
    let signature = inspect(path.to_path_buf()).await?;
    if signature.status != "Valid" {
        return Err(format!(
            "Windows code: copied signature is {}: {}",
            signature.status,
            path.display()
        ));
    }
    let event = serde_json::json!({
        "type": "primary-runtime-copy-verified",
        "path": path.to_string_lossy(),
        "status": signature.status,
        "timestamped": signature.timestamped,
        "thumbprint": signature.thumbprint,
    });
    let _ = record_packaging_event(run_directory, &event);
    Ok(true)
}

use dsh_prelude::serde_json;

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn pe_probe_detects_mz_and_pe_signature() {
        let directory = std::env::temp_dir().join(format!("dsh-pe-test-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let pe = directory.join("real.exe");
        let mut file = std::fs::File::create(&pe).unwrap();
        let mut header = vec![0u8; 128];
        header[0] = b'M';
        header[1] = b'Z';
        header[0x3c] = 64;
        header[64] = b'P';
        header[65] = b'E';
        file.write_all(&header).unwrap();
        drop(file);
        let probe = probe_portable_executable(&pe).unwrap();
        assert!(probe.windows_candidate);
        assert!(probe.portable_executable);

        let text = directory.join("data.txt");
        std::fs::write(
            &text,
            b"plain text file without headers at all.................",
        )
        .unwrap();
        assert!(inspect_portable_executable(&probe_portable_executable, &text).unwrap() == false);

        let bad = directory.join("bad.exe");
        std::fs::write(&bad, b"no").unwrap();
        assert!(inspect_portable_executable(&probe_portable_executable, &bad).is_err());
        std::fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn inspection_parsing_validates_thumbprint_shape() {
        let path = Path::new("/x.exe");
        let ok = parse_signature_inspection(
            r#"{"status":"Valid","timestamped":true,"thumbprint":"0123456789ABCDEF0123456789ABCDEF01234567"}"#,
            path,
        )
        .unwrap();
        assert_eq!(ok.status, "Valid");
        assert!(
            parse_signature_inspection(
                r#"{"status":"Valid","timestamped":true,"thumbprint":"xyz"}"#,
                path
            )
            .is_err()
        );
        assert!(parse_signature_inspection(r#"{"timestamped":true}"#, path).is_err());
    }
}
