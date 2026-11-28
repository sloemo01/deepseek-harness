//! Windows packaging summaries, signature inspection, cache directories,
//! interlocks, token public-key identity, and ASAR unpack validation.

use super::asar::*;
use crate::units::u012b::{common::*, packaging::*};
use dsh_prelude::{
    anyhow::{anyhow, bail},
    serde::{Deserialize, Serialize},
    serde_json::{self, Value},
};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Stdio,
};

fn markdown_text(value: &str) -> String {
    html_markdown_escape(value)
}

pub fn windows_packaging_summary(environment: &Environment) -> String {
    let row = |label: &str, value: Option<&String>, fallback: &str| {
        format!(
            "| {label} | {} |",
            value
                .filter(|value| !value.is_empty())
                .map(|value| format!("<code>{}</code>", markdown_text(value)))
                .unwrap_or_else(|| fallback.to_owned())
        )
    };
    [
        "## Windows 打包参数",
        "",
        "以下记录输入参数与已解析结果，不代表构建、签名或发布成功；执行结果以各步骤状态为准。",
        "",
        "### 输入参数",
        "",
        "| 项目 | 选择值 |",
        "| --- | --- |",
        &row("源码 ref", environment.get("PACKAGE_SOURCE_REF"), "未提供"),
        &row("环境", environment.get("DSH_PACKAGING_PRESET"), "未提供"),
        &row(
            "升级通道",
            environment.get("DSH_DESKTOP_UPDATE_CHANNEL"),
            "未提供",
        ),
        &row(
            "版本模式",
            environment.get("PACKAGE_INPUT_VERSION_MODE"),
            "未提供",
        ),
        &row(
            "手动版本号",
            environment.get("PACKAGE_BUILD_VERSION"),
            "未填写",
        ),
        &row(
            "签名方式（请求）",
            environment.get("PACKAGE_SIGNING"),
            "未提供",
        ),
        &row(
            "安装器压缩等级",
            environment.get("PACKAGE_WINDOWS_COMPRESSION_LEVEL"),
            "未提供",
        ),
        &row(
            "测试 release ID（输入）",
            environment.get("PACKAGE_TEST_RELEASE_ID"),
            "使用机器默认值（本摘要不读取）",
        ),
        &row(
            "缓存命名空间",
            environment.get("PACKAGE_CACHE_NAMESPACE"),
            "共享缓存",
        ),
        "",
        "### 执行信息",
        "",
        "| 项目 | 已知值 |",
        "| --- | --- |",
        &row("平台", Some(&"win-x64".to_owned()), "未提供"),
        &row(
            "工作流 ref",
            environment.get("GITHUB_WORKFLOW_REF"),
            "未提供",
        ),
        &row(
            "工作流 SHA",
            environment.get("GITHUB_WORKFLOW_SHA"),
            "未提供",
        ),
        &row(
            "检出源码 SHA",
            environment.get("PACKAGE_SOURCE_SHA"),
            "尚未取得",
        ),
        &row(
            "解析后的版本号",
            environment.get("PACKAGE_VERSION"),
            "尚未解析成功",
        ),
        &row("Runner", environment.get("RUNNER_NAME"), "未提供"),
        &row("运行 ID", environment.get("GITHUB_RUN_ID"), "未提供"),
        &row("尝试次数", environment.get("GITHUB_RUN_ATTEMPT"), "未提供"),
        "",
    ]
    .join("\n")
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct WindowsSignatureInspection {
    pub status: String,
    pub timestamped: bool,
    pub thumbprint: Option<String>,
}

pub fn parse_signature_rows(
    stdout: &str,
    stderr: &str,
    files: &[impl AsRef<str>],
) -> Result<Vec<WindowsSignatureInspection>> {
    let rows: Vec<&str> = stdout.trim().lines().collect();
    if !stderr.is_empty()
        || rows.len() != files.len()
        || (stdout.trim().is_empty() && !files.is_empty())
    {
        bail!("Windows signature batch: incomplete inspection output");
    }
    rows.iter()
        .enumerate()
        .map(|(index, row)| {
            let value: Value = serde_json::from_str(row).map_err(|_| {
                anyhow!(
                    "Windows signature batch: invalid inspection output: {}",
                    files[index].as_ref()
                )
            })?;
            let thumbprint_valid = match value.get("thumbprint") {
                Some(Value::Null) | None => true,
                Some(Value::String(thumbprint)) => {
                    thumbprint.len() == 40
                        && thumbprint.bytes().all(|byte| byte.is_ascii_hexdigit())
                }
                _ => false,
            };
            if value.get("path").and_then(Value::as_str) != Some(files[index].as_ref())
                || value.get("status").and_then(Value::as_str).is_none()
                || value.get("timestamped").and_then(Value::as_bool).is_none()
                || !thumbprint_valid
            {
                bail!(
                    "Windows signature batch: invalid inspection output: {}",
                    files[index].as_ref()
                );
            }
            Ok(WindowsSignatureInspection {
                status: value["status"].as_str().unwrap().to_owned(),
                timestamped: value["timestamped"].as_bool().unwrap(),
                thumbprint: value
                    .get("thumbprint")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
            })
        })
        .collect()
}

const SIGNATURE_BATCH_COMMAND: &str = "$ErrorActionPreference=\"Stop\"; [Console]::InputEncoding=[System.Text.UTF8Encoding]::new(); [Console]::OutputEncoding=[System.Text.UTF8Encoding]::new(); Import-Module \"$PSHOME/Modules/Microsoft.PowerShell.Security/Microsoft.PowerShell.Security.psd1\" -ErrorAction Stop; Import-Module \"$PSHOME/Modules/Microsoft.PowerShell.Utility/Microsoft.PowerShell.Utility.psd1\" -ErrorAction Stop; $files=[Console]::In.ReadToEnd()|ConvertFrom-Json; foreach($file in $files){ $s=Get-AuthenticodeSignature -LiteralPath $file; [pscustomobject]@{path=$file;status=[string]$s.Status;timestamped=($null -ne $s.TimeStamperCertificate);thumbprint=$s.SignerCertificate.Thumbprint}|ConvertTo-Json -Compress }";

pub async fn inspect_batch(files: &[String]) -> Result<Vec<WindowsSignatureInspection>> {
    use dsh_prelude::tokio::io::AsyncWriteExt;
    let mut child = dsh_prelude::tokio::process::Command::new("pwsh")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            SIGNATURE_BATCH_COMMAND,
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(serde_json::to_string(files)?.as_bytes())
            .await?;
    }
    let output = child.wait_with_output().await?;
    if !output.status.success() {
        bail!("Windows signature batch: incomplete inspection output");
    }
    parse_signature_rows(
        &String::from_utf8_lossy(&output.stdout),
        &String::from_utf8_lossy(&output.stderr),
        files,
    )
}

