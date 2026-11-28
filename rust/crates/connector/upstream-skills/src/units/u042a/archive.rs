//! Commit-archive reading, verification, and download behavior.
//!
//! Port of `packages/connector/upstream-skills/src/archive.ts`. The tar reader
//! is native Rust and implements the strict entry semantics the TypeScript
//! implementation obtains from `node-tar`.

use super::{UpstreamSkillSelection, UpstreamSkillSet};
use dsh_prelude::futures::StreamExt;
use dsh_skill_skill::units::u031c::AbortSignal;
use flate2::read::GzDecoder;
use sha2::{Digest, Sha256};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

/// Entry types read as regular files by node-tar.
const FILE_TYPES: &[TarEntryType] = &[
    TarEntryType::File,
    TarEntryType::OldFile,
    TarEntryType::ContiguousFile,
];

/// Whether a slash-separated path relative to the repository root is one of
/// the selection's kept files.
pub fn is_kept(selection: &UpstreamSkillSelection, path: &str) -> bool {
    path == selection.license
        || (path.starts_with(&format!("{}/", selection.directory))
            && !selection.exclude.iter().any(|x| x == path))
}

/// Validate one slash-separated repository-relative archive path before extraction.
///
/// `read_archive` performs this validation for archive entries. This function
/// remains public for callers that write independently obtained repository
/// paths through [`write_files`].
pub fn validate_archive_path(path: &str) -> Result<PathBuf, String> {
    if path.is_empty() {
        return Err("the archive holds an empty path".into());
    }
    let mut out = PathBuf::new();
    for segment in path.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." || segment.contains('\\') {
            return Err(format!("the archive holds the unsafe path {path}"));
        }
        out.push(segment);
    }
    if Path::new(path)
        .components()
        .any(|c| !matches!(c, Component::Normal(_)))
    {
        return Err(format!("the archive holds the unsafe path {path}"));
    }
    Ok(out)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TarEntryType {
    File,
    OldFile,
    Link,
    SymbolicLink,
    CharacterDevice,
    BlockDevice,
    Directory,
    Fifo,
    ContiguousFile,
    GnuLongName,
    GnuLongLink,
    PaxHeader,
    PaxGlobalHeader,
    Unknown(u8),
}

impl TarEntryType {
    fn from_flag(flag: u8) -> Self {
        match flag {
            b'0' => Self::File,
            0 => Self::OldFile,
            b'1' => Self::Link,
            b'2' => Self::SymbolicLink,
            b'3' => Self::CharacterDevice,
            b'4' => Self::BlockDevice,
            b'5' => Self::Directory,
            b'6' => Self::Fifo,
            b'7' => Self::ContiguousFile,
            b'L' => Self::GnuLongName,
            b'K' => Self::GnuLongLink,
            b'x' => Self::PaxHeader,
            b'g' => Self::PaxGlobalHeader,
            other => Self::Unknown(other),
        }
    }

    fn name(self) -> String {
        match self {
            Self::File => "File".to_string(),
            Self::OldFile => "OldFile".to_string(),
            Self::Link => "Link".to_string(),
            Self::SymbolicLink => "SymbolicLink".to_string(),
            Self::CharacterDevice => "CharacterDevice".to_string(),
            Self::BlockDevice => "BlockDevice".to_string(),
            Self::Directory => "Directory".to_string(),
            Self::Fifo => "FIFO".to_string(),
            Self::ContiguousFile => "ContiguousFile".to_string(),
            Self::GnuLongName => "GNULongName".to_string(),
            Self::GnuLongLink => "GNULongLink".to_string(),
            Self::PaxHeader => "PaxHeader".to_string(),
            Self::PaxGlobalHeader => "PaxGlobalHeader".to_string(),
            Self::Unknown(flag) => format!("Unknown({flag})"),
        }
    }
}

#[derive(Debug)]
struct TarHeader {
    path: String,
    linkpath: Option<String>,
    size: u64,
    entry_type: TarEntryType,
}

