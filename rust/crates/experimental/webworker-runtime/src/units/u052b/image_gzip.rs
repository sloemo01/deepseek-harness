//! Gzip envelope for VFS images.

use std::io::{Read, Write};

use flate2::{Compression, read::GzDecoder, write::GzEncoder};

pub const GZIP_MAGIC: [u8; 2] = [0x1f, 0x8b];
const QUOTED_BYTES: usize = 8;

fn hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .take(QUOTED_BYTES)
        .map(|byte| format!("{byte:02x}"))
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn require_gzip_member(bytes: &[u8], source: &str) -> anyhow::Result<()> {
    if bytes.len() >= 2 && bytes[..2] == GZIP_MAGIC {
        return Ok(());
    }
    let read = if bytes.is_empty() {
        "an empty body".into()
    } else {
        hex(bytes)
    };
    anyhow::bail!(
        "webworker image: {source} is not the gzip-compressed tar this deployment serves as its image \
         (expected a member starting 1f 8b, read {read}); a host that answered with a Content-Encoding \
         the transport already decoded, or a build that wrote the archive uncompressed, arrives exactly this way"
    )
}

/// Inflate a packed VFS image held in memory.
pub fn inflate_image(bytes: &[u8], source: &str) -> anyhow::Result<Vec<u8>> {
    require_gzip_member(bytes, source)?;
    let mut decoder = GzDecoder::new(bytes);
    let mut out = vec![];
    decoder.read_to_end(&mut out).map_err(|error| {
        anyhow::anyhow!("webworker image: {source} is a corrupt gzip member: {error}")
    })?;
    Ok(out)
}

/// Compress deterministically at level 9 and mark the gzip OS byte unknown, matching Node output
/// after the TypeScript packer's normalization.
pub fn compress_image(archive: &[u8]) -> anyhow::Result<Vec<u8>> {
    let mut encoder = GzEncoder::new(vec![], Compression::new(9));
    encoder.write_all(archive)?;
    let mut compressed = encoder.finish()?;
    if compressed.len() > 9 {
        compressed[9] = 255;
    }
    Ok(compressed)
}
