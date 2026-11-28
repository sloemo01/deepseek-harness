//! Minimal OOXML ZIP container reader and DEFLATE decoder.
//!
//! The TypeScript preview uses fflate inside a worker. This module implements
//! the archive operations those converters rely on without adding a workspace
//! dependency: central-directory lookup, stored entries, raw DEFLATE entries,
//! duplicate part detection, and hard archive limits.

use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArchiveError {
    EndOfInput,
    InvalidZip,
    UnsupportedCompression(u16),
    EncryptedEntry,
    CompressedSizeMismatch,
    SizeLimitExceeded,
    InvalidDeflate,
    DuplicatePart(String),
}

impl ArchiveError {
    pub fn message(&self) -> String {
        match self {
            Self::EndOfInput => "Unexpected end of input".into(),
            Self::InvalidZip => "Invalid ZIP archive".into(),
            Self::UnsupportedCompression(method) => {
                format!("Unsupported ZIP compression method {method}")
            }
            Self::EncryptedEntry => "Encrypted ZIP entries are not supported".into(),
            Self::CompressedSizeMismatch => "ZIP compressed size does not match the entry".into(),
            Self::SizeLimitExceeded => "Archive exceeds the preview size limits".into(),
            Self::InvalidDeflate => "Invalid DEFLATE stream".into(),
            Self::DuplicatePart(part) => format!("Duplicate ZIP entry: {part}"),
        }
    }
}

fn u16le(bytes: &[u8], offset: usize) -> Result<u16, ArchiveError> {
    let pair: [u8; 2] = bytes
        .get(offset..offset + 2)
        .and_then(|x| x.try_into().ok())
        .ok_or(ArchiveError::EndOfInput)?;
    Ok(u16::from_le_bytes(pair))
}

fn u32le(bytes: &[u8], offset: usize) -> Result<u32, ArchiveError> {
    let quad: [u8; 4] = bytes
        .get(offset..offset + 4)
        .and_then(|x| x.try_into().ok())
        .ok_or(ArchiveError::EndOfInput)?;
    Ok(u32::from_le_bytes(quad))
}

#[derive(Debug, Clone)]
pub struct ZipEntry {
    pub name: String,
    pub compressed_size: u32,
    pub uncompressed_size: u32,
    pub compression: u16,
    local_offset: u32,
    flags: u16,
}

/// Parse central-directory metadata. ZIP64 archives are deliberately outside
/// the preview limits and are rejected as invalid rather than guessed.
pub fn zip_entries(bytes: &[u8]) -> Result<Vec<ZipEntry>, ArchiveError> {
    if bytes.len() < 22 {
        return Err(ArchiveError::InvalidZip);
    }
    let start = bytes.len().saturating_sub(22 + 65_535);
    let mut eocd = None;
    for position in (start..=bytes.len() - 22).rev() {
        if bytes[position..position + 4] == [0x50, 0x4b, 0x05, 0x06] {
            eocd = Some(position);
            break;
        }
    }
    let eocd = eocd.ok_or(ArchiveError::InvalidZip)?;
    let count = u16le(bytes, eocd + 10)? as usize;
    let central_size = u32le(bytes, eocd + 12)? as usize;
    let mut cursor = u32le(bytes, eocd + 16)? as usize;
    if cursor
        .checked_add(central_size)
        .is_none_or(|end| end > bytes.len())
    {
        return Err(ArchiveError::InvalidZip);
    }
    let mut entries = Vec::with_capacity(count);
    let mut names = HashSet::new();
    for _ in 0..count {
        if u32le(bytes, cursor)? != 0x0201_4b50 {
            return Err(ArchiveError::InvalidZip);
        }
        let flags = u16le(bytes, cursor + 8)?;
        let compression = u16le(bytes, cursor + 10)?;
        let compressed_size = u32le(bytes, cursor + 20)?;
        let uncompressed_size = u32le(bytes, cursor + 24)?;
        let name_len = u16le(bytes, cursor + 28)? as usize;
        let extra_len = u16le(bytes, cursor + 30)? as usize;
        let comment_len = u16le(bytes, cursor + 32)? as usize;
        let local_offset = u32le(bytes, cursor + 42)?;
        let name_start = cursor + 46;
        let name_end = name_start
            .checked_add(name_len)
            .ok_or(ArchiveError::InvalidZip)?;
        let name_bytes = bytes
            .get(name_start..name_end)
            .ok_or(ArchiveError::EndOfInput)?;
        // OOXML part names are ASCII in practice; lossy UTF-8 keeps malformed
        // foreign archives deterministic without treating bytes as paths.
        let name = String::from_utf8_lossy(name_bytes).into_owned();
        if !name.ends_with('/') && !names.insert(name.clone()) {
            return Err(ArchiveError::DuplicatePart(name));
        }
        if !name.ends_with('/') {
            entries.push(ZipEntry {
                name,
                compressed_size,
                uncompressed_size,
                compression,
                local_offset,
                flags,
            });
        }
        cursor = name_end
            .checked_add(extra_len + comment_len)
            .ok_or(ArchiveError::InvalidZip)?;
    }
    Ok(entries)
}