fn malformed(reason: impl Into<String>) -> String {
    format!("the archive is malformed: {}", reason.into())
}

fn read_exact_or_malformed(
    reader: &mut impl Read,
    buffer: &mut [u8],
    what: &str,
) -> Result<(), String> {
    reader
        .read_exact(buffer)
        .map_err(|error| malformed(format!("truncated {what}: {error}")))
}

fn parse_octal(field: &[u8], name: &str) -> Result<u64, String> {
    // POSIX octal fields are NUL/space terminated. GNU base-256 sizes set the
    // high bit; support the positive base-256 shape as node-tar does.
    if field.first().is_some_and(|first| first & 0x80 != 0) {
        let mut value = (field[0] & 0x7f) as u64;
        for byte in &field[1..] {
            value = value
                .checked_mul(256)
                .and_then(|current| current.checked_add(u64::from(*byte)))
                .ok_or_else(|| malformed(format!("{name} overflows")))?;
        }
        return Ok(value);
    }
    let mut value = 0_u64;
    let mut seen = false;
    for byte in field {
        match byte {
            b'0'..=b'7' => {
                seen = true;
                value = value
                    .checked_mul(8)
                    .and_then(|current| current.checked_add(u64::from(byte - b'0')))
                    .ok_or_else(|| malformed(format!("{name} overflows")))?;
            }
            0 | b' ' if !seen => continue,
            0 | b' ' => break,
            _ => return Err(malformed(format!("invalid octal {name}"))),
        }
    }
    if !seen {
        return Err(malformed(format!("empty octal {name}")));
    }
    Ok(value)
}

fn nul_terminated(field: &[u8]) -> &[u8] {
    let end = field
        .iter()
        .position(|byte| *byte == 0)
        .unwrap_or(field.len());
    &field[..end]
}

fn utf8_field(field: &[u8], name: &str) -> Result<String, String> {
    String::from_utf8(nul_terminated(field).to_vec())
        .map_err(|error| malformed(format!("{name} is not UTF-8: {error}")))
}

fn parse_header(block: &[u8; 512]) -> Result<Option<TarHeader>, String> {
    if block.iter().all(|byte| *byte == 0) {
        return Ok(None);
    }
    let stored_checksum = parse_octal(&block[148..156], "checksum")?;
    let mut checksum = 0_u64;
    for (index, byte) in block.iter().enumerate() {
        checksum += u64::from(if (148..156).contains(&index) {
            b' '
        } else {
            *byte
        });
    }
    if checksum != stored_checksum {
        return Err(malformed("bad header checksum"));
    }

    let mut path = utf8_field(&block[0..100], "path")?;
    let prefix = utf8_field(&block[345..500], "path prefix")?;
    if !prefix.is_empty() {
        path = format!("{prefix}/{path}");
    }
    let linkpath = utf8_field(&block[157..257], "linkpath")?;
    Ok(Some(TarHeader {
        path,
        linkpath: (!linkpath.is_empty()).then_some(linkpath),
        size: parse_octal(&block[124..136], "size")?,
        entry_type: TarEntryType::from_flag(block[156]),
    }))
}

fn read_entry_data(reader: &mut impl Read, size: u64) -> Result<Vec<u8>, String> {
    let size_usize = usize::try_from(size).map_err(|_| malformed("entry size overflows usize"))?;
    let mut data = vec![0_u8; size_usize];
    read_exact_or_malformed(reader, &mut data, "entry data")?;
    discard_entry_padding(reader, size_usize)?;
    Ok(data)
}

fn discard_entry_padding(reader: &mut impl Read, size_usize: usize) -> Result<(), String> {
    let padding = (512 - (size_usize % 512)) % 512;
    if padding != 0 {
        let mut padding_bytes = vec![0_u8; padding];
        read_exact_or_malformed(reader, &mut padding_bytes, "entry padding")?;
    }
    Ok(())
}

