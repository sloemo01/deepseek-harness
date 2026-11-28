//! ZIP archive access used by the XLSX preview.
//!
//! The reader supports the two OPC compression methods XLSX uses in practice:
//! stored entries and raw DEFLATE. The writer intentionally emits uncompressed
//! entries because the filtered archive is a temporary parser input, not a
//! persistence format.

use std::collections::HashMap;
use std::fmt::{Display, Formatter};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ZipError(pub String);

impl Display for ZipError {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ZipError {}

fn error(message: impl Into<String>) -> ZipError {
    ZipError(message.into())
}

#[derive(Clone, Debug, PartialEq)]
pub struct ZipEntry {
    pub path: String,
    pub data: Vec<u8>,
}

/// Read all non-directory entries in central-directory order.
pub fn unzip(bytes: &[u8]) -> Result<Vec<ZipEntry>, ZipError> {
    if bytes.len() < 22 {
        return Err(error("XLSX archive is too short"));
    }
    let scan_start = bytes.len().saturating_sub(65_557);
    let mut eocd = None;
    for position in (scan_start..=bytes.len() - 22).rev() {
        if u32le(bytes, position) == Some(0x0605_4b50) {
            eocd = Some(position);
            break;
        }
    }
    let eocd = eocd.ok_or_else(|| error("XLSX archive has no end of central directory"))?;
    let count = u16le(bytes, eocd + 10).ok_or_else(|| error("truncated ZIP directory"))? as usize;
    let mut cursor =
        u32le(bytes, eocd + 16).ok_or_else(|| error("truncated ZIP directory"))? as usize;
    let mut entries = Vec::with_capacity(count);
    for _ in 0..count {
        if u32le(bytes, cursor) != Some(0x0201_4b50) {
            return Err(error("truncated ZIP central directory"));
        }
        let flags = u16le(bytes, cursor + 8).unwrap_or(0);
        let method = u16le(bytes, cursor + 10).unwrap_or(0);
        let compressed_size = u32le(bytes, cursor + 20).unwrap_or(0) as usize;
        let size = u32le(bytes, cursor + 24).unwrap_or(0) as usize;
        let name_len = u16le(bytes, cursor + 28).unwrap_or(0) as usize;
        let extra_len = u16le(bytes, cursor + 30).unwrap_or(0) as usize;
        let comment_len = u16le(bytes, cursor + 32).unwrap_or(0) as usize;
        let local = u32le(bytes, cursor + 42).unwrap_or(0) as usize;
        let name_start = cursor + 46;
        let name_end = name_start
            .checked_add(name_len)
            .ok_or_else(|| error("ZIP entry name overflows"))?;
        if name_end > bytes.len() {
            return Err(error("truncated ZIP entry name"));
        }
        let path = if flags & (1 << 11) != 0 {
            String::from_utf8(bytes[name_start..name_end].to_vec())
                .map_err(|_| error("ZIP entry name is not UTF-8"))?
        } else {
            String::from_utf8_lossy(&bytes[name_start..name_end]).into_owned()
        };
        cursor = name_end
            .checked_add(extra_len)
            .and_then(|value| value.checked_add(comment_len))
            .ok_or_else(|| error("ZIP central directory overflows"))?;
        if !path.ends_with('/') {
            let data = read_entry(bytes, local, method, compressed_size, size)?;
            entries.push(ZipEntry { path, data });
        }
    }
    Ok(entries)
}

fn read_entry(
    bytes: &[u8],
    local: usize,
    method: u16,
    compressed_size: usize,
    expected_size: usize,
) -> Result<Vec<u8>, ZipError> {
    if u32le(bytes, local) != Some(0x0403_4b50) {
        return Err(error("ZIP local entry header is missing"));
    }
    let name_len = u16le(bytes, local + 26).unwrap_or(0) as usize;
    let extra_len = u16le(bytes, local + 28).unwrap_or(0) as usize;
    let start = local
        .checked_add(30)
        .and_then(|value| value.checked_add(name_len))
        .and_then(|value| value.checked_add(extra_len))
        .ok_or_else(|| error("ZIP local entry overflows"))?;
    let end = start
        .checked_add(compressed_size)
        .ok_or_else(|| error("ZIP compressed data overflows"))?;
    if end > bytes.len() {
        return Err(error("truncated ZIP compressed data"));
    }
    let compressed = &bytes[start..end];
    match method {
        0 => {
            if compressed.len() != expected_size {
                return Err(error("stored ZIP entry has the wrong size"));
            }
            Ok(compressed.to_vec())
        }
        8 => inflate(compressed, expected_size),
        method => Err(error(format!(
            "unsupported ZIP compression method {method}"
        ))),
    }
}

fn u16le(bytes: &[u8], offset: usize) -> Option<u16> {
    Some(u16::from_le_bytes([
        *bytes.get(offset)?,
        *bytes.get(offset + 1)?,
    ]))
}

fn u32le(bytes: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes([
        *bytes.get(offset)?,
        *bytes.get(offset + 1)?,
        *bytes.get(offset + 2)?,
        *bytes.get(offset + 3)?,
    ]))
}