pub fn zip_entry_map(bytes: &[u8]) -> Result<HashMap<String, ZipEntry>, ArchiveError> {
    Ok(zip_entries(bytes)?
        .into_iter()
        .map(|entry| (entry.name.clone(), entry))
        .collect())
}

pub fn read_zip_entry(
    bytes: &[u8],
    entry: &ZipEntry,
    max_output: usize,
) -> Result<Vec<u8>, ArchiveError> {
    if entry.uncompressed_size as usize > max_output {
        return Err(ArchiveError::SizeLimitExceeded);
    }
    if entry.flags & 1 != 0 {
        return Err(ArchiveError::EncryptedEntry);
    }
    let cursor = entry.local_offset as usize;
    if u32le(bytes, cursor)? != 0x0403_4b50 {
        return Err(ArchiveError::InvalidZip);
    }
    let name_len = u16le(bytes, cursor + 26)? as usize;
    let extra_len = u16le(bytes, cursor + 28)? as usize;
    let data_start = cursor
        .checked_add(30 + name_len + extra_len)
        .ok_or(ArchiveError::InvalidZip)?;
    let data_end = data_start
        .checked_add(entry.compressed_size as usize)
        .ok_or(ArchiveError::InvalidZip)?;
    let compressed = bytes
        .get(data_start..data_end)
        .ok_or(ArchiveError::CompressedSizeMismatch)?;
    if compressed.len() != entry.compressed_size as usize {
        return Err(ArchiveError::CompressedSizeMismatch);
    }
    let output = match entry.compression {
        0 => compressed.to_vec(),
        8 => inflate(compressed, entry.uncompressed_size as usize, max_output)?,
        method => return Err(ArchiveError::UnsupportedCompression(method)),
    };
    if output.len() != entry.uncompressed_size as usize {
        return Err(ArchiveError::SizeLimitExceeded);
    }
    Ok(output)
}

struct BitReader<'a> {
    bytes: &'a [u8],
    byte: usize,
    bit: u8,
}

impl<'a> BitReader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self {
            bytes,
            byte: 0,
            bit: 0,
        }
    }

    fn read_bit(&mut self) -> Result<u16, ArchiveError> {
        let value = self
            .bytes
            .get(self.byte)
            .ok_or(ArchiveError::EndOfInput)?
            .checked_shr(self.bit as u32)
            .unwrap_or(0)
            & 1;
        self.bit += 1;
        if self.bit == 8 {
            self.bit = 0;
            self.byte += 1;
        }
        Ok(value as u16)
    }

    fn read_bits(&mut self, count: u8) -> Result<u32, ArchiveError> {
        let mut value = 0u32;
        for index in 0..count {
            value |= (self.read_bit()? as u32) << index;
        }
        Ok(value)
    }

    fn align_byte(&mut self) {
        if self.bit != 0 {
            self.bit = 0;
            self.byte += 1;
        }
    }

    fn read_aligned_u16(&mut self) -> Result<u16, ArchiveError> {
        self.align_byte();
        let value = u16le(self.bytes, self.byte)?;
        self.byte += 2;
        Ok(value)
    }

    fn copy_aligned(&mut self, output: &mut Vec<u8>, len: usize) -> Result<(), ArchiveError> {
        self.align_byte();
        let end = self
            .byte
            .checked_add(len)
            .ok_or(ArchiveError::InvalidDeflate)?;
        let bytes = self
            .bytes
            .get(self.byte..end)
            .ok_or(ArchiveError::EndOfInput)?;
        output.extend_from_slice(bytes);
        self.byte = end;
        Ok(())
    }
}

#[derive(Clone)]
struct Huffman {
    counts: [u16; 16],
    symbols: Vec<u16>,
}

