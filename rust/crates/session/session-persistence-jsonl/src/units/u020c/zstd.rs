//! Zstandard concatenated-frame primitives for JSONL session artifacts.
//!
//! Ports `zstd.ts`, `zstd-public-decoder.ts`, and the behavior of
//! `zstd-private-decoder.ts`. The TypeScript private decoder exists because
//! Node exposes only a one-shot public synchronous API; Rust can safely reuse
//! a `zstd` decompression context directly, so the "private" implementation
//! here is a supported native reusable-context decoder with the same lifecycle
//! and externally visible validation behavior.

use std::error::Error;
use std::fmt::{Display, Formatter};
use std::io::Write;

/// Byte range occupied by one structurally complete Zstandard frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ZstdFrameRange {
    /// Inclusive frame start.
    pub start: usize,
    /// Exclusive frame end.
    pub end: usize,
}

/// Structural scan result for a concatenated Zstandard stream.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ZstdFrameScan {
    /// Complete frames in file order.
    pub frames: Vec<ZstdFrameRange>,
    /// Start of an incomplete final frame, when EOF interrupts one.
    pub torn_start: Option<usize>,
}

/// Error raised by Zstandard structural scanning or validation.
#[derive(Debug)]
pub struct ZstdError {
    message: String,
    source: Option<Box<dyn Error + Send + Sync + 'static>>,
}

impl ZstdError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            source: None,
        }
    }

    pub fn with_source(
        message: impl Into<String>,
        source: impl Error + Send + Sync + 'static,
    ) -> Self {
        Self {
            message: message.into(),
            source: Some(Box::new(source)),
        }
    }

    pub fn message(&self) -> &str {
        &self.message
    }
}