/// Write entries as an uncompressed ZIP archive.
pub fn zip_store(entries: &[ZipEntry]) -> Result<Vec<u8>, ZipError> {
    if entries.len() > u16::MAX as usize {
        return Err(error("too many ZIP entries"));
    }
    let mut out = Vec::new();
    let mut central = Vec::new();
    for entry in entries {
        if entry.path.len() > u16::MAX as usize || entry.data.len() > u32::MAX as usize {
            return Err(error("ZIP entry exceeds its format limit"));
        }
        let offset = out.len() as u32;
        let name = entry.path.as_bytes();
        let crc = crc32(&entry.data);
        push_u32(&mut out, 0x0403_4b50);
        push_u16(&mut out, 20);
        push_u16(&mut out, 1 << 11);
        push_u16(&mut out, 0);
        push_u16(&mut out, 0);
        push_u16(&mut out, 0);
        push_u32(&mut out, crc);
        push_u32(&mut out, entry.data.len() as u32);
        push_u32(&mut out, entry.data.len() as u32);
        push_u16(&mut out, name.len() as u16);
        push_u16(&mut out, 0);
        out.extend_from_slice(name);
        out.extend_from_slice(&entry.data);

        push_u32(&mut central, 0x0201_4b50);
        push_u16(&mut central, 20);
        push_u16(&mut central, 20);
        push_u16(&mut central, 1 << 11);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0);
        push_u32(&mut central, crc);
        push_u32(&mut central, entry.data.len() as u32);
        push_u32(&mut central, entry.data.len() as u32);
        push_u16(&mut central, name.len() as u16);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0);
        push_u32(&mut central, 0);
        push_u32(&mut central, offset);
        central.extend_from_slice(name);
    }
    let central_offset = out.len() as u32;
    let central_size = central.len() as u32;
    out.extend_from_slice(&central);
    push_u32(&mut out, 0x0605_4b50);
    push_u16(&mut out, 0);
    push_u16(&mut out, 0);
    push_u16(&mut out, entries.len() as u16);
    push_u16(&mut out, entries.len() as u16);
    push_u32(&mut out, central_size);
    push_u32(&mut out, central_offset);
    push_u16(&mut out, 0);
    Ok(out)
}

fn push_u16(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn push_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

pub fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xedb8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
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

    fn read_bit(&mut self) -> Result<u16, ZipError> {
        let Some(byte) = self.bytes.get(self.byte) else {
            return Err(error("truncated deflate bitstream"));
        };
        let value = (byte >> self.bit) & 1;
        self.bit += 1;
        if self.bit == 8 {
            self.bit = 0;
            self.byte += 1;
        }
        Ok(u16::from(value))
    }

    fn read_bits(&mut self, count: u8) -> Result<u32, ZipError> {
        let mut value = 0u32;
        for index in 0..count {
            value |= u32::from(self.read_bit()?) << index;
        }
        Ok(value)
    }

    fn align_byte(&mut self) {
        if self.bit != 0 {
            self.bit = 0;
            self.byte += 1;
        }
    }

    fn read_aligned_u16(&mut self) -> Result<u16, ZipError> {
        self.align_byte();
        let value =
            u16le(self.bytes, self.byte).ok_or_else(|| error("truncated deflate stored block"))?;
        self.byte += 2;
        Ok(value)
    }

    fn read_aligned_bytes(&mut self, len: usize) -> Result<&'a [u8], ZipError> {
        self.align_byte();
        let end = self
            .byte
            .checked_add(len)
            .ok_or_else(|| error("deflate stored block overflows"))?;
        if end > self.bytes.len() {
            return Err(error("truncated deflate stored block"));
        }
        let out = &self.bytes[self.byte..end];
        self.byte = end;
        Ok(out)
    }
}