impl Huffman {
    fn new(lengths: &[u8]) -> Result<Self, ArchiveError> {
        let mut counts = [0u16; 16];
        for &length in lengths {
            if length > 15 {
                return Err(ArchiveError::InvalidDeflate);
            }
            if length != 0 {
                counts[length as usize] += 1;
            }
        }
        if counts.iter().all(|&count| count == 0) {
            return Err(ArchiveError::InvalidDeflate);
        }
        let mut offsets = [0usize; 16];
        for length in 1..15 {
            offsets[length + 1] = offsets[length] + counts[length] as usize;
        }
        let mut symbols = vec![0u16; lengths.iter().filter(|&&x| x != 0).count()];
        for (symbol, &length) in lengths.iter().enumerate() {
            if length != 0 {
                symbols[offsets[length as usize]] = symbol as u16;
                offsets[length as usize] += 1;
            }
        }
        Ok(Self { counts, symbols })
    }

    fn decode(&self, reader: &mut BitReader<'_>) -> Result<u16, ArchiveError> {
        let mut code = 0i32;
        let mut first = 0i32;
        let mut index = 0i32;
        for length in 1..16 {
            code |= reader.read_bit()? as i32;
            let count = self.counts[length] as i32;
            if code - first < count {
                return self
                    .symbols
                    .get((index + code - first) as usize)
                    .copied()
                    .ok_or(ArchiveError::InvalidDeflate);
            }
            index += count;
            first = (first + count) << 1;
            code <<= 1;
        }
        Err(ArchiveError::InvalidDeflate)
    }
}

