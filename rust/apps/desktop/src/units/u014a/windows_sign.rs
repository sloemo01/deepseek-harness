//! Windows hardware-signing configuration, secret redaction, certificate
//! identity validation, Authenticode repair, and signing-queue orchestration.

use super::support::{Environment, Result};
use base64::Engine;
use dsh_prelude::serde_json::{Value, json};
use regex::Regex;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs::{self, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

const CODE_SIGNING_EKU: &str = "1.3.6.1.5.5.7.3.3";
const WINDOWS_SIGNING_ENVIRONMENT_PREFIX: &str = "DSH_DESKTOP_WINDOWS_";
const PE_HEADER_READ_SIZE: usize = 4096;
const PE32_MAGIC: u16 = 0x10b;
const PE32_PLUS_MAGIC: u16 = 0x20b;

/// Remove inherited credentials before starting a signing-related subprocess.
pub fn scrub_windows_signing_environment(environment: &Environment) -> Environment {
    let sensitive = Regex::new(r"(?i)(?:KEY|SECRET|TOKEN|PASSWORD)").unwrap();
    environment
        .iter()
        .filter(|(name, _)| {
            !sensitive.is_match(name) && !name.starts_with(WINDOWS_SIGNING_ENVIRONMENT_PREFIX)
        })
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect()
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WindowsTokenIdentity {
    pub key_container: String,
    pub token_pin: String,
}

pub fn resolve_token_identity(input: &Environment) -> Result<WindowsTokenIdentity> {
    let key_container = input
        .get("keyContainer")
        .or_else(|| input.get("DSH_DESKTOP_WINDOWS_KEY_CONTAINER"))
        .map(|value| value.trim())
        .unwrap_or("");
    if key_container.is_empty() {
        return Err(
            "DSH_DESKTOP_WINDOWS_KEY_CONTAINER must contain the SafeNet private-key container name"
                .to_string(),
        );
    }
    if key_container.contains(['"', '\r', '\n']) {
        return Err(
            "DSH_DESKTOP_WINDOWS_KEY_CONTAINER cannot contain quotes or line breaks".to_string(),
        );
    }
    let token_pin = input
        .get("tokenPin")
        .or_else(|| input.get("DSH_DESKTOP_WINDOWS_TOKEN_PIN"))
        .cloned()
        .unwrap_or_default();
    if token_pin.is_empty() {
        return Err(
            "DSH_DESKTOP_WINDOWS_TOKEN_PIN must contain the SafeNet Token Password".to_string(),
        );
    }
    if token_pin.contains([']', '"', '\r', '\n']) {
        return Err(
            "DSH_DESKTOP_WINDOWS_TOKEN_PIN cannot contain \"]\", quotes, or line breaks because the SafeNet key-container syntax uses them as delimiters"
                .to_string(),
        );
    }
    Ok(WindowsTokenIdentity {
        key_container: key_container.to_string(),
        token_pin,
    })
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WindowsCertificate {
    pub ca: bool,
    pub key_usage: Vec<String>,
    pub fingerprint: String,
    pub subject: HashMap<String, String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ResolvedCertificateFile {
    pub path: PathBuf,
    pub certificate: WindowsCertificate,
}

struct DerReader<'a> {
    bytes: &'a [u8],
    position: usize,
}

impl<'a> DerReader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, position: 0 }
    }

    fn tlv(&mut self) -> Result<(u8, &'a [u8])> {
        if self.position + 2 > self.bytes.len() {
            return Err("invalid DER: truncated TLV".to_string());
        }
        let tag = self.bytes[self.position];
        self.position += 1;
        let first = self.bytes[self.position];
        self.position += 1;
        let length = if first & 0x80 == 0 {
            first as usize
        } else {
            let count = (first & 0x7f) as usize;
            if count == 0 || count > 4 || self.position + count > self.bytes.len() {
                return Err("invalid DER: bad length".to_string());
            }
            let mut length = 0usize;
            for _ in 0..count {
                length = (length << 8) | self.bytes[self.position] as usize;
                self.position += 1;
            }
            length
        };
        if self.position + length > self.bytes.len() {
            return Err("invalid DER: truncated value".to_string());
        }
        let contents = &self.bytes[self.position..self.position + length];
        self.position += length;
        Ok((tag, contents))
    }

    fn finished(&self) -> bool {
        self.position == self.bytes.len()
    }
}

fn decode_oid(bytes: &[u8]) -> Result<String> {
    if bytes.is_empty() {
        return Err("invalid DER: empty object identifier".to_string());
    }
    let mut values = vec![(bytes[0] / 40).to_string(), (bytes[0] % 40).to_string()];
    let mut value = 0u64;
    let mut active = false;
    for byte in &bytes[1..] {
        active = true;
        value = (value << 7) | u64::from(byte & 0x7f);
        if byte & 0x80 == 0 {
            values.push(value.to_string());
            value = 0;
            active = false;
        }
    }
    if active {
        return Err("invalid DER: truncated object identifier".to_string());
    }
    Ok(values.join("."))
}

fn decode_string(tag: u8, bytes: &[u8]) -> String {
    match tag {
        0x1e => bytes
            .chunks_exact(2)
            .map(|pair| {
                char::from_u32(u32::from(u16::from_be_bytes([pair[0], pair[1]])))
                    .unwrap_or('\u{fffd}')
            })
            .collect(),
        0x1c => bytes
            .chunks_exact(4)
            .map(|quad| {
                char::from_u32(u32::from_be_bytes([quad[0], quad[1], quad[2], quad[3]]))
                    .unwrap_or('\u{fffd}')
            })
            .collect(),
        // PrintableString, IA5String and UTF8String are ASCII/UTF-8 in the
        // certificate subjects this validation accepts. TeletexString is
        // approximated as Latin-1, matching the certificates used for release.
        0x14 => bytes.iter().map(|byte| char::from(*byte)).collect(),
        _ => String::from_utf8_lossy(bytes).into_owned(),
    }
}

fn parse_name(contents: &[u8], output: &mut HashMap<String, String>) -> Result<()> {
    let mut reader = DerReader::new(contents);
    while !reader.finished() {
        let (set_tag, set) = reader.tlv()?;
        if set_tag != 0x31 {
            return Err("invalid DER: malformed X.509 RDN".to_string());
        }
        let mut set_reader = DerReader::new(set);
        while !set_reader.finished() {
            let (attribute_tag, attribute) = set_reader.tlv()?;
            if attribute_tag != 0x30 {
                return Err("invalid DER: malformed X.509 attribute".to_string());
            }
            let mut attribute_reader = DerReader::new(attribute);
            let (oid_tag, oid_bytes) = attribute_reader.tlv()?;
            if oid_tag != 0x06 {
                return Err("invalid DER: malformed X.509 attribute OID".to_string());
            }
            let oid = decode_oid(oid_bytes)?;
            let (value_tag, value_bytes) = attribute_reader.tlv()?;
            let key = match oid.as_str() {
                "2.5.4.3" => "CN",
                "2.5.4.10" => "O",
                "2.5.4.6" => "C",
                _ => continue,
            };
            output
                .entry(key.to_string())
                .or_insert_with(|| decode_string(value_tag, value_bytes));
        }
    }
    Ok(())
}

fn extension_contents(extensions: &[u8], wanted: &str) -> Result<Option<Vec<u8>>> {
    let (tag, sequence) = DerReader::new(extensions).tlv()?;
    if tag != 0x30 {
        return Err("invalid DER: malformed extensions".to_string());
    }
    let mut reader = DerReader::new(sequence);
    while !reader.finished() {
        let (extension_tag, extension) = reader.tlv()?;
        if extension_tag != 0x30 {
            return Err("invalid DER: malformed extension".to_string());
        }
        let mut extension_reader = DerReader::new(extension);
        let (oid_tag, oid_bytes) = extension_reader.tlv()?;
        if oid_tag != 0x06 {
            return Err("invalid DER: malformed extension OID".to_string());
        }
        let oid = decode_oid(oid_bytes)?;
        let mut next = extension_reader.tlv()?;
        if next.0 == 0x01 {
            next = extension_reader.tlv()?;
        }
        if next.0 != 0x04 {
            return Err("invalid DER: malformed extension value".to_string());
        }
        if oid == wanted {
            return Ok(Some(next.1.to_vec()));
        }
    }
    Ok(None)
}

fn parse_basic_constraints(contents: &[u8]) -> Result<bool> {
    let (tag, sequence) = DerReader::new(contents).tlv()?;
    if tag != 0x30 {
        return Err("invalid DER: malformed basic constraints".to_string());
    }
    let mut reader = DerReader::new(sequence);
    if reader.finished() {
        return Ok(false);
    }
    let (boolean_tag, value) = reader.tlv()?;
    Ok(boolean_tag == 0x01 && value.first().copied().unwrap_or(0) != 0)
}

fn parse_eku(contents: &[u8]) -> Result<Vec<String>> {
    let (tag, sequence) = DerReader::new(contents).tlv()?;
    if tag != 0x30 {
        return Err("invalid DER: malformed extended key usage".to_string());
    }
    let mut reader = DerReader::new(sequence);
    let mut usages = Vec::new();
    while !reader.finished() {
        let (oid_tag, oid) = reader.tlv()?;
        if oid_tag != 0x06 {
            return Err("invalid DER: malformed extended key usage OID".to_string());
        }
        usages.push(decode_oid(oid)?);
    }
    Ok(usages)
}

fn pem_to_der(bytes: &[u8]) -> Result<Vec<u8>> {
    if !bytes.starts_with(b"-----BEGIN") {
        return Ok(bytes.to_vec());
    }
    let text = String::from_utf8(bytes.to_vec())
        .map_err(|_| "certificate PEM is not UTF-8".to_string())?;
    let mut body = String::new();
    let mut inside = false;
    for line in text.lines() {
        if line == "-----BEGIN CERTIFICATE-----" {
            inside = true;
        } else if line == "-----END CERTIFICATE-----" {
            break;
        } else if inside {
            body.push_str(line.trim());
        }
    }
    base64::engine::general_purpose::STANDARD
        .decode(body)
        .map_err(|_| "certificate PEM is invalid".to_string())
}

/// Parse enough X.509 DER to reproduce Node's certificate identity contract:
/// CA status, extended key usage, SHA-256 fingerprint, and legacy subject
/// attributes needed by updater publisher pinning.
pub fn parse_x509_certificate(bytes: &[u8]) -> Result<WindowsCertificate> {
    let der = pem_to_der(bytes)?;
    let fingerprint = Sha256::digest(&der)
        .iter()
        .map(|byte| format!("{byte:02X}"))
        .collect::<Vec<_>>()
        .join(":");
    let mut outer = DerReader::new(&der);
    let (certificate_tag, certificate) = outer.tlv()?;
    if certificate_tag != 0x30 {
        return Err("invalid X.509 certificate".to_string());
    }
    let mut certificate_reader = DerReader::new(certificate);
    let (tbs_tag, tbs) = certificate_reader.tlv()?;
    if tbs_tag != 0x30 {
        return Err("invalid X.509 certificate".to_string());
    }
    let mut reader = DerReader::new(tbs);
    let (mut tag, mut contents) = reader.tlv()?;
    if tag == 0xa0 {
        (tag, contents) = reader.tlv()?;
    }
    if tag != 0x02 {
        return Err("invalid X.509 certificate".to_string());
    }
    let _serial = contents;
    let _ = reader.tlv()?; // signature algorithm
    let (issuer_tag, issuer) = reader.tlv()?;
    if issuer_tag != 0x30 {
        return Err("invalid X.509 certificate".to_string());
    }
    let _issuer = issuer;
    let mut subject = HashMap::new();
    let _ = reader.tlv()?; // validity
    let (subject_tag, subject_contents) = reader.tlv()?;
    if subject_tag != 0x30 {
        return Err("invalid X.509 certificate".to_string());
    }
    parse_name(subject_contents, &mut subject)?;
    let _ = reader.tlv()?; // subjectPublicKeyInfo
    let mut extensions = None;
    while !reader.finished() {
        let (context_tag, context) = reader.tlv()?;
        if context_tag == 0xa3 {
            extensions = Some(context.to_vec());
        }
    }
    let mut ca = false;
    let mut key_usage = Vec::new();
    if let Some(extensions) = extensions {
        if let Some(contents) = extension_contents(&extensions, "2.5.29.19")? {
            ca = parse_basic_constraints(&contents)?;
        }
        if let Some(contents) = extension_contents(&extensions, "2.5.29.37")? {
            key_usage = parse_eku(&contents)?;
        }
    }
    Ok(WindowsCertificate {
        ca,
        key_usage,
        fingerprint,
        subject,
    })
}

pub fn resolve_certificate_file(value: Option<&str>) -> Result<ResolvedCertificateFile> {
    let candidate = value.map(str::trim).unwrap_or("");
    if candidate.is_empty() {
        return Err(
            "DSH_DESKTOP_WINDOWS_CER_FILE must identify the public X.509 leaf certificate file"
                .to_string(),
        );
    }
    let resolved = (|| -> Result<(PathBuf, WindowsCertificate)> {
        let path = fs::canonicalize(candidate).map_err(|_| "missing".to_string())?;
        let bytes = fs::read(&path).map_err(|_| "missing".to_string())?;
        let certificate = parse_x509_certificate(&bytes)?;
        Ok((path, certificate))
    })();
    let Ok((path, certificate)) = resolved else {
        return Err(format!(
            "Windows code-signing certificate file is missing or invalid: {candidate}"
        ));
    };
    if certificate.ca
        || !certificate
            .key_usage
            .iter()
            .any(|usage| usage == CODE_SIGNING_EKU)
    {
        return Err(format!(
            "Windows code-signing certificate file must contain a non-CA Code Signing certificate: {}",
            path.display()
        ));
    }
    Ok(ResolvedCertificateFile { path, certificate })
}

/// Pin updater verification to the release certificate's organization,
/// country, and common name.
pub fn resolve_windows_update_publisher(certificate_file: Option<&str>) -> Result<String> {
    let resolved = resolve_certificate_file(certificate_file)?;
    let mut parts = Vec::new();
    for key in ["CN", "O", "C"] {
        let Some(value) = resolved.certificate.subject.get(key) else {
            return Err(format!(
                "Windows update publisher requires one nonempty {key} certificate attribute"
            ));
        };
        if value.trim().is_empty() {
            return Err(format!(
                "Windows update publisher requires one nonempty {key} certificate attribute"
            ));
        }
        let escaped = value
            .chars()
            .map(|character| {
                if matches!(character, '\\' | '"' | ',' | ';' | '+') || character <= ' ' {
                    format!("\\{:02x}", character as u32)
                } else {
                    character.to_string()
                }
            })
            .collect::<String>();
        parts.push(format!("{key}={escaped}"));
    }
    Ok(parts.join(","))
}

pub fn resolve_sign_tool(value: Option<&str>) -> Result<PathBuf> {
    let candidate = value.map(str::trim).unwrap_or("");
    if candidate.is_empty() {
        return Err(
            "DSH_DESKTOP_WINDOWS_SIGNTOOL must identify the SafeNet-compatible SignTool executable"
                .to_string(),
        );
    }
    let valid = fs::canonicalize(candidate)
        .ok()
        .filter(|path| path.is_file() && path.to_string_lossy().to_lowercase().ends_with(".exe"));
    valid.ok_or_else(|| {
        format!("DSH_DESKTOP_WINDOWS_SIGNTOOL is missing or is not an executable file: {candidate}")
    })
}

pub fn redacted_signing_output(value: impl AsRef<[u8]>, secrets: &[String]) -> String {
    let mut output = String::from_utf8_lossy(value.as_ref()).into_owned();
    for secret in secrets {
        if !secret.is_empty() {
            output = output.replace(secret, "<redacted>");
        }
    }
    output
}

/// Replace a SignTool failure with a diagnostic that cannot retain its command line.
pub fn create_redacted_windows_signing_error(
    code: Option<&str>,
    stderr: impl AsRef<[u8]>,
    path: &str,
    secrets: &[String],
) -> String {
    let code = code.map_or(String::new(), |code| format!(" (exit {code})"));
    let stderr = redacted_signing_output(stderr, secrets).trim().to_string();
    format!(
        "Windows release signing failed for {path}{code}{}. Signing stopped. After replacing the UKey, check the certificate, container, SafeNet provider and user PIN. This error does not establish device lock status or whether PIN retries were consumed; inspect the retained interlock before operator recovery.",
        if stderr.is_empty() {
            String::new()
        } else {
            format!(": {stderr}")
        }
    )
}

pub struct WindowsSigningInput {
    pub certificate_file: String,
    pub sign_tool: String,
    pub path: String,
    pub is_nest: bool,
    pub token_pin: String,
    pub key_container: String,
}

/// Build the minimal CMD environment for one Electron artifact.
pub fn build_windows_signing_environment(
    environment: &Environment,
    input: &WindowsSigningInput,
) -> Environment {
    let mut output = scrub_windows_signing_environment(environment);
    output.insert(
        "DSH_DESKTOP_WINDOWS_SIGNTOOL".to_string(),
        input.sign_tool.clone(),
    );
    output.insert(
        "DSH_DESKTOP_WINDOWS_CER_FILE".to_string(),
        input.certificate_file.clone(),
    );
    output.insert(
        "DSH_DESKTOP_WINDOWS_TOKEN_PIN".to_string(),
        input.token_pin.clone(),
    );
    output.insert(
        "DSH_DESKTOP_WINDOWS_KEY_CONTAINER".to_string(),
        input.key_container.clone(),
    );
    output.insert(
        "DSH_DESKTOP_WINDOWS_SIGN_TARGET".to_string(),
        input.path.clone(),
    );
    output.insert(
        "DSH_DESKTOP_WINDOWS_SIGN_APPEND".to_string(),
        if input.is_nest { "1" } else { "" }.to_string(),
    );
    output
}

/// Locate an Authenticode certificate-table entry whose declared bytes are outside the file.
pub fn find_dangling_authenticode_directory(header: &[u8], file_size: u64) -> Option<u64> {
    if header.len() < 64 || &header[0..2] != b"MZ" {
        return None;
    }
    let read_u16 = |offset: usize| -> Option<u16> {
        Some(u16::from_le_bytes([
            *header.get(offset)?,
            *header.get(offset + 1)?,
        ]))
    };
    let read_u32 = |offset: usize| -> Option<u32> {
        Some(u32::from_le_bytes([
            *header.get(offset)?,
            *header.get(offset + 1)?,
            *header.get(offset + 2)?,
            *header.get(offset + 3)?,
        ]))
    };
    let pe_offset = read_u32(60)? as usize;
    let optional_header_offset = pe_offset.checked_add(24)?;
    if optional_header_offset + 2 > header.len()
        || header.get(pe_offset..pe_offset + 4) != Some(b"PE\0\0")
    {
        return None;
    }
    let magic = read_u16(optional_header_offset)?;
    let data_directory_offset = match magic {
        PE32_MAGIC => optional_header_offset + 96,
        PE32_PLUS_MAGIC => optional_header_offset + 112,
        _ => return None,
    };
    let certificate_directory_offset = data_directory_offset + 4 * 8;
    if certificate_directory_offset + 8 > header.len() {
        return None;
    }
    let certificate_offset = u64::from(read_u32(certificate_directory_offset)?);
    let certificate_size = u64::from(read_u32(certificate_directory_offset + 4)?);
    if certificate_offset == 0 && certificate_size == 0 {
        return None;
    }
    if certificate_offset > 0
        && certificate_size > 0
        && certificate_offset.saturating_add(certificate_size) <= file_size
    {
        None
    } else {
        Some(certificate_directory_offset as u64)
    }
}

/// Clear a certificate-table entry that points beyond the end of a generated executable.
pub async fn repair_dangling_authenticode_directory(path: impl AsRef<Path>) -> Result<bool> {
    let path = path.as_ref();
    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .map_err(|error| format!("Windows signing: cannot open executable: {error}"))?;
    let size = file
        .metadata()
        .map_err(|error| format!("Windows signing: cannot inspect executable: {error}"))?
        .len();
    let mut header = vec![0; usize::try_from(size.min(PE_HEADER_READ_SIZE as u64)).unwrap_or(0)];
    file.read_exact(&mut header)
        .map_err(|error| format!("Windows signing: cannot read executable header: {error}"))?;
    let Some(offset) = find_dangling_authenticode_directory(&header, size) else {
        return Ok(false);
    };
    file.seek(SeekFrom::Start(offset))
        .and_then(|_| file.write_all(&[0; 8]))
        .map_err(|error| {
            format!("Windows signing: cannot clear executable certificate directory: {error}")
        })?;
    Ok(true)
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WindowsRuntimeSignature {
    pub status: String,
    pub timestamped: bool,
    pub thumbprint: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WindowsSigningCommandError {
    pub message: String,
    pub code: Option<i32>,
    pub signal: Option<String>,
    pub killed: bool,
}

impl WindowsSigningCommandError {
    pub fn message(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            code: None,
            signal: None,
            killed: false,
        }
    }
}

fn sha256_file(path: &Path) -> std::result::Result<String, WindowsSigningCommandError> {
    let metadata = fs::symlink_metadata(path).map_err(|error| {
        WindowsSigningCommandError::message(format!(
            "Windows timestamp: expected a regular file: {error}"
        ))
    })?;
    if !metadata.file_type().is_file() || metadata.file_type().is_symlink() {
        return Err(WindowsSigningCommandError::message(
            "Windows timestamp: expected a regular file",
        ));
    }
    let bytes = fs::read(path).map_err(|error| {
        WindowsSigningCommandError::message(format!(
            "Windows timestamp: expected a regular file: {error}"
        ))
    })?;
    Ok(hex::encode(Sha256::digest(bytes)))
}

fn make_temp_directory(
    parent: &Path,
    prefix: &str,
) -> std::result::Result<PathBuf, WindowsSigningCommandError> {
    fs::create_dir_all(parent).map_err(|error| {
        WindowsSigningCommandError::message(format!(
            "Windows timestamp: cannot create temporary parent: {error}"
        ))
    })?;
    for index in 0..100 {
        let path = parent.join(format!("{prefix}{}-{}", std::process::id(), index));
        match fs::create_dir(&path) {
            Ok(()) => return Ok(path),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => {
                return Err(WindowsSigningCommandError::message(format!(
                    "Windows timestamp: cannot create temporary directory: {error}"
                )));
            }
        }
    }
    Err(WindowsSigningCommandError::message(
        "Windows timestamp: cannot create temporary directory",
    ))
}

fn copy_file_checked(
    source: &Path,
    destination: &Path,
) -> std::result::Result<(), WindowsSigningCommandError> {
    fs::copy(source, destination).map(|_| ()).map_err(|error| {
        WindowsSigningCommandError::message(format!("Windows timestamp: copy failed: {error}"))
    })
}

fn copy_tree_new(
    source: &Path,
    destination: &Path,
) -> std::result::Result<(), WindowsSigningCommandError> {
    if destination.exists() {
        return Err(WindowsSigningCommandError::message(
            "Windows timestamp: evidence destination exists",
        ));
    }
    fs::create_dir(destination).map_err(|error| {
        WindowsSigningCommandError::message(format!(
            "Windows timestamp: evidence copy failed: {error}"
        ))
    })?;
    for entry in fs::read_dir(source).map_err(|error| {
        WindowsSigningCommandError::message(format!(
            "Windows timestamp: evidence copy failed: {error}"
        ))
    })? {
        let entry = entry.map_err(|error| {
            WindowsSigningCommandError::message(format!(
                "Windows timestamp: evidence copy failed: {error}"
            ))
        })?;
        let target = destination.join(entry.file_name());
        let file_type = entry.file_type().map_err(|error| {
            WindowsSigningCommandError::message(format!(
                "Windows timestamp: evidence copy failed: {error}"
            ))
        })?;
        if file_type.is_dir() {
            copy_tree_new(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), target).map_err(|error| {
                WindowsSigningCommandError::message(format!(
                    "Windows timestamp: evidence copy failed: {error}"
                ))
            })?;
        }
    }
    Ok(())
}

/// Operations supplied by the Windows runtime-signature and packaging-run lanes.
/// Implementations must preserve the oracle's credential-free subprocess
/// environments, SignTool timeouts, event ordering, and hardware interlock.
pub trait WindowsSignatureCompletionOperations: Send + Sync {
    fn sign(&self, path: &Path) -> std::result::Result<(), WindowsSigningCommandError>;
    fn normalize(&self, path: &Path) -> std::result::Result<(), WindowsSigningCommandError>;
    fn timestamp(&self, path: &Path) -> std::result::Result<(), WindowsSigningCommandError>;
    fn inspect(
        &self,
        path: &Path,
    ) -> std::result::Result<WindowsRuntimeSignature, WindowsSigningCommandError>;
    fn record(&self, event: Value);
    fn wait(&self, milliseconds: u64) {
        std::thread::sleep(std::time::Duration::from_millis(milliseconds));
    }
}

/// Sign once, timestamp fresh copies at most three times, then atomically
/// replace the unchanged input. This is the Rust port of `windows-timestamp.mjs`.
pub fn complete_windows_signature(
    path: impl AsRef<Path>,
    thumbprint: &str,
    evidence_directory: impl AsRef<Path>,
    operations: &dyn WindowsSignatureCompletionOperations,
) -> Result<()> {
    let path = path.as_ref();
    let evidence_directory = evidence_directory.as_ref();
    let original = sha256_file(path).map_err(|error| error.message)?;
    let staging =
        make_temp_directory(&std::env::temp_dir(), "dsh-sign-").map_err(|error| error.message)?;
    let extension = path
        .extension()
        .map(|value| format!(".{}", value.to_string_lossy()))
        .unwrap_or_default();
    let mut publication: Option<PathBuf> = None;
    let mut completed = false;
    let mut retained = false;
    let outcome: std::result::Result<(), WindowsSigningCommandError> = (|| {
        let raw = staging.join(format!("raw{extension}"));
        let normalized = staging.join(format!("normalized{extension}"));
        // SignTool does not consistently support extended-length Windows paths.
        if normalized.to_string_lossy().chars().count() >= 260 {
            return Err(WindowsSigningCommandError::message(
                "Windows timestamp: temporary SignTool path exceeds MAX_PATH",
            ));
        }
        copy_file_checked(path, &raw)?;
        if sha256_file(&raw)? != original {
            return Err(WindowsSigningCommandError::message(
                "Windows timestamp: input changed during staging",
            ));
        }
        operations.record(json!({ "type": "signature-staging", "path": path, "stagedPath": raw }));
        operations.sign(&raw)?;
        let frozen = sha256_file(&raw)?;
        copy_file_checked(&raw, &normalized)?;
        operations.normalize(&normalized)?;
        let baseline = sha256_file(&normalized)?;
        for attempt in 1..=3u32 {
            if sha256_file(&raw)? != frozen {
                return Err(WindowsSigningCommandError::message(
                    "Windows timestamp: signed input changed",
                ));
            }
            let candidate = staging.join(format!("attempt-{attempt}{extension}"));
            copy_file_checked(&raw, &candidate)?;
            if sha256_file(&candidate)? != frozen {
                return Err(WindowsSigningCommandError::message(
                    "Windows timestamp: copy changed",
                ));
            }
            operations
                .record(json!({ "type": "timestamp-start", "path": path, "attempt": attempt }));
            if let Err(error) = operations.timestamp(&candidate) {
                operations.record(json!({
                    "type": "timestamp-failure",
                    "path": path,
                    "attempt": attempt,
                    "code": error.code,
                }));
                if sha256_file(&raw)? != frozen {
                    return Err(WindowsSigningCommandError::message(
                        "Windows timestamp: signed input changed after failure",
                    ));
                }
                if attempt == 3
                    || !matches!(error.code, Some(1) | Some(2))
                    || error.signal.is_some()
                    || error.killed
                {
                    return Err(error);
                }
                operations.wait(u64::from(attempt) * 1000);
                continue;
            }
            let signature = operations.inspect(&candidate)?;
            if signature.status != "Valid"
                || !signature.timestamped
                || signature.thumbprint.as_deref().map(str::to_uppercase)
                    != Some(thumbprint.to_uppercase())
            {
                return Err(WindowsSigningCommandError::message(
                    "Windows timestamp: completed signature verification failed",
                ));
            }
            copy_file_checked(&candidate, &normalized)?;
            operations.normalize(&normalized)?;
            if sha256_file(&normalized)? != baseline {
                return Err(WindowsSigningCommandError::message(
                    "Windows timestamp: signing content changed",
                ));
            }
            if sha256_file(&raw)? != frozen || sha256_file(path)? != original {
                return Err(WindowsSigningCommandError::message(
                    "Windows timestamp: input changed before publication",
                ));
            }
            let expected = sha256_file(&candidate)?;
            let publication_directory = make_temp_directory(
                path.parent().unwrap_or_else(|| Path::new(".")),
                ".complete-signature-",
            )?;
            publication = Some(publication_directory.clone());
            let ready = publication_directory.join(format!("ready{extension}"));
            copy_file_checked(&candidate, &ready)?;
            if sha256_file(&ready)? != expected || sha256_file(path)? != original {
                return Err(WindowsSigningCommandError::message(
                    "Windows timestamp: input changed before publication",
                ));
            }
            fs::rename(&ready, path).map_err(|error| {
                WindowsSigningCommandError::message(format!(
                    "Windows timestamp: publication rename failed: {error}"
                ))
            })?;
            if sha256_file(path)? != expected {
                return Err(WindowsSigningCommandError::message(
                    "Windows timestamp: committed bytes changed",
                ));
            }
            operations
                .record(json!({ "type": "timestamp-success", "path": path, "attempt": attempt }));
            completed = true;
            return Ok(());
        }
        Ok(())
    })();

    let final_result = match outcome {
        Ok(()) => Ok(()),
        Err(error) => {
            let evidence_result = (|| -> std::result::Result<(), WindowsSigningCommandError> {
                let evidence = make_temp_directory(evidence_directory, "signature-failure-")?;
                copy_tree_new(&staging, &evidence.join("files"))?;
                operations.record(json!({
                    "type": "signature-failure-evidence",
                    "path": path,
                    "directory": evidence,
                }));
                retained = true;
                Ok(())
            })();
            match evidence_result {
                Ok(()) => Err(error.message),
                Err(evidence_error) => Err(format!(
                    "Windows signature failed and its evidence could not be retained: {}; {}",
                    error.message, evidence_error.message
                )),
            }
        }
    };
    if let Some(directory) = publication {
        let _ = fs::remove_dir_all(directory);
    }
    // Failure staging remains available if evidence publication or its audit record fails.
    if completed || retained {
        let _ = fs::remove_dir_all(&staging);
    }
    final_result
}

/// Remove unsigned signature attributes on a private copy using SignTool. A
/// warning exit of 2 is accepted only when every byte is unchanged.
pub fn normalize_windows_signature(
    path: impl AsRef<Path>,
    sign_tool: impl AsRef<Path>,
    environment: &Environment,
) -> std::result::Result<(), WindowsSigningCommandError> {
    let path = path.as_ref();
    let before = sha256_file(path)?;
    let output = std::process::Command::new(sign_tool.as_ref())
        .args(["remove", "/u"])
        .arg(path)
        .env_clear()
        .envs(environment)
        .output()
        .map_err(|error| {
            WindowsSigningCommandError::message(format!(
                "Windows timestamp: SignTool remove failed to start: {error}"
            ))
        })?;
    if output.status.success() {
        return Ok(());
    }
    let code = output.status.code();
    if code == Some(2) && sha256_file(path)? == before {
        return Ok(());
    }
    Err(WindowsSigningCommandError {
        message: format!(
            "Windows timestamp: SignTool remove failed: {}",
            String::from_utf8_lossy(&output.stderr)
        ),
        code,
        signal: None,
        killed: false,
    })
}

/// Runtime hooks for the hardware-signing pipeline. The oracle's implementation
/// composes Windows-only SignTool, PowerShell signature inspection, timestamping,
/// packaging-run evidence, and a hardware interlock. Keeping these as a narrow
/// trait lets non-Windows tests reproduce the exact fail-closed queue semantics
/// without pretending that GPUI owns PowerShell or SafeNet integration.
pub trait WindowsSigningHooks: Send + Sync {
    fn preserve_signature(&self, path: &Path) -> Result<bool> {
        let _ = path;
        Ok(false)
    }
    /// Sign `path` through the hardware token and verify its primary signature.
    fn hardware_sign(&self, path: &Path, environment: &Environment) -> Result<()>;
    /// Complete normalization, timestamping, verification, and evidence retention.
    fn complete_signature(&self, path: &Path, thumbprint: &str, run_directory: &Path)
    -> Result<()>;
    fn fail_packaging_run(&self, run_directory: &Path, reason: &str) {
        let _ = (run_directory, reason);
    }
}

pub struct WindowsTokenSigner {
    certificate_file: PathBuf,
    certificate: WindowsCertificate,
    sign_tool: PathBuf,
    identity: WindowsTokenIdentity,
    command_interpreter: PathBuf,
    run_directory: Option<PathBuf>,
    hooks: Arc<dyn WindowsSigningHooks>,
    queue: Arc<Mutex<()>>,
    failure: Arc<Mutex<Option<String>>>,
}

pub struct WindowsTokenSignerOptions {
    pub certificate_file: Option<String>,
    pub sign_tool: Option<String>,
    pub token_pin: Option<String>,
    pub key_container: Option<String>,
    pub command_interpreter: Option<PathBuf>,
    pub run_directory: Option<PathBuf>,
    pub hooks: Arc<dyn WindowsSigningHooks>,
}

impl WindowsTokenSigner {
    pub fn new(options: WindowsTokenSignerOptions) -> Result<Self> {
        let certificate = resolve_certificate_file(options.certificate_file.as_deref())?;
        let sign_tool = resolve_sign_tool(options.sign_tool.as_deref())?;
        let mut input = Environment::new();
        if let Some(value) = options.key_container {
            input.insert("keyContainer".to_string(), value);
        }
        if let Some(value) = options.token_pin {
            input.insert("tokenPin".to_string(), value);
        }
        let identity = resolve_token_identity(&input)?;
        let command_interpreter = options.command_interpreter.unwrap_or_else(|| {
            std::env::var_os("ComSpec")
                .map(PathBuf::from)
                .unwrap_or_else(|| {
                    PathBuf::from(
                        std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into()),
                    )
                    .join("System32")
                    .join("cmd.exe")
                })
        });
        Ok(Self {
            certificate_file: certificate.path,
            certificate: certificate.certificate,
            sign_tool,
            identity,
            command_interpreter,
            run_directory: options.run_directory,
            hooks: options.hooks,
            queue: Arc::new(Mutex::new(())),
            failure: Arc::new(Mutex::new(None)),
        })
    }

    /// Serialize SafeNet signing and stop all queued tasks after the first failure.
    pub async fn sign(&self, path: impl AsRef<Path>, hash: &str, is_nest: bool) -> Result<()> {
        let _serialization = self
            .queue
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if let Some(failure) = self
            .failure
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone()
        {
            return Err(failure);
        }
        let result = self.sign_once(path.as_ref(), hash, is_nest).await;
        if let Err(error) = &result {
            *self
                .failure
                .lock()
                .unwrap_or_else(|poison| poison.into_inner()) = Some(error.clone());
        }
        result
    }

    async fn sign_once(&self, path: &Path, hash: &str, is_nest: bool) -> Result<()> {
        if hash != "sha256" {
            return Err(format!(
                "Windows release signing requires SHA-256, received {hash}"
            ));
        }
        if is_nest {
            return Err("Windows release signing does not support appended signatures".to_string());
        }
        if self.hooks.preserve_signature(path)? {
            return Ok(());
        }
        let Some(run_directory) = self.run_directory.clone() else {
            return Err("Windows hardware signing requires a supervised packaging run".to_string());
        };
        let thumbprint = self.certificate.fingerprint.replace(':', "");
        let result = self
            .hooks
            .complete_signature(path, &thumbprint, &run_directory);
        if result.is_err() {
            self.hooks
                .fail_packaging_run(&run_directory, "signature-completion-failed");
        }
        result
    }

    pub fn signing_environment(&self, parent: &Environment, path: &Path) -> Environment {
        build_windows_signing_environment(
            parent,
            &WindowsSigningInput {
                certificate_file: self.certificate_file.to_string_lossy().into_owned(),
                sign_tool: self.sign_tool.to_string_lossy().into_owned(),
                path: path.to_string_lossy().into_owned(),
                is_nest: false,
                token_pin: self.identity.token_pin.clone(),
                key_container: self.identity.key_container.clone(),
            },
        )
    }

    pub fn command_interpreter(&self) -> &Path {
        &self.command_interpreter
    }
}