#[derive(Clone, Debug)]
struct Huffman {
    codes: HashMap<(u8, u16), u16>,
    max_len: u8,
}

impl Huffman {
    fn new(lengths: &[u8]) -> Result<Self, ZipError> {
        let max_len = lengths.iter().copied().max().unwrap_or(0);
        if max_len == 0 || max_len > 15 {
            return Err(error("invalid deflate Huffman lengths"));
        }
        let mut counts = [0u16; 16];
        for length in lengths {
            if *length > 15 {
                return Err(error("invalid deflate Huffman length"));
            }
            counts[*length as usize] += 1;
        }
        counts[0] = 0;
        let mut next = [0u16; 16];
        let mut code = 0u16;
        for bits in 1..=15 {
            code = (code + counts[bits - 1]) << 1;
            next[bits] = code;
        }
        let mut codes = HashMap::new();
        for (symbol, length) in lengths.iter().copied().enumerate() {
            if length == 0 {
                continue;
            }
            let value = next[length as usize];
            next[length as usize] += 1;
            codes.insert((length, value), symbol as u16);
        }
        Ok(Self { codes, max_len })
    }

    fn decode(&self, reader: &mut BitReader<'_>) -> Result<u16, ZipError> {
        let mut code = 0u16;
        for length in 1..=self.max_len {
            code = (code << 1) | reader.read_bit()?;
            if let Some(symbol) = self.codes.get(&(length, code)) {
                return Ok(*symbol);
            }
        }
        Err(error("invalid deflate Huffman code"))
    }
}