pub async fn inspect_signatures_batched(
    files: &[String],
) -> Result<Vec<WindowsSignatureInspection>> {
    let mut signatures = Vec::new();
    for offset in (0..files.len()).step_by(128) {
        let end = files.len().min(offset + 128);
        let mut groups = Vec::new();
        for index in (offset..end).step_by(32) {
            groups.push(files[index..files.len().min(index + 32)].to_vec());
        }
        let settled = dsh_prelude::futures::future::join_all(
            groups
                .into_iter()
                .map(|group| async move { inspect_batch(&group).await }),
        )
        .await;
        for result in settled {
            signatures.extend(result?);
        }
    }
    Ok(signatures)
}

pub fn resolve_windows_signature_cache_directory(environment: &Environment) -> Result<PathBuf> {
    let path = environment
        .get("DSH_DESKTOP_WINDOWS_SIGNATURE_CACHE_DIR")
        .cloned()
        .unwrap_or_else(|| {
            let home = std::env::var("USERPROFILE")
                .or_else(|_| std::env::var("HOME"))
                .unwrap_or_default();
            Path::new(&home)
                .join(".dsh-desktop-signing/signature-cache/v1")
                .to_string_lossy()
                .into_owned()
        });
    let bytes = path.as_bytes();
    if bytes.len() < 3
        || !bytes[0].is_ascii_alphabetic()
        || bytes[1] != b':'
        || !matches!(bytes[2], b'/' | b'\\')
        || path[2..].contains(':')
        || path.contains(['\0', '\r', '\n'])
    {
        bail!("DSH_DESKTOP_WINDOWS_SIGNATURE_CACHE_DIR must be an absolute local drive directory");
    }
    Ok(PathBuf::from(path))
}