fn discard_entry_data(reader: &mut impl Read, size: u64) -> Result<(), String> {
    let mut remaining = size;
    let mut chunk = [0_u8; 8192];
    while remaining != 0 {
        let count = usize::try_from(remaining.min(chunk.len() as u64))
            .map_err(|_| malformed("entry size overflows usize"))?;
        read_exact_or_malformed(reader, &mut chunk[..count], "entry data")?;
        remaining -= count as u64;
    }
    let size_usize = usize::try_from(size).map_err(|_| malformed("entry size overflows usize"))?;
    discard_entry_padding(reader, size_usize)
}

fn parse_pax_records(data: &[u8]) -> BTreeMap<String, String> {
    let mut records = BTreeMap::new();
    let mut offset = 0_usize;
    while offset < data.len() {
        let space = data[offset..]
            .iter()
            .position(|byte| *byte == b' ')
            .map(|index| offset + index);
        let Some(space) = space else { break };
        let Ok(length) = std::str::from_utf8(&data[offset..space])
            .unwrap_or("")
            .parse::<usize>()
        else {
            break;
        };
        if length == 0 || offset + length > data.len() || data[offset + length - 1] != b'\n' {
            break;
        }
        let record = &data[space + 1..offset + length - 1];
        if let Some(eq) = record.iter().position(|byte| *byte == b'=') {
            if let (Ok(key), Ok(value)) = (
                std::str::from_utf8(&record[..eq]),
                std::str::from_utf8(&record[eq + 1..]),
            ) {
                records.insert(key.to_string(), value.to_string());
            }
        }
        offset += length;
    }
    records
}

fn gnu_long_value(data: &[u8]) -> String {
    let end = data
        .iter()
        .position(|byte| *byte == 0)
        .unwrap_or(data.len());
    String::from_utf8_lossy(&data[..end]).into_owned()
}

/// Read the kept files of a gzipped commit archive whose entries all sit
/// under one top-level directory.
///
/// The returned map is keyed by slash-separated paths relative to the
/// repository root. Error strings intentionally match the TypeScript oracle
/// wherever the oracle specifies them.
pub fn read_archive(
    archive: impl Read,
    selection: &UpstreamSkillSelection,
    max_bytes: u64,
) -> Result<BTreeMap<String, Vec<u8>>, String> {
    let gz = GzDecoder::new(archive);
    read_tar_archive(gz, selection, max_bytes)
}