const LENGTH_BASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];
const LENGTH_EXTRA: [u8; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
const DIST_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DIST_EXTRA: [u8; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13,
    13,
];

/// Inflate one raw DEFLATE stream and enforce its exact uncompressed size.
pub fn inflate(bytes: &[u8], expected_size: usize) -> Result<Vec<u8>, ZipError> {
    let mut reader = BitReader::new(bytes);
    let mut out = Vec::with_capacity(expected_size);
    loop {
        let last = reader.read_bit()? == 1;
        let kind = reader.read_bits(2)?;
        match kind {
            0 => {
                let len = reader.read_aligned_u16()?;
                let nlen = reader.read_aligned_u16()?;
                if len != !nlen {
                    return Err(error("deflate stored length check failed"));
                }
                out.extend_from_slice(reader.read_aligned_bytes(len as usize)?);
            }
            1 => {
                let mut lit_lengths = vec![0u8; 288];
                for length in lit_lengths.iter_mut().take(144) {
                    *length = 8;
                }
                for length in lit_lengths.iter_mut().take(256).skip(144) {
                    *length = 9;
                }
                for length in lit_lengths.iter_mut().take(280).skip(256) {
                    *length = 7;
                }
                for length in lit_lengths.iter_mut().take(288).skip(280) {
                    *length = 8;
                }
                let distances = vec![5u8; 32];
                decode_compressed_block(
                    &mut reader,
                    &Huffman::new(&lit_lengths)?,
                    &Huffman::new(&distances)?,
                    &mut out,
                )?;
            }
            2 => {
                let hlit = reader.read_bits(5)? as usize + 257;
                let hdist = reader.read_bits(5)? as usize + 1;
                let hclen = reader.read_bits(4)? as usize + 4;
                if hlit > 286 || hdist > 32 {
                    return Err(error("deflate dynamic table is too large"));
                }
                const ORDER: [usize; 19] = [
                    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
                ];
                let mut code_lengths = [0u8; 19];
                for index in ORDER.iter().take(hclen) {
                    code_lengths[*index] = reader.read_bits(3)? as u8;
                }
                let code_tree = Huffman::new(&code_lengths)?;
                let mut lengths = vec![0u8; hlit + hdist];
                let mut index = 0usize;
                while index < lengths.len() {
                    let symbol = code_tree.decode(&mut reader)?;
                    match symbol {
                        0..=15 => {
                            lengths[index] = symbol as u8;
                            index += 1;
                        }
                        16 => {
                            if index == 0 {
                                return Err(error("deflate repeat has no previous length"));
                            }
                            let repeat = 3 + reader.read_bits(2)? as usize;
                            let value = lengths[index - 1];
                            for _ in 0..repeat {
                                if index >= lengths.len() {
                                    return Err(error("deflate length repeat overflows"));
                                }
                                lengths[index] = value;
                                index += 1;
                            }
                        }
                        17 => {
                            let repeat = 3 + reader.read_bits(3)? as usize;
                            index = index
                                .checked_add(repeat)
                                .ok_or_else(|| error("deflate zero repeat overflows"))?;
                            if index > lengths.len() {
                                return Err(error("deflate zero repeat overflows"));
                            }
                        }
                        18 => {
                            let repeat = 11 + reader.read_bits(7)? as usize;
                            index = index
                                .checked_add(repeat)
                                .ok_or_else(|| error("deflate zero repeat overflows"))?;
                            if index > lengths.len() {
                                return Err(error("deflate zero repeat overflows"));
                            }
                        }
                        _ => return Err(error("invalid deflate length symbol")),
                    }
                }
                let literals = Huffman::new(&lengths[..hlit])?;
                let distances = Huffman::new(&lengths[hlit..])?;
                decode_compressed_block(&mut reader, &literals, &distances, &mut out)?;
            }
            _ => return Err(error("reserved deflate block type")),
        }
        if last {
            break;
        }
        if out.len() > expected_size {
            return Err(error("deflate output exceeds its ZIP size"));
        }
    }
    if out.len() != expected_size {
        return Err(error("deflate output size does not match its ZIP entry"));
    }
    Ok(out)
}

fn decode_compressed_block(
    reader: &mut BitReader<'_>,
    literals: &Huffman,
    distances: &Huffman,
    out: &mut Vec<u8>,
) -> Result<(), ZipError> {
    loop {
        let symbol = literals.decode(reader)?;
        match symbol {
            0..=255 => out.push(symbol as u8),
            256 => return Ok(()),
            257..=285 => {
                let index = (symbol - 257) as usize;
                let length =
                    LENGTH_BASE[index] as usize + reader.read_bits(LENGTH_EXTRA[index])? as usize;
                let distance_symbol = distances.decode(reader)? as usize;
                if distance_symbol >= DIST_BASE.len() {
                    return Err(error("invalid deflate distance symbol"));
                }
                let distance = DIST_BASE[distance_symbol] as usize
                    + reader.read_bits(DIST_EXTRA[distance_symbol])? as usize;
                if distance == 0 || distance > out.len() {
                    return Err(error("deflate distance reaches before output"));
                }
                for _ in 0..length {
                    let byte = out[out.len() - distance];
                    out.push(byte);
                }
            }
            _ => return Err(error("invalid deflate literal symbol")),
        }
    }
}

pub fn entries_map(entries: &[ZipEntry]) -> HashMap<String, &[u8]> {
    entries
        .iter()
        .map(|entry| (entry.path.clone(), entry.data.as_slice()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_zip_round_trips_entries() {
        let entries = vec![
            ZipEntry {
                path: "a/b.xml".into(),
                data: b"<x/>".to_vec(),
            },
            ZipEntry {
                path: "c.txt".into(),
                data: b"text".to_vec(),
            },
        ];
        let archive = zip_store(&entries).unwrap();
        assert_eq!(unzip(&archive).unwrap(), entries);
    }

    #[test]
    fn crc32_matches_the_standard_check_value() {
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
    }
}