pub async fn prepare_windows_signature_cache_directory(
    path: impl AsRef<Path>,
    existing_source: bool,
) -> Result<()> {
    if !cfg!(windows) {
        bail!("Windows signature cache directory validation requires Windows");
    }
    let mut args = vec![
        "-NoProfile".to_owned(),
        "-NonInteractive".to_owned(),
        "-ExecutionPolicy".to_owned(),
        "Bypass".to_owned(),
        "-File".to_owned(),
        "windows-signature-cache-directory.ps1".to_owned(),
        "-CachePath".to_owned(),
        path.as_ref().to_string_lossy().into_owned(),
    ];
    if existing_source {
        args.push("-ExistingSource".to_owned());
    }
    let output = dsh_prelude::tokio::process::Command::new("powershell.exe")
        .args(&args)
        .output()
        .await?;
    if !output.status.success() {
        bail!("Windows signature cache directory validation failed");
    }
    let canonical = dsh_prelude::tokio::fs::canonicalize(path.as_ref()).await?;
    if !canonical
        .to_string_lossy()
        .eq_ignore_ascii_case(&path.as_ref().to_string_lossy())
    {
        bail!(
            "Signature cache directory is redirected; configure DSH_DESKTOP_WINDOWS_SIGNATURE_CACHE_DIR outside redirected storage"
        );
    }
    Ok(())
}

#[derive(Clone, Debug)]
pub struct WindowsSigningStageOptions {
    pub stage: String,
    pub state_directory: Option<PathBuf>,
}

pub async fn with_windows_signing_stage<T, F, Fut>(
    options: WindowsSigningStageOptions,
    operation: F,
) -> Result<T>
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = Result<T>>,
{
    let configured_state_directory = options.state_directory.clone();
    let root = options.state_directory.unwrap_or_else(|| {
        PathBuf::from(
            std::env::var("USERPROFILE")
                .or_else(|_| std::env::var("HOME"))
                .unwrap_or_default(),
        )
        .join(".dsh-desktop-signing")
    });
    dsh_prelude::tokio::fs::create_dir_all(&root).await?;
    let metadata = dsh_prelude::tokio::fs::symlink_metadata(&root).await?;
    let canonical = dsh_prelude::tokio::fs::canonicalize(&root).await?;
    if !metadata.is_dir() || metadata.file_type().is_symlink() || canonical != root {
        bail!("Windows signing stage requires an unlinked local state directory");
    }
    let lock = root.join("stage.lock");
    let file = loop {
        match dsh_prelude::tokio::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&lock)
            .await
        {
            Ok(file) => break file,
            Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
                record_packaging_event(
                    configured_state_directory.clone().unwrap_or(root.clone()),
                    serde_json::json!({"type":"signing-stage-wait","stage":options.stage}),
                )?;
                dsh_prelude::tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            }
            Err(error) => return Err(error.into()),
        }
    };
    let result = operation().await;
    drop(file);
    result
}

#[derive(Clone, Debug)]
pub struct WindowsSigningAttemptOptions {
    pub run_directory: Option<PathBuf>,
    pub state_directory: Option<PathBuf>,
    pub target: String,
}

pub struct WindowsSigningAttempt {
    pub attempt_id: String,
    pub run_directory: PathBuf,
    pub lock: PathBuf,
    pub target: String,
}

impl WindowsSigningAttempt {
    pub fn started(&self, pid: Option<u32>) -> Result<()> {
        record_packaging_event(
            &self.run_directory,
            serde_json::json!({"type":"sign-command-start","attemptId":self.attempt_id,"commandPid":pid}),
        )
    }

    pub fn success(&self) -> Result<()> {
        record_packaging_event(
            &self.run_directory,
            serde_json::json!({"type":"sign-success","attemptId":self.attempt_id,"target":self.target}),
        )?;
        let value: Value = serde_json::from_str(&fs::read_to_string(&self.lock)?)?;
        if value.get("attemptId").and_then(Value::as_str) != Some(self.attempt_id.as_str()) {
            bail!("Windows signing interlock ownership changed");
        }
        fs::remove_file(&self.lock)?;
        Ok(())
    }

    pub fn failure(&self, code: Option<String>, diagnostic: &str) -> Result<()> {
        let result = record_packaging_event(
            &self.run_directory,
            serde_json::json!({
                "type":"sign-failure","attemptId":self.attempt_id,"target":self.target,"code":code,"diagnostic":diagnostic,
            }),
        );
        let _ = fail_packaging_run(&self.run_directory, "hardware-signing-failed");
        result
    }
}