/// Read a tar byte stream after gzip decoding. Kept separate from
/// [`read_archive`] so tests can exercise malformed tar framing directly.
fn read_tar_archive(
    mut reader: impl Read,
    selection: &UpstreamSkillSelection,
    max_bytes: u64,
) -> Result<BTreeMap<String, Vec<u8>>, String> {
    let mut files = BTreeMap::new();
    let mut seen = BTreeSet::new();
    let mut root: Option<String> = None;
    let mut bytes = 0_u64;
    let mut long_name: Option<String> = None;
    let mut long_link: Option<String> = None;
    let mut pax_records = BTreeMap::new();
    let mut global_pax_records = BTreeMap::new();
    let mut saw_valid_entry = false;

    loop {
        let mut block = [0_u8; 512];
        match reader.read_exact(&mut block) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => {
                return Err(malformed(format!("truncated header: {error}")));
            }
            Err(error) => return Err(malformed(error.to_string())),
        }
        let Some(mut header) = parse_header(&block)? else {
            // A zero block ends the archive. Strict readers require the second
            // zero block only when it is present in complete tar streams; extra
            // zero padding remains harmless either way.
            break;
        };
        match header.entry_type {
            TarEntryType::GnuLongName => {
                let data = read_entry_data(&mut reader, header.size)?;
                long_name = Some(gnu_long_value(&data));
                continue;
            }
            TarEntryType::GnuLongLink => {
                let data = read_entry_data(&mut reader, header.size)?;
                long_link = Some(gnu_long_value(&data));
                continue;
            }
            TarEntryType::PaxHeader => {
                let data = read_entry_data(&mut reader, header.size)?;
                pax_records.extend(parse_pax_records(&data));
                continue;
            }
            TarEntryType::PaxGlobalHeader => {
                let data = read_entry_data(&mut reader, header.size)?;
                global_pax_records.extend(parse_pax_records(&data));
                continue;
            }
            _ => {}
        }

        if let Some(path) = long_name.take() {
            header.path = path;
        }
        if let Some(link) = long_link.take() {
            header.linkpath = Some(link);
        }
        if let Some(path) = pax_records
            .get("path")
            .or_else(|| global_pax_records.get("path"))
        {
            header.path = path.clone();
        }
        if let Some(link) = pax_records
            .get("linkpath")
            .or_else(|| global_pax_records.get("linkpath"))
        {
            header.linkpath = Some(link.clone());
        }
        if let Some(size) = pax_records
            .get("size")
            .or_else(|| global_pax_records.get("size"))
            .and_then(|size| size.parse::<u64>().ok())
        {
            header.size = size;
        }
        pax_records.clear();
        // node-tar treats old tar files whose paths end in `/` as directories,
        // and directories never have a body even when a producer writes the
        // host directory's stat size into the header.
        if header.entry_type == TarEntryType::File && header.path.ends_with('/') {
            header.entry_type = TarEntryType::Directory;
        }
        if header.entry_type == TarEntryType::Directory {
            header.size = 0;
        }
        let link = matches!(
            header.entry_type,
            TarEntryType::Link | TarEntryType::SymbolicLink
        );
        let extended = matches!(
            header.entry_type,
            TarEntryType::PaxHeader | TarEntryType::PaxGlobalHeader
        );
        if link && header.linkpath.is_none() {
            return Err("linkpath required".to_string());
        }
        if !link && !extended && header.linkpath.is_some() {
            return Err("linkpath forbidden".to_string());
        }
        if header.path.is_empty() {
            return Err("path is required".to_string());
        }
        saw_valid_entry = true;

        let original_path = header.path.clone();
        let trimmed = original_path.strip_suffix('/').unwrap_or(&original_path);
        let segments: Vec<&str> = trimmed.split('/').collect();
        if segments.iter().any(|segment| {
            segment.is_empty() || *segment == "." || *segment == ".." || segment.contains('\\')
        }) {
            return Err(format!("the archive holds the unsafe path {original_path}"));
        }
        let top = segments[0].to_string();
        let root_value = root.get_or_insert_with(|| top.clone());
        if top != *root_value {
            return Err(format!(
                "the archive holds {original_path} outside its top-level directory {root_value}"
            ));
        }
        let path = segments[1..].join("/");
        if segments.len() == 1
            || !is_kept(selection, &path)
            || header.entry_type == TarEntryType::Directory
        {
            discard_entry_data(&mut reader, header.size)?;
            continue;
        }
        if !FILE_TYPES.contains(&header.entry_type) {
            return Err(format!(
                "the archive holds {path} as a {}, not a regular file",
                header.entry_type.name()
            ));
        }
        if seen.contains(&path) {
            return Err(format!("the archive holds {path} twice"));
        }
        seen.insert(path.clone());
        bytes += header.size;
        if bytes > max_bytes {
            return Err(format!(
                "the kept files of the archive exceed {max_bytes} bytes"
            ));
        }
        let data = read_entry_data(&mut reader, header.size)?;
        files.insert(path, data);
    }

    if !saw_valid_entry {
        return Err("Unrecognized archive format".to_string());
    }
    if !files.contains_key(&selection.license) {
        return Err(format!("the archive holds no {}", selection.license));
    }
    Ok(files)
}

fn compare_utf16(left: &str, right: &str) -> Ordering {
    let mut left_units = left.encode_utf16();
    let mut right_units = right.encode_utf16();
    loop {
        match (left_units.next(), right_units.next()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(a), Some(b)) if a == b => {}
            (Some(a), Some(b)) => return a.cmp(&b),
        }
    }
}

