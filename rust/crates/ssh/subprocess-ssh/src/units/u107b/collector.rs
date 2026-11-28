use std::sync::{Arc, Mutex};

use super::{Error, OutputSnapshot, Result, SubprocessOutputRead};

#[derive(Debug, Default)]
struct State {
    tail: Vec<u8>,
    total_bytes: u64,
    finalized: bool,
    spill_path: Option<String>,
}

/// Offset-based collected-output reader fed by authoritative remote snapshots.
///
/// The SSH helper owns raw collection and spill files. This side validates the
/// snapshots' whole-stream coordinates and exposes the same cursor-independent
/// reads as the TypeScript provider.
#[derive(Clone)]
pub struct RemoteCollectedOutput {
    max_bytes: u64,
    state: Arc<Mutex<State>>,
}

impl RemoteCollectedOutput {
    pub fn new(max_bytes: u64) -> Self {
        Self {
            max_bytes,
            state: Arc::new(Mutex::new(State::default())),
        }
    }

    pub fn update(&self, snapshot: &OutputSnapshot, final_snapshot: bool) -> Result<()> {
        let bytes = decode_base64(&snapshot.tail_base64)
            .ok_or_else(|| Error::protocol("invalid output snapshot: tail must be valid base64"))?;
        if bytes.len() as u64 > self.max_bytes || snapshot.total_bytes < bytes.len() as u64 {
            return Err(Error::new(
                "SSH helper returned invalid collected output coordinates",
            ));
        }
        let mut state = self.state.lock().expect("collector poisoned");
        if state.finalized {
            return Ok(());
        }
        if snapshot.total_bytes < state.total_bytes {
            return Err(Error::new("SSH helper rewound collected output"));
        }
        state.finalized = final_snapshot;
        state.tail = bytes;
        state.total_bytes = snapshot.total_bytes;
        Ok(())
    }

    pub fn set_spill_path(&self, path: Option<String>) {
        self.state.lock().expect("collector poisoned").spill_path = path;
    }

    pub fn read_from(&self, from_byte: u64) -> SubprocessOutputRead {
        let state = self.state.lock().expect("collector poisoned");
        let retained = state.tail.len() as u64;
        let window_start = state.total_bytes.saturating_sub(retained);
        let lossy = from_byte < window_start;
        let bytes = if lossy {
            state.tail.clone()
        } else {
            let index = from_byte.saturating_sub(window_start).min(retained) as usize;
            state.tail[index..].to_vec()
        };
        SubprocessOutputRead {
            text: String::from_utf8_lossy(&bytes).into_owned(),
            next_offset: state.total_bytes,
            lossy,
            spill_path: state.spill_path.clone(),
        }
    }
}

/// Strict standard base64 with canonical padding, matching the helper
/// protocol schema without adding another crate dependency to this unit.
fn decode_base64(input: &str) -> Option<Vec<u8>> {
    fn value(byte: u8) -> Option<u32> {
        match byte {
            b'A'..=b'Z' => Some((byte - b'A') as u32),
            b'a'..=b'z' => Some((byte - b'a' + 26) as u32),
            b'0'..=b'9' => Some((byte - b'0' + 52) as u32),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }

    if input.len() % 4 != 0 {
        return None;
    }
    let bytes = input.as_bytes();
    let padding = bytes.iter().rev().take_while(|byte| **byte == b'=').count();
    if padding > 2 || bytes[..bytes.len().saturating_sub(padding)].contains(&b'=') {
        return None;
    }
    let mut output = Vec::with_capacity(input.len() / 4 * 3);
    for (chunk_index, chunk) in bytes.chunks(4).enumerate() {
        let last = chunk_index == bytes.len() / 4 - 1;
        let chunk_padding = chunk.iter().filter(|byte| **byte == b'=').count();
        if chunk_padding > 0 && (!last || chunk_padding != padding) {
            return None;
        }
        let mut values = [0_u32; 4];
        for (index, byte) in chunk.iter().enumerate() {
            values[index] = if *byte == b'=' { 0 } else { value(*byte)? };
        }
        let combined = (values[0] << 18) | (values[1] << 12) | (values[2] << 6) | values[3];
        output.push((combined >> 16) as u8);
        if chunk_padding < 2 {
            output.push((combined >> 8) as u8);
        }
        if chunk_padding < 1 {
            output.push(combined as u8);
        }
    }
    Some(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_coordinates_and_reads_whole_stream_offsets() {
        let collector = RemoteCollectedOutput::new(4);
        collector
            .update(
                &OutputSnapshot {
                    tail_base64: "YmNkZQ==".to_owned(),
                    total_bytes: 5,
                },
                false,
            )
            .unwrap();
        let read = collector.read_from(0);
        assert_eq!(read.text, "bcde");
        assert_eq!(read.next_offset, 5);
        assert!(read.lossy);
        assert_eq!(collector.read_from(4).text, "e");
        assert!(!collector.read_from(4).lossy);
        assert!(collector.read_from(99).text.is_empty());
    }
}