pub fn begin_windows_signing_attempt(
    options: WindowsSigningAttemptOptions,
) -> Result<WindowsSigningAttempt> {
    let run_directory = options
        .run_directory
        .or_else(|| {
            std::env::var("DSH_DESKTOP_PACKAGING_RUN_DIR")
                .ok()
                .map(PathBuf::from)
        })
        .filter(|path| path.is_absolute() && path.join("run.json").exists())
        .ok_or_else(|| {
            anyhow!(
                "Windows hardware signing requires a supervised packaging run with retained records"
            )
        })?;
    if run_directory.join("fatal.json").exists() {
        bail!("Windows signing refused: packaging run already failed");
    }
    let root = options.state_directory.unwrap_or_else(|| {
        PathBuf::from(
            std::env::var("USERPROFILE")
                .or_else(|_| std::env::var("HOME"))
                .unwrap_or_default(),
        )
        .join(".dsh-desktop-signing")
    });
    let lock = root.join("attempt.json");
    let attempt_id = dsh_prelude::uuid::Uuid::new_v4().to_string();
    fs::create_dir_all(&root)?;
    if lock.exists() {
        let _ = fail_packaging_run(&run_directory, "hardware-signing-interlock-unavailable");
        bail!(
            "Windows signing refused: interlock unavailable at {}; inspect the previous attempt before administrator-approved recovery (EEXIST)",
            lock.display()
        );
    }
    write_exclusive_sync(
        &lock,
        &format!("{}\n", serde_json::to_string(&serde_json::json!({
            "attemptId": attempt_id,
            "runDirectory": run_directory,
            "pid": std::process::id(),
            "startedAt": dsh_prelude::chrono::Utc::now().to_rfc3339_opts(dsh_prelude::chrono::SecondsFormat::Millis, true),
            "target": options.target,
        }))?),
        Some(0o600),
    ).map_err(|error| {
        let _ = fail_packaging_run(&run_directory, "hardware-signing-interlock-unavailable");
        anyhow!("Windows signing refused: interlock unavailable at {}; inspect the previous attempt before administrator-approved recovery ({error})", lock.display())
    })?;
    if let Err(error) = record_packaging_event(
        &run_directory,
        serde_json::json!({"type":"sign-start","attemptId":attempt_id,"target":options.target}),
    ) {
        let _ = fail_packaging_run(&run_directory, "signing-audit-write-failed");
        return Err(error);
    }
    Ok(WindowsSigningAttempt {
        attempt_id,
        run_directory,
        lock,
        target: options.target,
    })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", crate = "dsh_prelude::serde")]
pub enum WindowsTokenIdentity {
    Matched,
    CertificateMismatch,
    ProviderUnavailable,
    ContainerUnavailable,
    Unknown,
}

#[derive(Clone, Debug)]
pub struct PublicKeyQuery {
    pub container: String,
    pub environment: Environment,
}

pub async fn query_public_keys(query: &PublicKeyQuery) -> Result<String> {
    let environment = scrub_sensitive_environment(&query.environment);
    let mut command = dsh_prelude::tokio::process::Command::new("pwsh");
    command
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-File",
            "windows-token-public-key.ps1",
        ])
        .env_clear()
        .envs(environment)
        .env("DSH_TOKEN_PUBLIC_CONTAINER", &query.container)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let output = command.output().await?;
    if !output.status.success() || !output.stderr.is_empty() {
        bail!("Public-key query returned diagnostics");
    }
    Ok(String::from_utf8(output.stdout)?)
}

fn der_len(length: usize) -> Vec<u8> {
    if length < 128 {
        vec![length as u8]
    } else {
        let bytes = length.to_be_bytes();
        let first = bytes
            .iter()
            .position(|byte| *byte != 0)
            .unwrap_or(bytes.len() - 1);
        let body = &bytes[first..];
        std::iter::once(0x80 | body.len() as u8)
            .chain(body.iter().copied())
            .collect()
    }
}

fn der(tag: u8, body: &[u8]) -> Vec<u8> {
    let mut output = vec![tag];
    output.extend(der_len(body.len()));
    output.extend_from_slice(body);
    output
}

fn der_integer(bytes: &[u8]) -> Vec<u8> {
    let mut body = bytes.to_vec();
    while body.len() > 1 && body[0] == 0 {
        body.remove(0);
    }
    if body.first().is_some_and(|byte| byte & 0x80 != 0) {
        body.insert(0, 0);
    }
    der(0x02, &body)
}

