//! Content identity for workspace instruction duplicate suppression.
//!
//! Ported from `packages/context/agent-instructions/src/digest.ts`. SHA-1 is
//! implemented here because the workspace lockfile cannot gain new dependency
//! edges during unit-parallel migration; the algorithm is the published FIPS
//! 180-1 specification and matches `node:crypto` output byte for byte.

/// Minimal FIPS 180-1 SHA-1 over a byte slice, lowercase hex output.
fn sha1_hex(data: &[u8]) -> String {
    let mut state: [u32; 5] = [
        0x6745_2301,
        0xefcd_ab89,
        0x98ba_dcfe,
        0x1032_5476,
        0xc3d2_e1f0,
    ];
    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut message = data.to_vec();
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&bit_len.to_be_bytes());

    for block in message.chunks_exact(64) {
        let mut words = [0u32; 80];
        for (index, word) in words.iter_mut().enumerate().take(16) {
            *word = u32::from_be_bytes([
                block[index * 4],
                block[index * 4 + 1],
                block[index * 4 + 2],
                block[index * 4 + 3],
            ]);
        }
        for index in 16..80 {
            words[index] =
                (words[index - 3] ^ words[index - 8] ^ words[index - 14] ^ words[index - 16])
                    .rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = state;
        for (index, &word) in words.iter().enumerate() {
            let (f, k) = match index {
                0..=19 => ((b & c) | ((!b) & d), 0x5a82_7999u32),
                20..=39 => (b ^ c ^ d, 0x6ed9_eba1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8f1b_bcdc),
                _ => (b ^ c ^ d, 0xca62_c1d6),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(word);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        state[0] = state[0].wrapping_add(a);
        state[1] = state[1].wrapping_add(b);
        state[2] = state[2].wrapping_add(c);
        state[3] = state[3].wrapping_add(d);
        state[4] = state[4].wrapping_add(e);
    }

    let mut out = String::with_capacity(40);
    for word in state {
        for byte in word.to_be_bytes() {
            out.push_str(&format!("{byte:02x}"));
        }
    }
    out
}

/// Compute the content identity used across instruction loading and session state.
pub fn instruction_content_sha1(content: &str) -> String {
    sha1_hex(content.as_bytes())
}

/// Compute the whitespace-insensitive identity used for per-directory duplicate
/// suppression.
pub fn trimmed_instruction_digest(content: &str) -> String {
    instruction_content_sha1(content.trim())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_known_sha1_vectors() {
        assert_eq!(
            instruction_content_sha1(""),
            "da39a3ee5e6b4b0d3255bfef95601890afd80709"
        );
        assert_eq!(
            instruction_content_sha1("abc"),
            "a9993e364706816aba3e25717850c26c9cd0d89d"
        );
        assert_eq!(
            instruction_content_sha1("The quick brown fox jumps over the lazy dog"),
            "2fd4e1c67a2d28fced849ee1bb76e7391b93eb12"
        );
    }

    #[test]
    fn trimmed_digest_ignores_surrounding_whitespace() {
        assert_eq!(
            trimmed_instruction_digest("  rules\n"),
            trimmed_instruction_digest("rules")
        );
    }
}