impl Display for ZstdError {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl Error for ZstdError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        self.source
            .as_deref()
            .map(|source| source as &(dyn Error + 'static))
    }
}

const ZSTD_MAGIC: u32 = 0xFD2F_B528;
const DECODE_CHUNK_SIZE: usize = 1024 * 1024;

#[inline]
fn read_u32_le(buffer: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes([
        buffer[offset],
        buffer[offset + 1],
        buffer[offset + 2],
        buffer[offset + 3],
    ])
}

#[inline]
fn read_u24_le(buffer: &[u8], offset: usize) -> u32 {
    u32::from(buffer[offset])
        | (u32::from(buffer[offset + 1]) << 8)
        | (u32::from(buffer[offset + 2]) << 16)
}

/// Locate complete frames without decompressing their blocks. Invalid complete
/// structure rejects; EOF inside the final frame returns its start for repair.
pub fn scan_zstd_frames(
    buffer: &[u8],
    max_frames: Option<usize>,
) -> Result<ZstdFrameScan, ZstdError> {
    let max_frames = max_frames.unwrap_or(usize::MAX);
    let mut frames = Vec::new();
    let mut offset = 0usize;

    while offset < buffer.len() {
        let start = offset;
        if buffer.len() - offset < 4 {
            return Ok(ZstdFrameScan {
                frames,
                torn_start: Some(start),
            });
        }
        if read_u32_le(buffer, offset) != ZSTD_MAGIC {
            return Err(ZstdError::new(format!(
                "corrupt Zstandard session log: invalid frame magic at byte {offset}"
            )));
        }
        offset += 4;

        if offset == buffer.len() {
            return Ok(ZstdFrameScan {
                frames,
                torn_start: Some(start),
            });
        }
        let descriptor = buffer[offset];
        offset += 1;
        if (descriptor & 0x18) != 0 {
            return Err(ZstdError::new(format!(
                "corrupt Zstandard session log: reserved frame-header bit at byte {}",
                offset - 1
            )));
        }

        let content_size_flag = descriptor >> 6;
        let single_segment = (descriptor & 0x20) != 0;
        let checksum = (descriptor & 0x04) != 0;
        let dictionary_flag = descriptor & 0x03;
        let dictionary_bytes = if dictionary_flag == 3 {
            4usize
        } else {
            usize::from(dictionary_flag)
        };
        let content_size_bytes = if content_size_flag == 0 {
            usize::from(single_segment)
        } else {
            1usize << content_size_flag
        };
        let remaining_header_bytes =
            usize::from(!single_segment) + dictionary_bytes + content_size_bytes;
        if buffer.len() - offset < remaining_header_bytes {
            return Ok(ZstdFrameScan {
                frames,
                torn_start: Some(start),
            });
        }
        offset += remaining_header_bytes;

        loop {
            if buffer.len() - offset < 3 {
                return Ok(ZstdFrameScan {
                    frames,
                    torn_start: Some(start),
                });
            }
            let block_header = read_u24_le(buffer, offset);
            offset += 3;
            let last_block = (block_header & 1) != 0;
            let block_type = (block_header >> 1) & 0x03;
            let block_size = usize::try_from(block_header >> 3).unwrap_or(usize::MAX);
            if block_type == 0x03 {
                return Err(ZstdError::new(format!(
                    "corrupt Zstandard session log: reserved block type at byte {}",
                    offset - 3
                )));
            }
            let payload_bytes = if block_type == 0x01 { 1 } else { block_size };
            if buffer.len() - offset < payload_bytes {
                return Ok(ZstdFrameScan {
                    frames,
                    torn_start: Some(start),
                });
            }
            offset += payload_bytes;
            if last_block {
                break;
            }
        }

        if checksum {
            if buffer.len() - offset < 4 {
                return Ok(ZstdFrameScan {
                    frames,
                    torn_start: Some(start),
                });
            }
            offset += 4;
        }
        frames.push(ZstdFrameRange { start, end: offset });
        if frames.len() == max_frames {
            return Ok(ZstdFrameScan {
                frames,
                torn_start: None,
            });
        }
    }

    Ok(ZstdFrameScan {
        frames,
        torn_start: None,
    })
}

/// Compress one independently decodable, checksummed Zstandard frame.
pub async fn compress_zstd_frame(input: impl AsRef<[u8]>) -> Result<Vec<u8>, ZstdError> {
    let input = input.as_ref().to_vec();
    tokio::task::spawn_blocking(move || compress_zstd_frame_sync(&input))
        .await
        .map_err(|err| ZstdError::new(format!("Zstandard compression task failed: {err}")))?
}

/// Synchronous form of [`compress_zstd_frame`].
pub fn compress_zstd_frame_sync(input: &[u8]) -> Result<Vec<u8>, ZstdError> {
    let mut encoder = zstd::stream::write::Encoder::new(Vec::new(), 3)
        .map_err(|err| ZstdError::new(format!("cannot create Zstandard compressor: {err}")))?;
    encoder
        .include_checksum(true)
        .map_err(|err| ZstdError::new(format!("cannot enable Zstandard checksum: {err}")))?;
    encoder
        .write_all(input)
        .map_err(|err| ZstdError::new(format!("cannot compress Zstandard frame: {err}")))?;
    encoder
        .finish()
        .map_err(|err| ZstdError::new(format!("cannot finish Zstandard frame: {err}")))
}

/// Decompress one complete frame and validate its checksum.
pub async fn decompress_zstd_frame(input: impl AsRef<[u8]>) -> Result<Vec<u8>, ZstdError> {
    let input = input.as_ref().to_vec();
    tokio::task::spawn_blocking(move || decompress_zstd_frame_sync(&input))
        .await
        .map_err(|err| ZstdError::new(format!("Zstandard decompression task failed: {err}")))?
}

/// Synchronous form of [`decompress_zstd_frame`].
pub fn decompress_zstd_frame_sync(input: &[u8]) -> Result<Vec<u8>, ZstdError> {
    zstd::stream::decode_all(input)
        .map_err(|err| ZstdError::new(format!("Zstandard frame failed validation: {err}")))
}

fn stream_decode(
    context: &mut zstd::stream::raw::Decoder<'_>,
    input: &[u8],
    allow_incomplete: bool,
) -> Result<Vec<u8>, ZstdError> {
    use zstd::stream::raw::Operation;

    context
        .reinit()
        .map_err(|err| ZstdError::new(format!("cannot reset Zstandard decoder: {err}")))?;
    let mut input_buffer = zstd::stream::raw::InBuffer::around(input);
    let mut plaintext = Vec::new();

    loop {
        let input_before = input_buffer.pos();
        let output_before = plaintext.len();
        let mut chunk = vec![0u8; DECODE_CHUNK_SIZE];
        let hint = {
            let mut output_buffer = zstd::stream::raw::OutBuffer::around(&mut chunk);
            match context.run(&mut input_buffer, &mut output_buffer) {
                Ok(hint) => {
                    let produced = output_buffer.pos();
                    plaintext.extend_from_slice(&chunk[..produced]);
                    hint
                }
                Err(err) => {
                    return Err(ZstdError::new(format!(
                        "Zstandard frame failed validation: {err}"
                    )));
                }
            }
        };

        if hint == 0 {
            if input_buffer.pos() != input.len() {
                return Err(ZstdError::new(
                    "Zstandard frame decoder left trailing input",
                ));
            }
            return Ok(plaintext);
        }
        let progress = input_buffer.pos() != input_before || plaintext.len() != output_before;
        if !progress {
            if allow_incomplete {
                return Ok(plaintext);
            }
            return Err(ZstdError::new(
                "Zstandard frame failed validation: incomplete frame",
            ));
        }
        if input_buffer.pos() == input.len() {
            // ZSTD may already have emitted every byte available from this
            // incomplete input. One more no-progress iteration is enough to
            // establish that EOF, not a structural error, ended the frame.
            if plaintext.len() == output_before {
                if allow_incomplete {
                    return Ok(plaintext);
                }
                return Err(ZstdError::new(
                    "Zstandard frame failed validation: incomplete frame",
                ));
            }
        }
    }
}

/// Recover available plaintext from a structurally incomplete final frame.
/// Callers must establish the torn frame boundary before using this helper.
pub async fn decompress_zstd_prefix(input: impl AsRef<[u8]>) -> Result<Vec<u8>, ZstdError> {
    let input = input.as_ref().to_vec();
    tokio::task::spawn_blocking(move || {
        let mut context = zstd::stream::raw::Decoder::new()
            .map_err(|err| ZstdError::new(format!("cannot create Zstandard decoder: {err}")))?;
        stream_decode(&mut context, &input, true)
    })
    .await
    .map_err(|err| ZstdError::new(format!("Zstandard prefix task failed: {err}")))?
}

/// Common lifecycle for interchangeable synchronous multi-frame decoders.
pub trait ZstdFrameDecoder {
    /// Decode and checksum complete frames in source order.
    fn decode(
        &mut self,
        source: &[u8],
        frames: &[ZstdFrameRange],
    ) -> Result<Vec<Vec<u8>>, ZstdError>;