const LENGTH_BASE: [usize; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];
const LENGTH_EXTRA: [u8; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
const DISTANCE_BASE: [usize; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DISTANCE_EXTRA: [u8; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13,
    13,
];

fn fixed_trees() -> Result<(Huffman, Huffman), ArchiveError> {
    let mut literal_lengths = [0u8; 288];
    for (symbol, length) in literal_lengths.iter_mut().enumerate() {
        *length = match symbol {
            0..=143 => 8,
            144..=255 => 9,
            256..=279 => 7,
            _ => 8,
        };
    }
    Ok((Huffman::new(&literal_lengths)?, Huffman::new(&[5u8; 32])?))
}

fn dynamic_trees(reader: &mut BitReader<'_>) -> Result<(Huffman, Huffman), ArchiveError> {
    let literal_count = reader.read_bits(5)? as usize + 257;
    let distance_count = reader.read_bits(5)? as usize + 1;
    let code_count = reader.read_bits(4)? as usize + 4;
    if literal_count > 286 || distance_count > 32 {
        return Err(ArchiveError::InvalidDeflate);
    }
    const ORDER: [usize; 19] = [
        16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
    ];
    let mut code_lengths = [0u8; 19];
    for &position in ORDER.iter().take(code_count) {
        code_lengths[position] = reader.read_bits(3)? as u8;
    }
    let code_tree = Huffman::new(&code_lengths)?;
    let total = literal_count + distance_count;
    let mut lengths = Vec::with_capacity(total);
    while lengths.len() < total {
        let symbol = code_tree.decode(reader)?;
        match symbol {
            0..=15 => lengths.push(symbol as u8),
            16 => {
                let previous = lengths
                    .last()
                    .copied()
                    .ok_or(ArchiveError::InvalidDeflate)?;
                let repeat = 3 + reader.read_bits(2)? as usize;
                if lengths.len() + repeat > total {
                    return Err(ArchiveError::InvalidDeflate);
                }
                lengths.extend(std::iter::repeat_n(previous, repeat));
            }
            17 => {
                let repeat = 3 + reader.read_bits(3)? as usize;
                if lengths.len() + repeat > total {
                    return Err(ArchiveError::InvalidDeflate);
                }
                lengths.extend(std::iter::repeat_n(0, repeat));
            }
            18 => {
                let repeat = 11 + reader.read_bits(7)? as usize;
                if lengths.len() + repeat > total {
                    return Err(ArchiveError::InvalidDeflate);
                }
                lengths.extend(std::iter::repeat_n(0, repeat));
            }
            _ => return Err(ArchiveError::InvalidDeflate),
        }
    }
    let literal = Huffman::new(&lengths[..literal_count])?;
    let distance_lengths = &lengths[literal_count..];
    // A one-code zero-length distance alphabet is legal when no matches occur,
    // but the tree builder needs at least one code. Supply the conventional
    // single dummy code in that edge case.
    let distance = if distance_lengths.iter().all(|&length| length == 0) {
        Huffman::new(&[1u8])?
    } else {
        Huffman::new(distance_lengths)?
    };
    Ok((literal, distance))
}

/// Decode a raw DEFLATE stream (ZIP method 8), enforcing both the entry's
/// declared uncompressed length and the caller's archive-wide output limit.
pub fn inflate(
    bytes: &[u8],
    expected_size: usize,
    max_output: usize,
) -> Result<Vec<u8>, ArchiveError> {
    if expected_size > max_output {
        return Err(ArchiveError::SizeLimitExceeded);
    }
    let mut reader = BitReader::new(bytes);
    let mut output = Vec::with_capacity(expected_size.min(max_output));
    loop {
        let final_block = reader.read_bit()? == 1;
        let kind = reader.read_bits(2)?;
        match kind {
            0 => {
                let len = reader.read_aligned_u16()? as usize;
                let nlen = reader.read_aligned_u16()? as usize;
                if len ^ nlen != 0xffff {
                    return Err(ArchiveError::InvalidDeflate);
                }
                if output.len() + len > max_output {
                    return Err(ArchiveError::SizeLimitExceeded);
                }
                reader.copy_aligned(&mut output, len)?;
            }
            1 | 2 => {
                let (literal_tree, distance_tree) = if kind == 1 {
                    fixed_trees()?
                } else {
                    dynamic_trees(&mut reader)?
                };
                loop {
                    let symbol = literal_tree.decode(&mut reader)?;
                    match symbol {
                        0..=255 => {
                            if output.len() >= max_output {
                                return Err(ArchiveError::SizeLimitExceeded);
                            }
                            output.push(symbol as u8);
                        }
                        256 => break,
                        257..=285 => {
                            let length_index = (symbol - 257) as usize;
                            let length = LENGTH_BASE[length_index]
                                + reader.read_bits(LENGTH_EXTRA[length_index])? as usize;
                            let distance_symbol = distance_tree.decode(&mut reader)? as usize;
                            if distance_symbol >= DISTANCE_BASE.len() {
                                return Err(ArchiveError::InvalidDeflate);
                            }
                            let distance = DISTANCE_BASE[distance_symbol]
                                + reader.read_bits(DISTANCE_EXTRA[distance_symbol])? as usize;
                            if distance == 0 || distance > output.len() {
                                return Err(ArchiveError::InvalidDeflate);
                            }
                            if output.len() + length > max_output {
                                return Err(ArchiveError::SizeLimitExceeded);
                            }
                            for _ in 0..length {
                                let byte = output[output.len() - distance];
                                output.push(byte);
                            }
                        }
                        _ => return Err(ArchiveError::InvalidDeflate),
                    }
                }
            }
            _ => return Err(ArchiveError::InvalidDeflate),
        }
        if final_block {
            break;
        }
    }
    if output.len() != expected_size {
        return Err(ArchiveError::SizeLimitExceeded);
    }
    Ok(output)
}

/// In-memory OOXML package. Part lookup uses the ASCII-case-insensitive key
/// equivalence required by OPC rather than host filesystem behavior.
pub struct ZipArchive {
    entries: HashMap<String, (ZipEntry, Vec<u8>)>,
}

impl ZipArchive {
    pub fn open(bytes: &[u8], max_output: usize) -> Result<Self, ArchiveError> {
        let metadata = zip_entries(bytes)?;
        let mut entries = HashMap::new();
        for entry in metadata {
            let content = read_zip_entry(bytes, &entry, max_output)?;
            entries.insert(part_key(&entry.name), (entry, content));
        }
        Ok(Self { entries })
    }

    pub fn part(&self, name: &str) -> Option<&[u8]> {
        self.entries
            .get(&part_key(name))
            .map(|(_, bytes)| bytes.as_slice())
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.entries.values().map(|(entry, _)| entry.name.as_str())
    }

    pub fn contains(&self, name: &str) -> bool {
        self.entries.contains_key(&part_key(name))
    }
}

/// OPC part names compare ASCII-case-insensitively. Non-ASCII bytes remain
/// distinct because package part names are URI ASCII strings by construction.
pub fn part_key(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_ascii_alphabetic() {
                c.to_ascii_lowercase()
            } else {
                c
            }
        })
        .collect()
}

