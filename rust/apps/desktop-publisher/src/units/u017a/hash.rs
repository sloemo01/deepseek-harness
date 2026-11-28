use std::path::Path;

use base64::Engine as _;
use dsh_prelude::anyhow::{Context, Result};
use dsh_prelude::tokio::io::AsyncReadExt;
use sha2::Digest as _;

use crate::units::u017a::types::DesktopObjectDigest;

pub fn base64_encode(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

pub fn sha512_base64(bytes: &[u8]) -> String {
    let mut hash = sha2::Sha512::new();
    hash.update(bytes);
    base64_encode(&hash.finalize())
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hash = sha2::Sha256::new();
    hash.update(bytes);
    hex_encode(&hash.finalize())
}

pub fn md5_base64(bytes: &[u8]) -> String {
    let mut hash = md5::Md5::new();
    md5::Digest::update(&mut hash, bytes);
    base64_encode(&md5::Digest::finalize(hash))
}

pub fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut output = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        output.push(HEX[(byte >> 4) as usize] as char);
        output.push(HEX[(byte & 0x0f) as usize] as char);
    }
    output
}

/// Stream a regular file once and return its byte length plus SHA-512.
pub async fn fingerprint_file(path: impl AsRef<Path>) -> Result<DesktopObjectDigest> {
    let path = path.as_ref();
    let mut file = dsh_prelude::tokio::fs::File::open(path)
        .await
        .with_context(|| format!("open {}", path.display()))?;
    let mut hash = sha2::Sha512::new();
    let mut size = 0_u64;
    let mut buffer = vec![0_u8; 1024 * 1024];
    loop {
        let count = file.read(&mut buffer).await?;
        if count == 0 {
            break;
        }
        hash.update(&buffer[..count]);
        size += count as u64;
    }
    Ok(DesktopObjectDigest {
        size,
        sha512: base64_encode(&hash.finalize()),
    })
}

/// Stream a regular file once and return byte length, SHA-512 and MD5.
pub async fn fingerprint_file_with_md5(
    path: impl AsRef<Path>,
) -> Result<(DesktopObjectDigest, String)> {
    let path = path.as_ref();
    let mut file = dsh_prelude::tokio::fs::File::open(path)
        .await
        .with_context(|| format!("open {}", path.display()))?;
    let mut sha512 = sha2::Sha512::new();
    let mut md5_hash = md5::Md5::new();
    let mut size = 0_u64;
    let mut buffer = vec![0_u8; 1024 * 1024];
    loop {
        let count = file.read(&mut buffer).await?;
        if count == 0 {
            break;
        }
        sha512.update(&buffer[..count]);
        md5::Digest::update(&mut md5_hash, &buffer[..count]);
        size += count as u64;
    }
    Ok((
        DesktopObjectDigest {
            size,
            sha512: base64_encode(&sha512.finalize()),
        },
        base64_encode(&md5::Digest::finalize(md5_hash)),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashes_match_node_vectors() {
        assert_eq!(
            sha512_base64(b""),
            "z4PhNX7vuL3xVChQ1m2AB9Yg5AULVxXcg/SpIdNs6c5H0NE8XYXysP+DGNKHfuwvY7kxvUdBeoGlODJ6+SfaPg=="
        );
        assert_eq!(md5_base64(b""), "1B2M2Y8AsgTpgAmY7PhCfg==");
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }
}