    /// Release decoder-owned resources; repeated calls are harmless.
    fn close(&mut self);
}

/// Multi-frame adapter built exclusively from the supported one-shot API.
#[derive(Debug, Default)]
pub struct PublicZstdFrameDecoder {
    started: bool,
    closed: bool,
}

impl PublicZstdFrameDecoder {
    pub fn new() -> Self {
        Self::default()
    }
}

impl ZstdFrameDecoder for PublicZstdFrameDecoder {
    fn decode(
        &mut self,
        source: &[u8],
        frames: &[ZstdFrameRange],
    ) -> Result<Vec<Vec<u8>>, ZstdError> {
        if self.started {
            return Err(ZstdError::new(
                "Zstandard frame decoder was already started",
            ));
        }
        if self.closed {
            return Err(ZstdError::new(
                "cannot start a closed Zstandard frame decoder",
            ));
        }
        self.started = true;
        let result = (|| {
            let mut decoded = Vec::with_capacity(frames.len());
            for frame in frames {
                let slice = source.get(frame.start..frame.end).ok_or_else(|| {
                    ZstdError::new("Zstandard frame range lies outside its source")
                })?;
                let plaintext = decompress_zstd_frame_sync(slice).map_err(|err| {
                    ZstdError::with_source(
                        format!(
                            "corrupt Zstandard session log: frame at byte {} failed validation",
                            frame.start
                        ),
                        err,
                    )
                })?;
                decoded.push(plaintext);
            }
            Ok(decoded)
        })();
        self.close();
        result
    }