/// Digest files by their sorted paths and their contents; the digest covers
/// the files, not archive bytes whose compression or framing may differ.
pub fn digest_files(files: &BTreeMap<String, Vec<u8>>) -> String {
    let mut ordered: Vec<(&String, &Vec<u8>)> = files.iter().collect();
    ordered.sort_by(|(left, _), (right, _)| compare_utf16(left, right));
    let mut hash = Sha256::new();
    for (path, content) in ordered {
        hash.update(format!("{path}\0{}\0", content.len()).as_bytes());
        hash.update(content);
    }
    hex::encode(hash.finalize())
}

/// Write files under a directory at their repository paths.
pub fn write_files(files: &BTreeMap<String, Vec<u8>>, into: &Path) -> std::io::Result<()> {
    for (path, content) in files {
        let relative = validate_archive_path(path)
            .map_err(|message| std::io::Error::new(std::io::ErrorKind::InvalidInput, message))?;
        let file = into.join(relative);
        if let Some(parent) = file.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(file, content)?;
    }
    Ok(())
}

/// The archive URL of a selection's commit under one download prefix.
pub fn archive_url(base: &str, selection: &UpstreamSkillSelection) -> String {
    format!(
        "{}/{}/tar.gz/{}",
        base.trim_end_matches('/'),
        selection.repository,
        selection.commit
    )
}

const ABORTED: &str = "the operation was aborted";

async fn abortable<T>(
    operation: impl std::future::Future<Output = Result<T, String>>,
    signal: &AbortSignal,
) -> Result<T, String> {
    if signal.aborted() {
        return Err(ABORTED.to_string());
    }
    tokio::select! {
        result = operation => result,
        _ = signal.wait() => Err(ABORTED.to_string()),
    }
}

/// Download an archive and read its kept files.
pub async fn fetch_archive(
    url: &str,
    selection: &UpstreamSkillSelection,
    max_bytes: u64,
    signal: &AbortSignal,
) -> Result<BTreeMap<String, Vec<u8>>, String> {
    fetch_archive_with_client(&reqwest::Client::new(), url, selection, max_bytes, signal).await
}

type ArchiveChunk = Result<Vec<u8>, String>;

/// Blocking `Read` endpoint of the bounded response channel. Archive parsing
/// runs on its own thread, so selected files are the only file bytes retained
/// in memory; unselected entries stream through the tar reader and are
/// dropped exactly as in the TypeScript pipeline.
struct ChannelReader {
    receiver: tokio::sync::mpsc::Receiver<ArchiveChunk>,
    current: Vec<u8>,
    position: usize,
}

impl ChannelReader {
    fn new(receiver: tokio::sync::mpsc::Receiver<ArchiveChunk>) -> Self {
        Self {
            receiver,
            current: Vec::new(),
            position: 0,
        }
    }
}

impl Read for ChannelReader {
    fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
        if output.is_empty() {
            return Ok(0);
        }
        loop {
            if self.position < self.current.len() {
                let count = (self.current.len() - self.position).min(output.len());
                output[..count]
                    .copy_from_slice(&self.current[self.position..self.position + count]);
                self.position += count;
                return Ok(count);
            }
            match self.receiver.blocking_recv() {
                Some(Ok(bytes)) => {
                    if bytes.is_empty() {
                        continue;
                    }
                    self.current = bytes;
                    self.position = 0;
                }
                Some(Err(error)) => {
                    return Err(io::Error::new(io::ErrorKind::Other, error));
                }
                None => return Ok(0),
            }
        }
    }
}

