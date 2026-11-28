//! Lossless range encoding for JSONL `sourceEventSeqs` arrays.
//!
//! Matches `packages/core/session/src/seq-ranges.ts`.

use crate::ids::{MAX_SAFE_INTEGER, SessionSeq};
use dsh_prelude::{
    serde::{Deserialize, Serialize},
    serde_json::Value,
    thiserror,
};

/// A stored source sequence or inclusive consecutive range `[start, end]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum EncodedSeq {
    Single(u64),
    Range(u64, u64),
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SeqRangeError {
    #[error("sourceEventSeqs must be an array")]
    NotAnArray,
    #[error("sourceEventSeqs must contain non-negative safe integers")]
    InvalidSeq,
    #[error("sourceEventSeqs range entries must be [start, end] pairs")]
    InvalidRangePair,
    #[error("sourceEventSeqs ranges require start <= end")]
    ReversedRange,
    #[error("sourceEventSeqs exceeds its event sequence")]
    ExceedsMaxEntries,
    #[error("sourceEventSeqs ranges must be strictly increasing")]
    NotStrictlyIncreasing,
}

fn is_strictly_increasing(values: &[SessionSeq]) -> bool {
    values.windows(2).all(|w| w[1] > w[0])
}

/// Replace profitable consecutive runs (length >= 3) with inclusive `[start, end]` pairs.
pub fn encode_seq_ranges(values: &[SessionSeq]) -> Vec<EncodedSeq> {
    if !is_strictly_increasing(values) {
        return values.iter().map(|s| EncodedSeq::Single(s.get())).collect();
    }
    let mut encoded = Vec::with_capacity(values.len());
    let mut start = 0;
    while start < values.len() {
        let mut end = start;
        while end + 1 < values.len() && values[end + 1].get() == values[end].get() + 1 {
            end += 1;
        }
        if end - start >= 2 {
            encoded.push(EncodedSeq::Range(values[start].get(), values[end].get()));
        } else {
            for item in &values[start..=end] {
                encoded.push(EncodedSeq::Single(item.get()));
            }
        }
        start = end + 1;
    }
    encoded
}

fn parse_seq(value: &Value) -> Result<u64, SeqRangeError> {
    let Some(n) = value.as_u64() else {
        return Err(SeqRangeError::InvalidSeq);
    };
    if n > MAX_SAFE_INTEGER {
        return Err(SeqRangeError::InvalidSeq);
    }
    Ok(n)
}

/// Expand a JSON storage-form `sourceEventSeqs` array into flat `SessionSeq` values.
pub fn decode_seq_ranges(
    value: &Value,
    max_entries: usize,
) -> Result<Vec<SessionSeq>, SeqRangeError> {
    let Some(entries) = value.as_array() else {
        return Err(SeqRangeError::NotAnArray);
    };
    let mut decoded = Vec::new();
    let mut has_range = false;
    for entry in entries {
        if entry.is_number() {
            let seq = parse_seq(entry)?;
            if decoded.len() >= max_entries {
                return Err(SeqRangeError::ExceedsMaxEntries);
            }
            decoded.push(SessionSeq::try_from(seq).map_err(|_| SeqRangeError::InvalidSeq)?);
            continue;
        }
        let Some(pair) = entry.as_array() else {
            return Err(SeqRangeError::InvalidRangePair);
        };
        if pair.len() != 2 {
            return Err(SeqRangeError::InvalidRangePair);
        }
        let start = parse_seq(&pair[0])?;
        let end = parse_seq(&pair[1])?;
        if end < start {
            return Err(SeqRangeError::ReversedRange);
        }
        let length = (end - start).saturating_add(1);
        let remaining = (max_entries.saturating_sub(decoded.len())) as u64;
        if length > remaining {
            return Err(SeqRangeError::ExceedsMaxEntries);
        }
        for seq in start..=end {
            decoded.push(SessionSeq::try_from(seq).map_err(|_| SeqRangeError::InvalidSeq)?);
        }
        has_range = true;
    }
    if has_range && !is_strictly_increasing(&decoded) {
        return Err(SeqRangeError::NotStrictlyIncreasing);
    }
    Ok(decoded)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    fn seqs(nums: &[u64]) -> Vec<SessionSeq> {
        nums.iter()
            .map(|&n| SessionSeq::try_from(n).unwrap())
            .collect()
    }

    #[test]
    fn encodes_runs_of_three_or_more_and_keeps_short_or_unsorted_flat() {
        assert_eq!(
            encode_seq_ranges(&seqs(&[0, 1, 2, 5, 6, 9, 10, 11, 12])),
            vec![
                EncodedSeq::Range(0, 2),
                EncodedSeq::Single(5),
                EncodedSeq::Single(6),
                EncodedSeq::Range(9, 12),
            ]
        );
        // Non-strictly-increasing stays flat.
        assert_eq!(
            encode_seq_ranges(&seqs(&[3, 1, 2])),
            vec![
                EncodedSeq::Single(3),
                EncodedSeq::Single(1),
                EncodedSeq::Single(2),
            ]
        );
    }

    #[test]
    fn decodes_ranges_and_enforces_bounds_and_order() {
        let val = json!([[0, 2], 5, [8, 10]]);
        assert_eq!(
            decode_seq_ranges(&val, 20).unwrap(),
            seqs(&[0, 1, 2, 5, 8, 9, 10])
        );
        assert_eq!(
            decode_seq_ranges(&json!([[2, 1]]), 20),
            Err(SeqRangeError::ReversedRange)
        );
        assert_eq!(
            decode_seq_ranges(&json!([[0, 3], 3]), 20),
            Err(SeqRangeError::NotStrictlyIncreasing)
        );
        assert_eq!(
            decode_seq_ranges(&json!([[0, 4]]), 4),
            Err(SeqRangeError::ExceedsMaxEntries)
        );
        // Flat non-increasing arrays without ranges are permitted by decodeSeqRanges.
        assert_eq!(
            decode_seq_ranges(&json!([3, 1]), 20).unwrap(),
            seqs(&[3, 1])
        );
    }
}