fn rsa_spki(modulus_be: &[u8], exponent_be: &[u8]) -> Vec<u8> {
    let mut key = der_integer(modulus_be);
    key.extend(der_integer(exponent_be));
    let key_sequence = der(0x30, &key);
    let rsa_oid = der(
        0x06,
        &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x01],
    );
    let null = der(0x05, &[]);
    let mut algorithm_body = rsa_oid;
    algorithm_body.extend(null);
    let algorithm = der(0x30, &algorithm_body);
    let mut bit_body = vec![0];
    bit_body.extend(key_sequence);
    let bit_string = der(0x03, &bit_body);
    let mut spki_body = algorithm;
    spki_body.extend(bit_string);
    der(0x30, &spki_body)
}

pub fn public_blob_key(value: &str) -> Result<Vec<u8>> {
    let bytes = base64_decode(value)?;
    if base64_encode(&bytes) != value
        || bytes.len() < 20
        || bytes[0] != 6
        || bytes[1] != 2
        || u16::from_le_bytes(bytes[2..4].try_into()?) != 0
        || !matches!(u32::from_le_bytes(bytes[4..8].try_into()?), 0x2400 | 0xa400)
        || u32::from_le_bytes(bytes[8..12].try_into()?) != 0x31415352
    {
        bail!("Invalid RSA public blob");
    }
    let bits = u32::from_le_bytes(bytes[12..16].try_into()?) as usize;
    let exponent = u32::from_le_bytes(bytes[16..20].try_into()?);
    if bits < 512
        || bits % 8 != 0
        || bytes.len() != 20 + bits / 8
        || exponent < 3
        || exponent % 2 == 0
    {
        bail!("Invalid RSA public parameters");
    }
    let mut modulus: Vec<u8> = bytes[20..].to_vec();
    modulus.reverse();
    Ok(rsa_spki(&modulus, &exponent.to_be_bytes()))
}

fn extract_spki_from_certificate(certificate: &[u8]) -> Result<Vec<u8>> {
    fn read_tlv(bytes: &[u8], mut offset: usize) -> Option<(u8, usize, usize, usize)> {
        if offset + 2 > bytes.len() {
            return None;
        }
        let tag = bytes[offset];
        offset += 1;
        let first = bytes[offset];
        offset += 1;
        let mut length = usize::from(first);
        if first & 0x80 != 0 {
            let count = usize::from(first & 0x7f);
            if count == 0 || count > 4 || offset + count > bytes.len() {
                return None;
            }
            length = 0;
            for _ in 0..count {
                length = (length << 8) | usize::from(bytes[offset]);
                offset += 1;
            }
        }
        let end = offset.checked_add(length)?;
        (end <= bytes.len()).then_some((tag, offset, end, end))
    }
    let rsa_oid = [
        0x06, 0x09, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x01,
    ];
    for index in 0..certificate.len().saturating_sub(rsa_oid.len() + 16) {
        if certificate[index..index + rsa_oid.len()] != rsa_oid {
            continue;
        }
        // The SPKI sequence begins before the algorithm sequence. Walk outward a
        // small bounded distance and choose the sequence whose contents parse to
        // the end of the public-key bit string.
        for start in (index.saturating_sub(32)..=index).rev() {
            if certificate[start] != 0x30 {
                continue;
            }
            let Some((0x30, body, end, _)) = read_tlv(certificate, start) else {
                continue;
            };
            if end <= index + rsa_oid.len() {
                continue;
            }
            let spki = &certificate[start..end];
            // The complete SubjectPublicKeyInfo is accepted when its final BIT
            // STRING itself parses inside the sequence.
            let mut cursor = body;
            let mut valid = false;
            while cursor < end {
                let Some((tag, value_start, value_end, tlv_end)) = read_tlv(certificate, cursor)
                else {
                    break;
                };
                if tag == 0x03
                    && value_end > value_start
                    && certificate[value_start] == 0
                    && tlv_end == end
                {
                    valid = true;
                }
                cursor = tlv_end;
                if cursor == end {
                    break;
                }
            }
            if valid {
                return Ok(spki.to_vec());
            }
        }
    }
    bail!("Invalid certificate public key")
}