/// Client-injectable form of [`fetch_archive`]; integration tests and the
/// service share one client through this seam.
pub async fn fetch_archive_with_client(
    client: &reqwest::Client,
    url: &str,
    selection: &UpstreamSkillSelection,
    max_bytes: u64,
    signal: &AbortSignal,
) -> Result<BTreeMap<String, Vec<u8>>, String> {
    let operation = async {
        let response = client
            .get(url)
            .send()
            .await
            .map_err(|error| error.to_string())?;
        if !response.status().is_success() {
            return Err(format!(
                "{url} returned HTTP {}",
                response.status().as_u16()
            ));
        }
        let (sender, receiver) = tokio::sync::mpsc::channel::<ArchiveChunk>(8);
        let parse_selection = selection.clone();
        let parser = std::thread::spawn(move || {
            read_archive(ChannelReader::new(receiver), &parse_selection, max_bytes)
        });
        let mut body = response.bytes_stream();
        let mut network_error = None;
        let mut delivered_network_error = false;
        while let Some(chunk) = body.next().await {
            match chunk {
                Ok(bytes) => {
                    if sender.send(Ok(bytes.to_vec())).await.is_err() {
                        // The parser has already refused the archive; its
                        // first failure is the pipeline failure.
                        break;
                    }
                }
                Err(error) => {
                    let message = error.to_string();
                    delivered_network_error = sender.send(Err(message.clone())).await.is_ok();
                    network_error = Some(message);
                    break;
                }
            }
        }
        drop(sender);
        let parsed = parser
            .join()
            .map_err(|_| "the archive reader panicked".to_string())?;
        if delivered_network_error {
            return Err(network_error.expect("delivered network error"));
        }
        parsed
    };
    abortable(operation, signal).await
}

/// Failure of every download prefix. `cause` is the display form of the last
/// prefix's failure, mirroring the `cause` attached by the TypeScript oracle;
/// Rust callers that only need the oracle message can use [`download_skill_set`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadSkillSetFailure {
    pub message: String,
    pub cause: Option<String>,
}

impl std::fmt::Display for DownloadSkillSetFailure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for DownloadSkillSetFailure {}

/// Detailed form of [`download_skill_set`] preserving the final failure cause.
pub async fn download_skill_set_detailed(
    set: &UpstreamSkillSet,
    urls: &[String],
    timeout_ms: u64,
    signal: &AbortSignal,
    mut warn: impl FnMut(&str, &str),
) -> Result<BTreeMap<String, Vec<u8>>, DownloadSkillSetFailure> {
    let mut last_failure = None;
    for base in urls {
        let url = archive_url(base, &set.selection);
        let result = match tokio::time::timeout(
            Duration::from_millis(timeout_ms),
            fetch_archive(&url, &set.selection, set.bytes, signal),
        )
        .await
        {
            Ok(result) => result,
            Err(_) => Err("TimeoutError: The operation was aborted due to timeout".to_string()),
        };
        match result {
            Ok(files) => {
                if digest_files(&files) != set.sha256 {
                    let failure = format!("the kept files of {url} do not match the pinned digest");
                    if signal.aborted() {
                        return Err(DownloadSkillSetFailure {
                            message: ABORTED.to_string(),
                            cause: None,
                        });
                    }
                    warn(
                        &format!("downloading the upstream skills from {base} failed"),
                        &failure,
                    );
                    last_failure = Some(failure);
                    continue;
                } else {
                    return Ok(files);
                }
            }
            Err(error) => {
                if signal.aborted() {
                    return Err(DownloadSkillSetFailure {
                        message: ABORTED.to_string(),
                        cause: None,
                    });
                }
                warn(
                    &format!("downloading the upstream skills from {base} failed"),
                    &error,
                );
                last_failure = Some(error);
            }
        }
    }
    let at = format!("{} at {}", set.selection.repository, set.selection.commit);
    Err(DownloadSkillSetFailure {
        message: format!("could not download the upstream skills of {at} from any skills URL"),
        cause: last_failure,
    })
}

/// Download the archive of the pinned commit from the first prefix whose
/// kept files match the pinned size and digest.
pub async fn download_skill_set(
    set: &UpstreamSkillSet,
    urls: &[String],
    timeout_ms: u64,
    signal: &AbortSignal,
    warn: impl FnMut(&str, &str),
) -> Result<BTreeMap<String, Vec<u8>>, String> {
    download_skill_set_detailed(set, urls, timeout_ms, signal, warn)
        .await
        .map_err(|error| error.message)
}

