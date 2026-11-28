//! Whole-file captures around file-tool edits.
//!
//! Ported from `packages/deliverables/workspace-changes/src/capture.ts`.

use std::io::ErrorKind;
use std::path::Path;

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::tokio;
use tokio::io::AsyncReadExt;

/// Bytes git inspects for a NUL byte before treating content as binary.
const BINARY_PROBE_BYTES: usize = 8000;

/// One captured side of a path.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", tag = "kind", rename_all = "lowercase")]
pub enum Capture {
    /// No file at the path.
    Absent,
    /// A regular file larger than the configured cap; its content is not stored.
    Oversized,
    /// A stored copy, named by the SHA-1 of its bytes.
    File { file: String, binary: bool },
}

fn sha1_hex(bytes: &[u8]) -> String {
    let mut state = [
        0x6745_2301u32,
        0xefcd_ab89,
        0x98ba_dcfe,
        0x1032_5476,
        0xc3d2_e1f0,
    ];
    let bit_len = (bytes.len() as u64).wrapping_mul(8);
    let mut padded = bytes.to_vec();
    padded.push(0x80);
    while padded.len() % 64 != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in padded.chunks_exact(64) {
        let mut words = [0u32; 80];
        for (index, word) in chunk.chunks_exact(4).take(16).enumerate() {
            words[index] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for index in 16..80 {
            words[index] =
                (words[index - 3] ^ words[index - 8] ^ words[index - 14] ^ words[index - 16])
                    .rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = state;
        for (index, word) in words.iter().copied().enumerate() {
            let (f, k) = match index {
                0..=19 => ((b & c) | ((!b) & d), 0x5a82_7999),
                20..=39 => (b ^ c ^ d, 0x6ed9_eba1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8f1b_bcdc),
                _ => (b ^ c ^ d, 0xca62_c1d6),
            };
            let next = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(word);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = next;
        }
        state[0] = state[0].wrapping_add(a);
        state[1] = state[1].wrapping_add(b);
        state[2] = state[2].wrapping_add(c);
        state[3] = state[3].wrapping_add(d);
        state[4] = state[4].wrapping_add(e);
    }

    let mut hex = String::with_capacity(40);
    for word in state {
        hex.push_str(&format!("{word:08x}"));
    }
    hex
}

/// Store the current content of one path.
///
/// At most `max_bytes + 1` bytes are read. The byte cap is inclusive.
pub async fn capture_file(
    absolute: &str,
    directory: &str,
    max_bytes: usize,
) -> std::io::Result<Option<Capture>> {
    let mut handle = match tokio::fs::File::open(absolute).await {
        Ok(handle) => handle,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Some(Capture::Absent)),
        Err(error) => return Err(error),
    };
    let bytes = {
        if !handle.metadata().await?.is_file() {
            return Ok(None);
        }
        let mut bytes = Vec::with_capacity(max_bytes.saturating_add(1));
        let mut chunk = vec![0u8; max_bytes.saturating_add(1)];
        let mut length = 0usize;
        while length < chunk.len() {
            let read = handle.read(&mut chunk[length..]).await?;
            if read == 0 {
                break;
            }
            length += read;
        }
        if length > max_bytes {
            return Ok(Some(Capture::Oversized));
        }
        chunk.truncate(length);
        bytes.append(&mut chunk);
        bytes
    };

    let file = Path::new(directory)
        .join(sha1_hex(&bytes))
        .to_string_lossy()
        .into_owned();
    tokio::fs::create_dir_all(directory).await?;
    match tokio::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&file)
        .await
    {
        Ok(mut output) => {
            use tokio::io::AsyncWriteExt;
            output.write_all(&bytes).await?;
        }
        Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error),
    }
    Ok(Some(Capture::File {
        file,
        binary: bytes.iter().take(BINARY_PROBE_BYTES).any(|byte| *byte == 0),
    }))
}

/// Whether two captures are known to hold the same content.
pub fn same_capture(a: &Capture, b: &Capture) -> bool {
    if matches!(a, Capture::Absent) || matches!(b, Capture::Absent) {
        return matches!(a, Capture::Absent) && matches!(b, Capture::Absent);
    }
    matches!(
        (a, b),
        (Capture::File { file: left, .. }, Capture::File { file: right, .. }) if left == right
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha1_matches_standard_vectors() {
        assert_eq!(sha1_hex(b""), "da39a3ee5e6b4b0d3255bfef95601890afd80709");
        assert_eq!(sha1_hex(b"abc"), "a9993e364706816aba3e25717850c26c9cd0d89d");
    }

    #[tokio::test]
    async fn captures_content_once_and_classifies_edges() {
        let root =
            std::env::temp_dir().join(format!("dsh-capture-test-{}-{}", std::process::id(), 1));
        let _ = tokio::fs::remove_dir_all(&root).await;
        tokio::fs::create_dir_all(&root).await.unwrap();
        let root = root.to_string_lossy().into_owned();
        let store = format!("{root}/captures");
        tokio::fs::write(format!("{root}/a.txt"), b"one\ntwo\n")
            .await
            .unwrap();
        tokio::fs::write(format!("{root}/same.txt"), b"one\ntwo\n")
            .await
            .unwrap();
        tokio::fs::write(format!("{root}/big.txt"), vec![b'x'; 17])
            .await
            .unwrap();
        tokio::fs::write(format!("{root}/bin.dat"), [65, 0, 66])
            .await
            .unwrap();
        tokio::fs::create_dir(format!("{root}/dir")).await.unwrap();

        let a = capture_file(&format!("{root}/a.txt"), &store, 16)
            .await
            .unwrap()
            .unwrap();
        let same = capture_file(&format!("{root}/same.txt"), &store, 16)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(a, same);
        assert!(matches!(a, Capture::File { binary: false, .. }));
        let mut entries = tokio::fs::read_dir(&store).await.unwrap();
        let mut entry_count = 0;
        while entries.next_entry().await.unwrap().is_some() {
            entry_count += 1;
        }
        assert_eq!(entry_count, 1);
        assert_eq!(
            capture_file(&format!("{root}/big.txt"), &store, 16)
                .await
                .unwrap(),
            Some(Capture::Oversized)
        );
        assert_eq!(
            capture_file(&format!("{root}/missing.txt"), &store, 16)
                .await
                .unwrap(),
            Some(Capture::Absent)
        );
        assert!(matches!(
            capture_file(&format!("{root}/bin.dat"), &store, 16)
                .await
                .unwrap(),
            Some(Capture::File { binary: true, .. })
        ));
        assert_eq!(
            capture_file(&format!("{root}/dir"), &store, 16)
                .await
                .unwrap(),
            None
        );
        tokio::fs::write(format!("{root}/edge.txt"), vec![b'y'; 16])
            .await
            .unwrap();
        assert!(matches!(
            capture_file(&format!("{root}/edge.txt"), &store, 16)
                .await
                .unwrap(),
            Some(Capture::File { .. })
        ));
        assert!(same_capture(&Capture::Absent, &Capture::Absent));
        assert!(!same_capture(&Capture::Absent, &Capture::Oversized));
        assert!(!same_capture(&Capture::Oversized, &Capture::Oversized));
        let _ = tokio::fs::remove_dir_all(&root).await;
    }
}