    fn close(&mut self) {
        self.closed = true;
    }
}

/// Reusable native decoder corresponding to the TypeScript Node-private
/// optimization. Unlike the Node adapter this uses only the supported Rust
/// `zstd-safe` streaming API; the name is retained for migration parity.
pub struct NodePrivateZstdFrameDecoder {
    context: zstd::stream::raw::Decoder<'static>,
    started: bool,
    closed: bool,
}

impl std::fmt::Debug for NodePrivateZstdFrameDecoder {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NodePrivateZstdFrameDecoder")
            .field("started", &self.started)
            .field("closed", &self.closed)
            .finish_non_exhaustive()
    }
}

impl NodePrivateZstdFrameDecoder {
    /// Create the optimized native decoder.
    pub fn create() -> Option<Self> {
        let context = zstd::stream::raw::Decoder::new().ok()?;
        Some(Self {
            context,
            started: false,
            closed: false,
        })
    }
}

impl ZstdFrameDecoder for NodePrivateZstdFrameDecoder {
    fn decode(
        &mut self,
        source: &[u8],
        frames: &[ZstdFrameRange],
    ) -> Result<Vec<Vec<u8>>, ZstdError> {
        if self.started {
            return Err(ZstdError::new(
                "Zstandard frame decoder was already started",
            ));
        }
        if self.closed {
            return Err(ZstdError::new(
                "cannot start a closed Zstandard frame decoder",
            ));
        }
        self.started = true;
        let result = (|| {
            let mut decoded = Vec::with_capacity(frames.len());
            for frame in frames {
                let slice = source.get(frame.start..frame.end).ok_or_else(|| {
                    ZstdError::new("Zstandard frame range lies outside its source")
                })?;
                let plaintext = stream_decode(&mut self.context, slice, false).map_err(|err| {
                    ZstdError::with_source(
                        format!(
                            "corrupt Zstandard session log: frame at byte {} failed validation",
                            frame.start
                        ),
                        err,
                    )
                })?;
                decoded.push(plaintext);
            }
            Ok(decoded)
        })();
        self.close();
        result
    }

    fn close(&mut self) {
        if self.closed {
            return;
        }
        self.closed = true;
        use zstd::stream::raw::Operation;

        let _ = self.context.reinit();
    }
}

/// Decoder implementation selected by [`create_zstd_frame_decoder`].
pub enum SelectedZstdFrameDecoder {
    Native(NodePrivateZstdFrameDecoder),
    Public(PublicZstdFrameDecoder),
}

impl ZstdFrameDecoder for SelectedZstdFrameDecoder {
    fn decode(
        &mut self,
        source: &[u8],
        frames: &[ZstdFrameRange],
    ) -> Result<Vec<Vec<u8>>, ZstdError> {
        match self {
            Self::Native(decoder) => decoder.decode(source, frames),
            Self::Public(decoder) => decoder.decode(source, frames),
        }
    }

    fn close(&mut self) {
        match self {
            Self::Native(decoder) => decoder.close(),
            Self::Public(decoder) => decoder.close(),
        }
    }
}

