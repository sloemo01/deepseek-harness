//! Uncompressed ustar archive: the VFS image format.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TarEntry {
    pub name: String,
    pub bytes: Vec<u8>,
    pub directory: bool,
    /// Permission bits from the header's mode field (`0o777` mask).
    pub mode: u32,
}

const BLOCK: usize = 512;

fn write_octal(header: &mut [u8], offset: usize, length: usize, value: u64) {
    let text = format!("{:0width$o}", value, width = length - 1);
    header[offset..offset + length - 1].copy_from_slice(text.as_bytes());
}

fn split_name(name: &str) -> Result<(String, String), String> {
    if name.len() <= 100 {
        return Ok((name.into(), String::new()));
    }
    for (index, ch) in name.char_indices().rev() {
        if ch != '/' || index == 0 {
            continue;
        }
        let prefix = &name[..index];
        let rest = &name[index + 1..];
        if rest.len() <= 100 && prefix.len() <= 155 {
            return Ok((rest.into(), prefix.into()));
        }
    }
    Err(format!(
        "vfs tar: entry name does not fit the ustar name+prefix split: {name}"
    ))
}

/// Pack entries into one uncompressed ustar archive. Directory names end in `/`.
pub fn pack_tar(files: &[(String, Vec<u8>)]) -> Result<Vec<u8>, String> {
    let mut archive = Vec::new();
    for (entry_name, bytes) in files {
        let directory = entry_name.ends_with('/');
        let size = if directory { 0 } else { bytes.len() };
        let (name, prefix) = split_name(entry_name)?;
        let mut header = [0u8; BLOCK];
        header[..name.len()].copy_from_slice(name.as_bytes());
        write_octal(&mut header, 100, 8, if directory { 0o755 } else { 0o644 });
        write_octal(&mut header, 108, 8, 0);
        write_octal(&mut header, 116, 8, 0);
        write_octal(&mut header, 124, 12, size as u64);
        write_octal(&mut header, 136, 12, 0);
        for byte in &mut header[148..156] {
            *byte = b' ';
        }
        header[156] = if directory { b'5' } else { b'0' };
        header[257..262].copy_from_slice(b"ustar");
        header[263..265].copy_from_slice(b"00");
        header[345..345 + prefix.len()].copy_from_slice(prefix.as_bytes());
        let checksum: u64 = header.iter().map(|byte| u64::from(*byte)).sum();
        header[148..154].copy_from_slice(format!("{checksum:06o}").as_bytes());
        header[154] = 0;
        header[155] = b' ';
        archive.extend_from_slice(&header);
        if size > 0 {
            archive.extend_from_slice(bytes);
            let padding = size % BLOCK;
            if padding != 0 {
                archive.resize(archive.len() + BLOCK - padding, 0);
            }
        }
    }
    archive.resize(archive.len() + BLOCK * 2, 0);
    Ok(archive)
}

fn read_field(header: &[u8], offset: usize, length: usize) -> String {
    let end = header[offset..offset + length]
        .iter()
        .position(|byte| *byte == 0)
        .map_or(offset + length, |at| offset + at);
    String::from_utf8_lossy(&header[offset..end]).into_owned()
}

/// Parse an uncompressed ustar archive. Unsupported entry kinds fail loudly.
pub fn parse_tar(archive: &[u8]) -> Result<Vec<TarEntry>, String> {
    let mut entries = vec![];
    let mut offset = 0;
    while offset + BLOCK <= archive.len() {
        let header = &archive[offset..offset + BLOCK];
        if header.iter().all(|byte| *byte == 0) {
            break;
        }
        let short = read_field(header, 0, 100);
        let prefix = read_field(header, 345, 155);
        let name = if prefix.is_empty() {
            short
        } else {
            format!("{prefix}/{short}")
        };
        let size_text = read_field(header, 124, 12);
        let size =
            u64::from_str_radix(size_text.trim().trim_end_matches('\0'), 8).unwrap_or(0) as usize;
        let mode_text = read_field(header, 100, 8);
        let mode =
            u32::from_str_radix(mode_text.trim().trim_end_matches('\0'), 8).unwrap_or(0) & 0o777;
        let typeflag = header[156];
        let directory = typeflag == b'5' || name.ends_with('/');
        if typeflag != b'0' && typeflag != 0 && typeflag != b'5' {
            return Err(format!(
                "vfs tar: unsupported entry type {} for \"{name}\"",
                typeflag as char
            ));
        }
        let data_start = offset + BLOCK;
        let data_end = data_start.saturating_add(size).min(archive.len());
        entries.push(TarEntry {
            name,
            bytes: archive[data_start..data_end].to_vec(),
            directory,
            mode,
        });
        offset = data_start + size.div_ceil(BLOCK) * BLOCK;
    }
    Ok(entries)
}
