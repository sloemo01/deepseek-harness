//! SQLite frame encoding (`FRAME_CODEC_UTF8 = 0`, `FRAME_CODEC_ZSTD = 1`).
//!
//! Matches `packages/session/session-persistence-sqlite/src/frame.ts`: stores
//! codec 1 ONLY when the compressed frame is strictly smaller than UTF-8.

use dsh_session_session_persistence::SessionPersistenceError;
use serde::{Deserialize, Serialize};

/// Stored `frames.codec` for UTF-8 JSON lines.
pub const FRAME_CODEC_UTF8: i32 = 0;
/// Stored `frames.codec` for one Zstandard frame of UTF-8 JSON lines.
pub const FRAME_CODEC_ZSTD: i32 = 1;
/// Default Zstandard compression level for stored frames.
pub const FRAME_ZSTD_LEVEL: i32 = 3;

/// Physical frame encoding selected by the backend's compression configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FrameCompression {
    Zstd,
    None,
}

/// One encoded frame ready to insert into SQLite `frames`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncodedFrame {
    pub codec: i32,
    pub bytes: Vec<u8>,
    pub count: usize,
}

/// Pluggable Zstandard codec for SQLite frames.
pub trait ZstdFrameCodec: Send + Sync {
    fn compress(&self, utf8: &[u8], level: i32) -> Result<Vec<u8>, String>;
    fn decompress(&self, compressed: &[u8]) -> Result<Vec<u8>, String>;
}

/// Encode a batch of single-line event JSON texts into a SQLite frame.
///
/// Uses `FRAME_CODEC_ZSTD` only when `compression == FrameCompression::Zstd`,
/// a `ZstdFrameCodec` is provided, and the compressed payload is strictly
/// smaller than the raw UTF-8 bytes.
pub fn encode_frame(
    lines: &[String],
    compression: FrameCompression,
    zstd: Option<&dyn ZstdFrameCodec>,
) -> Result<EncodedFrame, SessionPersistenceError> {
    let utf8 = lines.join("\n").into_bytes();
    if compression == FrameCompression::Zstd
        && let Some(codec) = zstd
    {
        let compressed = codec.compress(&utf8, FRAME_ZSTD_LEVEL).map_err(|err| {
            SessionPersistenceError::storage("SESSION_STORAGE_FRAME_COMPRESS", err)
        })?;
        if compressed.len() < utf8.len() {
            return Ok(EncodedFrame {
                codec: FRAME_CODEC_ZSTD,
                bytes: compressed,
                count: lines.len(),
            });
        }
    }
    Ok(EncodedFrame {
        codec: FRAME_CODEC_UTF8,
        bytes: utf8,
        count: lines.len(),
    })
}

/// Decode one stored SQLite frame back into its single-line event JSON texts.
pub fn decode_frame(
    codec: i32,
    bytes: &[u8],
    zstd: Option<&dyn ZstdFrameCodec>,
) -> Result<Vec<String>, SessionPersistenceError> {
    let utf8_bytes = match codec {
        FRAME_CODEC_UTF8 => bytes.to_vec(),
        FRAME_CODEC_ZSTD => {
            let Some(zstd_codec) = zstd else {
                return Err(SessionPersistenceError::storage(
                    "SESSION_STORAGE_ZSTD_UNAVAILABLE",
                    "cannot decode zstd frame without a ZstdFrameCodec",
                ));
            };
            zstd_codec.decompress(bytes).map_err(|err| {
                SessionPersistenceError::corruption(format!("zstd frame decode failed: {err}"))
            })?
        }
        other => {
            return Err(SessionPersistenceError::corruption(format!(
                "unknown SQLite frame codec {other}"
            )));
        }
    };
    let text = String::from_utf8(utf8_bytes).map_err(|err| {
        SessionPersistenceError::corruption(format!("SQLite frame is not valid UTF-8: {err}"))
    })?;
    Ok(text.split('\n').map(str::to_owned).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct MockZstd {
        shrink: bool,
    }

    impl ZstdFrameCodec for MockZstd {
        fn compress(&self, utf8: &[u8], _level: i32) -> Result<Vec<u8>, String> {
            if self.shrink && utf8.len() > 4 {
                Ok(vec![0x28, 0xB5, 0x2F, 0xFD])
            } else {
                let mut bigger = utf8.to_vec();
                bigger.push(0);
                Ok(bigger)
            }
        }

        fn decompress(&self, compressed: &[u8]) -> Result<Vec<u8>, String> {
            if compressed == [0x28, 0xB5, 0x2F, 0xFD] {
                Ok(b"{\"a\":1}\n{\"b\":2}".to_vec())
            } else {
                Err("bad mock frame".into())
            }
        }
    }

    #[test]
    fn falls_back_to_utf8_when_zstd_does_not_shrink_and_uses_zstd_when_smaller() {
        let lines = vec!["{\"a\":1}".into(), "{\"b\":2}".into()];
        let no_shrink = MockZstd { shrink: false };
        let f0 = encode_frame(&lines, FrameCompression::Zstd, Some(&no_shrink)).unwrap();
        assert_eq!(f0.codec, FRAME_CODEC_UTF8);
        assert_eq!(decode_frame(f0.codec, &f0.bytes, None).unwrap(), lines);

        let shrink = MockZstd { shrink: true };
        let f1 = encode_frame(&lines, FrameCompression::Zstd, Some(&shrink)).unwrap();
        assert_eq!(f1.codec, FRAME_CODEC_ZSTD);
        assert_eq!(
            decode_frame(f1.codec, &f1.bytes, Some(&shrink)).unwrap(),
            lines
        );
        assert!(matches!(
            decode_frame(99, &[], None),
            Err(SessionPersistenceError::Corruption { .. })
        ));
    }
}