/// Verify required license, aggregate byte bound, and pinned digest.
///
/// This helper is retained from the initial migration surface; the download
/// pipeline itself verifies the digest at the point named by the oracle.
pub fn verify_files(
    set: &UpstreamSkillSet,
    files: &BTreeMap<String, Vec<u8>>,
) -> Result<(), String> {
    if !files.contains_key(&set.selection.license) {
        return Err(format!("the archive holds no {}", set.selection.license));
    }
    let bytes: u64 = files.values().map(|v| v.len() as u64).sum();
    if bytes > set.bytes {
        return Err(format!(
            "the kept files of the archive exceed {} bytes",
            set.bytes
        ));
    }
    let digest = digest_files(files);
    if digest != set.sha256 {
        return Err("the kept files do not match the pinned digest".into());
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use flate2::Compression;
    use flate2::write::GzEncoder;
    use std::io::Write;

    pub(crate) const ROOT: &str = "skills-repo-0123456789abcdef0123456789abcdef01234567";

    pub(crate) fn selection() -> UpstreamSkillSelection {
        UpstreamSkillSelection {
            repository: "vendor/skills-repo".into(),
            commit: "0123456789abcdef0123456789abcdef01234567".into(),
            directory: "skills".into(),
            license: "LICENSE".into(),
            exclude: vec!["skills/alpha/scripts/init.py".into()],
        }
    }

    fn tar_header(path: &str, size: usize, typeflag: u8) -> [u8; 512] {
        assert!(path.len() <= 100);
        let mut block = [0_u8; 512];
        block[..path.len()].copy_from_slice(path.as_bytes());
        for (range, value) in [(100..108, 0o644_u64), (108..116, 0_u64), (116..124, 0_u64)] {
            let text = format!("{value:07o}\0");
            block[range].copy_from_slice(text.as_bytes());
        }
        let size_text = format!("{:011o}\0", size);
        block[124..136].copy_from_slice(size_text.as_bytes());
        block[148..156].copy_from_slice(b"        ");
        block[156] = typeflag;
        if matches!(typeflag, b'1' | b'2') {
            block[157..161].copy_from_slice(b"link");
        }
        block[257..263].copy_from_slice(b"ustar\0");
        block[263..265].copy_from_slice(b"00");
        let mut checksum = 0_u64;
        for (index, byte) in block.iter().enumerate() {
            checksum += u64::from(if (148..156).contains(&index) {
                b' '
            } else {
                *byte
            });
        }
        let checksum_text = format!("{checksum:06o}\0 ");
        block[148..156].copy_from_slice(checksum_text.as_bytes());
        block
    }

    fn tarball(entries: &[(&str, u8, &[u8])]) -> Vec<u8> {
        let mut tar = Vec::new();
        for (path, typeflag, content) in entries {
            tar.extend_from_slice(&tar_header(path, content.len(), *typeflag));
            tar.extend_from_slice(content);
            tar.resize(tar.len() + (512 - (content.len() % 512)) % 512, 0);
        }
        tar.resize(tar.len() + 1024, 0);
        let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(&tar).unwrap();
        encoder.finish().unwrap()
    }

    pub(crate) fn repository() -> Vec<u8> {
        tarball(&[
            (&format!("{ROOT}/"), b'5', b""),
            (&format!("{ROOT}/README.md"), b'0', b"upstream readme\n"),
            (
                &format!("{ROOT}/skills/alpha/scripts/init.py"),
                b'0',
                b"print(\"init\")\n",
            ),
            (&format!("{ROOT}/LICENSE"), b'0', b"MIT License\n"),
            (&format!("{ROOT}/skills/alpha/SKILL.md"), b'0', b"# Alpha\n"),
            (&format!("{ROOT}/skills/beta/SKILL.md"), b'0', b"# Beta\n"),
        ])
    }

    #[test]
    fn reads_kept_files_at_repository_paths() {
        let files = read_archive(repository().as_slice(), &selection(), 1_000_000).unwrap();
        assert_eq!(files["LICENSE"], b"MIT License\n");
        assert_eq!(files["skills/alpha/SKILL.md"], b"# Alpha\n");
        assert_eq!(files["skills/beta/SKILL.md"], b"# Beta\n");
        assert!(!files.contains_key("README.md"));
        assert!(!files.contains_key("skills/alpha/scripts/init.py"));
    }

    #[test]
    fn refuses_the_exact_oracle_unsafe_paths() {
        for suffix in [
            "skills/../../etc/passwd".to_string(),
            "skills/./alpha/SKILL.md".to_string(),
        ] {
            let path = format!("{ROOT}/{suffix}");
            let archive = tarball(&[
                (&format!("{ROOT}/LICENSE"), b'0', b"MIT\n"),
                (&path, b'0', b"x"),
            ]);
            let error = read_archive(archive.as_slice(), &selection(), 1_000_000).unwrap_err();
            assert_eq!(error, format!("the archive holds the unsafe path {path}"));
        }
    }

    #[test]
    fn refuses_outside_root_duplicate_link_bound_and_missing_license() {
        let license_path = format!("{ROOT}/LICENSE");
        let license = (license_path.as_str(), b'0', b"MIT\n".as_slice());
        let outside = format!("other/skills/alpha/SKILL.md");
        let archive = tarball(&[license, (outside.as_str(), b'0', b"x")]);
        assert_eq!(
            read_archive(archive.as_slice(), &selection(), 1_000_000).unwrap_err(),
            format!("the archive holds {outside} outside its top-level directory {ROOT}")
        );

        let archive = tarball(&[license, license]);
        assert_eq!(
            read_archive(archive.as_slice(), &selection(), 1_000_000).unwrap_err(),
            "the archive holds LICENSE twice"
        );

        let link = format!("{ROOT}/skills/alpha/SKILL.md");
        let archive = tarball(&[license, (link.as_str(), b'2', b"")]);
        assert_eq!(
            read_archive(archive.as_slice(), &selection(), 1_000_000).unwrap_err(),
            "the archive holds skills/alpha/SKILL.md as a SymbolicLink, not a regular file"
        );

        assert_eq!(
            read_archive(repository().as_slice(), &selection(), 10).unwrap_err(),
            "the kept files of the archive exceed 10 bytes"
        );

        let skill = format!("{ROOT}/skills/alpha/SKILL.md");
        let archive = tarball(&[(&skill, b'0', b"x")]);
        assert_eq!(
            read_archive(archive.as_slice(), &selection(), 1_000_000).unwrap_err(),
            "the archive holds no LICENSE"
        );
    }

    #[tokio::test]
    async fn download_failure_names_the_set_and_preserves_the_last_cause() {
        let set = UpstreamSkillSet {
            selection: selection(),
            bytes: 1_000_000,
            sha256: "0".repeat(64),
        };
        let mut warnings = Vec::new();
        let error = {
            let warnings = &mut warnings;
            download_skill_set_detailed(
                &set,
                &["https://127.0.0.1:1".to_string()],
                1_000,
                &AbortSignal::default(),
                move |message, error| warnings.push((message.to_string(), error.to_string())),
            )
            .await
            .unwrap_err()
        };
        assert_eq!(
            error.message,
            format!(
                "could not download the upstream skills of {} at {} from any skills URL",
                set.selection.repository, set.selection.commit
            )
        );
        assert!(error.cause.is_some_and(|cause| !cause.is_empty()));
        assert_eq!(warnings.len(), 1);
        assert_eq!(
            warnings[0].0,
            "downloading the upstream skills from https://127.0.0.1:1 failed"
        );
    }

    #[test]
    fn digest_matches_the_typescript_algorithm() {
        let files = BTreeMap::from([
            ("skills/b.md".to_string(), "é".as_bytes().to_vec()),
            ("LICENSE".to_string(), b"x".to_vec()),
        ]);
        let mut hash = Sha256::new();
        hash.update(b"LICENSE\x001\x00");
        hash.update(b"x");
        hash.update("skills/b.md\x002\x00".as_bytes());
        hash.update("é".as_bytes());
        assert_eq!(digest_files(&files), hex::encode(hash.finalize()));
    }
}