/// Decode XML part bytes as UTF-8 (including BOM) or UTF-16LE/BE. The TS
/// helper accepts the two BOM-marked UTF-16 forms because workbook producers
/// sometimes write XML through text-file pipelines.
pub fn decode_xml(bytes: &[u8]) -> Result<String, ArchiveError> {
    if bytes.starts_with(&[0xff, 0xfe]) {
        if bytes.len() % 2 == 1 {
            return Err(ArchiveError::InvalidZip);
        }
        let units: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|x| u16::from_le_bytes([x[0], x[1]]))
            .collect();
        return String::from_utf16(&units).map_err(|_| ArchiveError::InvalidZip);
    }
    if bytes.starts_with(&[0xfe, 0xff]) {
        if bytes.len() % 2 == 1 {
            return Err(ArchiveError::InvalidZip);
        }
        let units: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|x| u16::from_be_bytes([x[0], x[1]]))
            .collect();
        return String::from_utf16(&units).map_err(|_| ArchiveError::InvalidZip);
    }
    let bytes = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes);
    String::from_utf8(bytes.to_vec()).map_err(|_| ArchiveError::InvalidZip)
}

/// Resolve an OPC relationship target against its source part while refusing
/// escapes above the package root. Dot segments are normalized lexically.
pub fn resolve_part(base: &str, target: &str) -> Option<String> {
    if target.contains(':') || target.starts_with("//") {
        return None;
    }
    let absolute = target.starts_with('/');
    let mut parts: Vec<&str> = Vec::new();
    if !absolute {
        let base_parts: Vec<&str> = base.split('/').collect();
        for part in base_parts.iter().take(base_parts.len().saturating_sub(1)) {
            if !part.is_empty() {
                parts.push(part);
            }
        }
    }
    for part in target.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if parts.pop().is_none() {
                    return None;
                }
            }
            value => parts.push(value),
        }
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("/"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stored_zip(name: &str, content: &[u8]) -> Vec<u8> {
        // The fixture uses explicit little-endian records because the test is
        // about archive semantics, not about depending on another ZIP writer.
        let mut out = Vec::new();
        let name = name.as_bytes();
        let crc = 0u32;
        out.extend_from_slice(&0x04034b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&(content.len() as u32).to_le_bytes());
        out.extend_from_slice(&(content.len() as u32).to_le_bytes());
        out.extend_from_slice(&(name.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(name);
        out.extend_from_slice(content);
        let central = out.len();
        out.extend_from_slice(&0x02014b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&(content.len() as u32).to_le_bytes());
        out.extend_from_slice(&(content.len() as u32).to_le_bytes());
        out.extend_from_slice(&(name.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(name);
        let central_size = out.len() - central;
        out.extend_from_slice(&0x06054b50u32.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&(central_size as u32).to_le_bytes());
        out.extend_from_slice(&(central as u32).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    #[test]
    fn stored_parts_use_ascii_case_insensitive_opc_keys() {
        let zip = stored_zip("xl/workbook.xml", b"<workbook/>");
        let archive = ZipArchive::open(&zip, 1024).unwrap();
        assert_eq!(archive.part("XL/Workbook.XML"), Some(&b"<workbook/>"[..]));
    }

    #[test]
    fn relationships_normalize_but_cannot_escape_package_root() {
        assert_eq!(
            resolve_part("xl/workbook.xml", "worksheets/../sharedStrings.xml"),
            Some("xl/sharedStrings.xml".into())
        );
        assert_eq!(
            resolve_part("xl/workbook.xml", "/xl/theme/theme1.xml"),
            Some("xl/theme/theme1.xml".into())
        );
        assert_eq!(resolve_part("xl/workbook.xml", "../../evil.xml"), None);
    }

    #[test]
    fn fixed_and_dynamic_deflate_streams_decode_lz77_repetition() {
        assert_eq!(
            inflate(&[203, 72, 205, 201, 201, 87, 200, 32, 76, 2, 0], 41, 1024).unwrap(),
            b"hello hello hello hello hello hello hello"
        );
        assert_eq!(
            inflate(
                &[
                    75, 76, 74, 78, 73, 77, 75, 207, 200, 204, 202, 206, 201, 205, 203, 47, 40, 44,
                    42, 46, 41, 45, 43, 175, 168, 172, 74, 28, 49, 50, 0,
                ],
                260,
                1024
            )
            .unwrap(),
            b"abcdefghijklmnopqrstuvwxyz".repeat(10)
        );
    }

    #[test]
    fn utf16_xml_is_decoded_by_bom() {
        let text = "<x/>";
        let utf16: Vec<u8> = [0xff, 0xfe]
            .into_iter()
            .chain(text.encode_utf16().flat_map(u16::to_le_bytes))
            .collect();
        assert_eq!(decode_xml(&utf16).unwrap(), text);
    }
}