/// Select the reusable native decoder, falling back to the public one-shot
/// adapter if native context creation ever becomes unavailable.
pub fn create_zstd_frame_decoder() -> SelectedZstdFrameDecoder {
    match NodePrivateZstdFrameDecoder::create() {
        Some(decoder) => SelectedZstdFrameDecoder::Native(decoder),
        None => SelectedZstdFrameDecoder::Public(PublicZstdFrameDecoder::new()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn empty_structural_frame(descriptor: u8) -> Vec<u8> {
        let content_size_flag = descriptor >> 6;
        let single_segment = (descriptor & 0x20) != 0;
        let dictionary_bytes = match descriptor & 0x03 {
            3 => 4,
            value => usize::from(value),
        };
        let content_size_bytes = if content_size_flag == 0 {
            usize::from(single_segment)
        } else {
            1usize << content_size_flag
        };
        let variable_len = usize::from(!single_segment) + dictionary_bytes + content_size_bytes;
        let mut frame = ZSTD_MAGIC.to_le_bytes().to_vec();
        frame.push(descriptor);
        frame.extend(std::iter::repeat_n(0, variable_len));
        frame.extend_from_slice(&[1, 0, 0]);
        if (descriptor & 0x04) != 0 {
            frame.extend_from_slice(&[0, 0, 0, 0]);
        }
        frame
    }

    #[tokio::test]
    async fn scans_concatenated_checksum_frames_and_decodes_both_ways() {
        let first = compress_zstd_frame("header\n").await.unwrap();
        let second = compress_zstd_frame("event\n").await.unwrap();
        assert_ne!(first[4] & 0x04, 0);
        let mut stream = first.clone();
        stream.extend_from_slice(&second);
        let scan = scan_zstd_frames(&stream, None).unwrap();
        assert_eq!(scan.torn_start, None);
        assert_eq!(scan.frames.len(), 2);
        assert_eq!(scan.frames[0].end, first.len());
        assert_eq!(scan.frames[1].end, stream.len());
        assert_eq!(decompress_zstd_frame(&first).await.unwrap(), b"header\n");

        let mut public = PublicZstdFrameDecoder::new();
        let public_plain = public.decode(&stream, &scan.frames).unwrap();
        assert_eq!(public_plain.concat(), b"header\nevent\n");

        let mut native = NodePrivateZstdFrameDecoder::create().unwrap();
        let native_plain = native.decode(&stream, &scan.frames).unwrap();
        assert_eq!(native_plain.concat(), b"header\nevent\n");
    }

    #[test]
    fn structural_scan_distinguishes_torn_and_invalid() {
        assert_eq!(scan_zstd_frames(&[], None).unwrap().frames, vec![]);
        assert_eq!(
            scan_zstd_frames(&ZSTD_MAGIC.to_le_bytes()[..2], None)
                .unwrap()
                .torn_start,
            Some(0)
        );
        assert!(scan_zstd_frames(&[0, 0, 0, 0], None).is_err());
        for descriptor in [0x00, 0x21, 0x42, 0x83, 0xE3] {
            let frame = empty_structural_frame(descriptor);
            let scan = scan_zstd_frames(&frame, None).unwrap();
            assert_eq!(
                scan.frames,
                vec![ZstdFrameRange {
                    start: 0,
                    end: frame.len()
                }]
            );
        }
    }

    #[tokio::test]
    async fn checksum_corruption_uses_frame_context() {
        let mut frame = compress_zstd_frame("frame\n").await.unwrap();
        let last = frame.len() - 1;
        frame[last] ^= 0xff;
        let ranges = [ZstdFrameRange {
            start: 0,
            end: frame.len(),
        }];
        let mut decoder = PublicZstdFrameDecoder::new();
        let err = decoder.decode(&frame, &ranges).unwrap_err();
        assert!(err.message().contains("frame at byte 0 failed validation"));
    }
}
