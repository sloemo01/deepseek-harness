//! Version hash of the files a lens request names.

/// cyrb53 over each path and change digest, rendered as 14 hexadecimal digits.
pub fn lens_version(files: &[(String, String)]) -> String {
    let mut h1: u32 = 0xdeadbeef;
    let mut h2: u32 = 0x41c6ce57;
    for (path, digest) in files {
        for text in [path.as_str(), "\0", digest.as_str(), "\u{1}"] {
            for code in text.encode_utf16() {
                h1 = (h1 ^ u32::from(code)).wrapping_mul(2_654_435_761);
                h2 = (h2 ^ u32::from(code)).wrapping_mul(1_597_334_677);
            }
        }
    }
    h1 = (h1 ^ (h1 >> 16)).wrapping_mul(2_246_822_507)
        ^ (h2 ^ (h2 >> 13)).wrapping_mul(3_266_489_909);
    h2 = (h2 ^ (h2 >> 16)).wrapping_mul(2_246_822_507)
        ^ (h1 ^ (h1 >> 13)).wrapping_mul(3_266_489_909);
    let value = 4_294_967_296u64 * u64::from(2_097_151 & h2) + u64::from(h1);
    format!("{value:014x}")
}

pub fn lens_version_of_files<'a>(files: impl IntoIterator<Item = (&'a str, &'a str)>) -> String {
    lens_version(
        &files
            .into_iter()
            .map(|(p, d)| (p.to_string(), d.to_string()))
            .collect::<Vec<_>>(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stable_and_order_sensitive() {
        let a = lens_version(&[("x".into(), "1".into())]);
        assert_eq!(a, lens_version(&[("x".into(), "1".into())]));
        assert_ne!(a, lens_version(&[("x".into(), "2".into())]));
        assert_eq!(a.len(), 14);
    }
}
