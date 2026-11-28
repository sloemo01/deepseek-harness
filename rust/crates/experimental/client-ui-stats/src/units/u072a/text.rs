//! JavaScript-compatible text measurements used by the migration oracle.
//!
//! TypeScript `string.length` and `slice` count UTF-16 code units. Rust strings
//! are UTF-8, so these helpers implement the small exact subset the statistics
//! package relies on rather than accidentally changing user-visible clipping.

/// Length in UTF-16 code units, exactly matching JavaScript `string.length`.
pub fn js_len(text: &str) -> usize {
    text.encode_utf16().count()
}

/// Slice by UTF-16 code-unit offsets, matching JavaScript `slice(0, end)` for
/// every valid string. A surrogate boundary never occurs in the output because
/// unpaired surrogates cannot exist in Rust `str`; JavaScript slicing through
/// a surrogate pair would split it, but such input cannot be represented here.
pub fn js_slice(text: &str, end_units: usize) -> String {
    let mut end_bytes = text.len();
    for (byte_index, ch) in text.char_indices() {
        let units_before = text[..byte_index].encode_utf16().count();
        let ch_units = ch.len_utf16();
        if units_before + ch_units > end_units {
            end_bytes = byte_index;
            break;
        }
    }
    text[..end_bytes].to_owned()
}

/// Length after using JavaScript measurement semantics.
pub fn js_len_f64(text: &str) -> f64 {
    js_len(text) as f64
}