pub async fn inspect_windows_token_identity(
    query_input: &PublicKeyQuery,
    certificate: &[u8],
    query_output: Option<&str>,
) -> WindowsTokenIdentity {
    let result = async {
        let stdout = match query_output {
            Some(output) => output.to_owned(),
            None => query_public_keys(query_input).await?,
        };
        let value: Value = serde_json::from_str(&stdout)?;
        let status = value.get("status").and_then(Value::as_str).unwrap_or("");
        if status == "provider-unavailable" {
            return Ok(WindowsTokenIdentity::ProviderUnavailable);
        }
        if status == "container-unavailable" {
            return Ok(WindowsTokenIdentity::ContainerUnavailable);
        }
        if status != "public-keys" {
            bail!("incomplete");
        }
        let keys = value
            .get("publicKeys")
            .and_then(Value::as_array)
            .filter(|keys| !keys.is_empty() && keys.len() <= 2)
            .ok_or_else(|| anyhow!("incomplete"))?;
        let expected = extract_spki_from_certificate(certificate)?;
        for key in keys {
            let key = key.as_str().ok_or_else(|| anyhow!("Invalid public key"))?;
            if public_blob_key(key)? == expected {
                return Ok(WindowsTokenIdentity::Matched);
            }
        }
        Ok(WindowsTokenIdentity::CertificateMismatch)
    }
    .await;
    result.unwrap_or(WindowsTokenIdentity::Unknown)
}

pub fn windows_token_identity_failure(result: WindowsTokenIdentity) -> String {
    let reason = match result {
        WindowsTokenIdentity::ProviderUnavailable => {
            "The configured eToken provider is unavailable; check the SafeNet driver."
        }
        WindowsTokenIdentity::ContainerUnavailable => {
            "The configured container could not be opened; after replacing the UKey, check its container name and visibility."
        }
        WindowsTokenIdentity::CertificateMismatch => {
            "The returned container public keys do not match the configured certificate; check the certificate and container after replacing the UKey."
        }
        _ => {
            "The container public identity could not be confirmed; check that PowerShell 7 (pwsh) can start, then check device visibility and SafeNet public-information support."
        }
    };
    format!(
        "{reason} No PIN was supplied and no signing was attempted by this check. Signing stopped; device lock and PIN retry counts are unknown."
    )
}

pub fn unpack_pattern(path: &str) -> String {
    let mut output = String::new();
    for character in path.replace('\\', "/").chars() {
        match character {
            '{' | '}' => output.push('?'),
            '[' | ']' | '(' | ')' | '*' | '?' | '+' | '@' | '#' => {
                output.push('[');
                output.push(character);
                output.push(']');
            }
            '!' if output.is_empty() => output.push_str("@(!)"),
            other => output.push(other),
        }
    }
    output
}

pub async fn windows_runtime_code(root: impl AsRef<Path>) -> Result<Vec<PathBuf>> {
    let mut candidates = Vec::new();
    fn collect(path: &Path, candidates: &mut Vec<PathBuf>) -> Result<()> {
        let metadata = fs::symlink_metadata(path)?;
        if !metadata.is_dir() || metadata.file_type().is_symlink() {
            bail!("Windows code: expected a real directory");
        }
        for entry in fs::read_dir(path)? {
            let entry = entry?;
            let path = entry.path();
            let metadata = fs::symlink_metadata(&path)?;
            if metadata.file_type().is_symlink() {
                bail!(
                    "Windows code: directory links are not signable: {}",
                    path.display()
                );
            }
            if metadata.is_dir() {
                collect(&path, candidates)?;
            } else if metadata.is_file() {
                candidates.push(path);
            }
        }
        Ok(())
    }
    collect(root.as_ref(), &mut candidates)?;
    let mut files = Vec::new();
    for path in candidates {
        let bytes = fs::read(&path)?;
        let mz = bytes.len() >= 2 && bytes[..2] == [0x4d, 0x5a];
        let pe = if bytes.len() >= 64 && mz {
            let offset = u32::from_le_bytes(bytes[0x3c..0x40].try_into()?) as usize;
            offset >= 64
                && bytes
                    .get(offset..offset + 4)
                    .is_some_and(|sig| sig == [0x50, 0x45, 0, 0])
        } else {
            false
        };
        if pe {
            files.push(path);
        } else if mz
            || matches!(
                path.extension()
                    .and_then(|x| x.to_str())
                    .map(str::to_ascii_lowercase)
                    .as_deref(),
                Some("exe" | "dll" | "pyd")
            )
        {
            bail!("Windows code: invalid PE file: {}", path.display());
        }
    }
    files.sort();
    Ok(files)
}

