//! The version of a diff's files that a lens request names, transcribed from
//! `packages/experimental/client-ui-forge/src/lens-version.ts`. The panel host
//! and the changes view compute it alike, so a request refers to exactly the
//! files its view shows.

/// One file of a diff, in display order, with the digest of its changes.
#[derive(Clone, Copy)]
pub struct LensFile<'a> {
    pub path: &'a str,
    pub digest: &'a str,
}

/// 32-bit multiplication with the `Math.imul` wrapping semantics.
fn imul(left: u32, right: u32) -> u32 {
    left.wrapping_mul(right)
}

/// UTF-16 code units of a text, as `charCodeAt` iterates them.
fn utf16_units(text: &str) -> impl Iterator<Item = u32> + '_ {
    text.encode_utf16().map(u32::from)
}

/// Name the files of one diff: equal versions describe the same paths with the
/// same changes in the same order.
///
/// Returns 14 hexadecimal digits of a 53-bit hash over each path and change
/// digest.
pub fn lens_version(files: &[LensFile<'_>]) -> String {
    // cyrb53: two 32-bit multiply-xorshift lanes folded into 53 bits.
    let mut h1: u32 = 0xdeadbeef;
    let mut h2: u32 = 0x41c6ce57;
    for file in files {
        for text in [file.path, "\u{0}", file.digest, "\u{1}"] {
            for code in utf16_units(text) {
                h1 = imul(h1 ^ code, 2654435761);
                h2 = imul(h2 ^ code, 1597334677);
            }
        }
    }
    h1 = imul(h1 ^ (h1 >> 16), 2246822507) ^ imul(h2 ^ (h2 >> 13), 3266489909);
    h2 = imul(h2 ^ (h2 >> 16), 2246822507) ^ imul(h1 ^ (h1 >> 13), 3266489909);
    let combined: u64 = 4294967296 * u64::from(2097151 & h2) + u64::from(h1);
    format!("{combined:0>14x}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_diff() {
        // Reference vector computed by the oracle algorithm in JavaScript.
        assert_eq!(lens_version(&[]), "0bdcb81aee8d83");
    }

    #[test]
    fn stable_and_order_sensitive() {
        let files = [
            LensFile {
                path: "src/a.ts",
                digest: "0123",
            },
            LensFile {
                path: "src/b.ts",
                digest: "4567",
            },
        ];
        let first = lens_version(&files);
        assert_eq!(first, lens_version(&files));
        assert_eq!(first.len(), 14);
        let reversed = [files[1], files[0]];
        assert_ne!(first, lens_version(&reversed));
        let changed = [
            LensFile {
                path: "src/a.ts",
                digest: "0124",
            },
            files[1],
        ];
        assert_ne!(first, lens_version(&changed));
    }

    #[test]
    fn reference_vectors() {
        // Reference vectors computed by the oracle algorithm in JavaScript.
        assert_eq!(
            lens_version(&[LensFile {
                path: "src/a.ts",
                digest: "0123",
            }]),
            "1aa5cbf8a3d480"
        );
        assert_eq!(
            lens_version(&[
                LensFile {
                    path: "src/a.ts",
                    digest: "0123",
                },
                LensFile {
                    path: "src/b.ts",
                    digest: "4567",
                },
            ]),
            "1bf8270914b3ef"
        );
    }

    #[test]
    fn unicode_paths_use_utf16() {
        // A non-BMP character is two UTF-16 units, as charCodeAt sees it.
        assert_eq!(
            lens_version(&[LensFile {
                path: "𝄞/x",
                digest: "d",
            }]),
            "158f1d2aa77b94"
        );
    }
}