/// Marker documenting electron-builder's NSIS bootstrap patch seam. In Rust the
/// VM manager is not a mutable JavaScript prototype; integrators must call this
/// signer before any NSIS bootstrap executable whose environment carries
/// `__COMPAT_LAYER=RunAsInvoker`.
pub fn should_sign_windows_nsis_bootstrap(file: &str, compat_layer: Option<&str>) -> bool {
    file.to_lowercase().ends_with(".exe") && compat_layer == Some("RunAsInvoker")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrubs_sensitive_and_windows_signing_environment() {
        let env = Environment::from([
            ("SystemRoot".into(), "C:\\Windows".into()),
            ("DEEPSEEK_API_KEY".into(), "secret".into()),
            ("BUILD_PASSWORD".into(), "secret".into()),
            ("DSH_DESKTOP_WINDOWS_TOKEN_PIN".into(), "secret".into()),
        ]);
        assert_eq!(
            scrub_windows_signing_environment(&env),
            Environment::from([("SystemRoot".into(), "C:\\Windows".into()),])
        );
    }

    #[test]
    fn signing_environment_contains_only_validated_fields() {
        let output = build_windows_signing_environment(
            &Environment::from([
                ("SystemRoot".into(), "C:\\Windows".into()),
                ("DEEPSEEK_API_KEY".into(), "secret".into()),
            ]),
            &WindowsSigningInput {
                certificate_file: "C:\\release\\server.cer".into(),
                sign_tool: "C:\\tools\\signtool.exe".into(),
                path: "C:\\release\\DeepSeek Harness.exe".into(),
                is_nest: false,
                token_pin: "token-secret!".into(),
                key_container: "te-container".into(),
            },
        );
        assert_eq!(output.len(), 7);
        assert_eq!(output["DSH_DESKTOP_WINDOWS_SIGN_APPEND"], "");
        assert!(!output.contains_key("DEEPSEEK_API_KEY"));
    }

    #[test]
    fn redacts_pin_from_signing_failure() {
        let error = create_redacted_windows_signing_error(
            Some("1"),
            "bad pin token-secret!",
            "app.exe",
            &["token-secret!".to_string()],
        );
        assert!(error.contains("<redacted>"));
        assert!(!error.contains("token-secret"));
    }

    #[test]
    fn detects_dangling_certificate_table() {
        let mut header = vec![0u8; 512];
        header[0..2].copy_from_slice(b"MZ");
        header[60..64].copy_from_slice(&128u32.to_le_bytes());
        header[128..132].copy_from_slice(b"PE\0\0");
        header[152..154].copy_from_slice(&PE32_MAGIC.to_le_bytes());
        let directory = 152 + 96 + 32;
        header[directory..directory + 4].copy_from_slice(&500u32.to_le_bytes());
        header[directory + 4..directory + 8].copy_from_slice(&20u32.to_le_bytes());
        assert_eq!(
            find_dangling_authenticode_directory(&header, 512),
            Some(directory as u64)
        );
        header[directory..directory + 4].copy_from_slice(&100u32.to_le_bytes());
        assert_eq!(find_dangling_authenticode_directory(&header, 512), None);
    }
}