pub fn inside(root: impl AsRef<Path>, file: impl AsRef<Path>) -> bool {
    let root = root
        .as_ref()
        .canonicalize()
        .unwrap_or_else(|_| root.as_ref().to_path_buf());
    let file = file
        .as_ref()
        .canonicalize()
        .unwrap_or_else(|_| file.as_ref().to_path_buf());
    file.starts_with(root)
}

#[derive(Clone, Debug)]
pub struct WindowsAsarPackContext {
    pub app_dir: PathBuf,
    pub files: Vec<Value>,
    pub asar_unpack: Vec<String>,
}

fn copy_tree(source: &Path, target: &Path) -> Result<()> {
    fs::create_dir(target)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let metadata = fs::symlink_metadata(entry.path())?;
        let output = target.join(entry.file_name());
        if output.exists() {
            bail!(
                "Windows ASAR: staging destination exists: {}",
                output.display()
            );
        }
        if metadata.is_dir() {
            copy_tree(&entry.path(), &output)?;
        } else if metadata.is_file() {
            fs::copy(entry.path(), output)?;
        } else {
            bail!(
                "Windows ASAR: unsupported source entry: {}",
                entry.path().display()
            );
        }
    }
    Ok(())
}

/// Install source-relative PE patterns in the configuration consumed by the
/// builder. The returned paths are relative to the original prepared directory.
pub async fn prepare_windows_asar_unpack(
    context: &mut WindowsAsarPackContext,
    source_root: impl AsRef<Path>,
) -> Result<Vec<String>> {
    let source_root = source_root.as_ref();
    let files = windows_runtime_code(source_root)
        .await?
        .into_iter()
        .map(|file| {
            file.strip_prefix(source_root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/")
        })
        .collect::<Vec<_>>();
    let app_dir = context.app_dir.clone();
    let mut copy_root = source_root.to_path_buf();
    if !inside(&app_dir, source_root) {
        let parent = app_dir.join(".desktop-build");
        fs::create_dir_all(&parent)?;
        let stage = parent.join(format!(
            "asar-source-{}",
            dsh_prelude::uuid::Uuid::new_v4().simple()
        ));
        copy_root = stage.join("dsh");
        copy_tree(source_root, &copy_root)?;
        let source_canon = source_root.canonicalize()?;
        let copy_canon = copy_root.canonicalize()?;
        for file in &mut context.files {
            let Some(object) = file.as_object_mut() else {
                continue;
            };
            let Some(from) = object.get("from").and_then(Value::as_str) else {
                continue;
            };
            let resolved = app_dir
                .join(from)
                .canonicalize()
                .unwrap_or_else(|_| app_dir.join(from));
            if resolved.starts_with(&source_canon) {
                let relative = resolved.strip_prefix(&source_canon).unwrap();
                object.insert(
                    "from".to_owned(),
                    Value::String(copy_canon.join(relative).to_string_lossy().into_owned()),
                );
            }
        }
    }
    for file in &files {
        let portable = copy_root
            .join(&file)
            .strip_prefix(&app_dir)
            .unwrap_or(&copy_root.join(&file))
            .to_string_lossy()
            .replace('\\', "/");
        context.asar_unpack.push(unpack_pattern(&portable));
    }
    Ok(files)
}

pub async fn verify_windows_asar_unpack(
    source_root: impl AsRef<Path>,
    resources_dir: impl AsRef<Path>,
    files: &[impl AsRef<str>],
) -> Result<()> {
    let archive = AsarArchive::read(resources_dir.as_ref().join("app.asar"))?;
    for file in files {
        let file = file.as_ref();
        let entry = archive.get_file(&format!("dsh/{file}"), false)?;
        if !entry.unpacked || entry.link.is_some() {
            bail!("Windows ASAR: PE must be unpacked: {file}");
        }
        let copied = resources_dir
            .as_ref()
            .join("app.asar.unpacked/dsh")
            .join(file);
        let metadata = fs::symlink_metadata(&copied)?;
        if !metadata.is_file() || metadata.file_type().is_symlink() {
            bail!("Windows ASAR: expected a real PE file: {file}");
        }
        if fs::read(source_root.as_ref().join(file))? != fs::read(&copied)? {
            bail!("Windows ASAR: PE bytes changed: {file}");
        }
    }
    Ok(())
}
