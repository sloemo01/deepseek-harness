//! Package-asset format shared by the client build preset, asset route, and gates.

use sha1::{Digest, Sha1};

pub const PACKAGE_ASSET_SEGMENT: &str = "assets";
pub const PACKAGE_ASSET_EXPORT: &str = "./assets/*";
pub const PACKAGE_ASSET_EXPORT_TARGET: &str = "./lib/assets/*";
pub const PACKAGE_ASSET_FILES_ENTRY: &str = "lib/assets";
pub const PACKAGE_ASSET_REVISION_LENGTH: usize = 12;

const MEDIA_TYPES: &[(&str, &str)] = &[
    (".svg", "image/svg+xml"),
    (".png", "image/png"),
    (".webp", "image/webp"),
    (".jpg", "image/jpeg"),
    (".jpeg", "image/jpeg"),
];

/// Look up the media type of an asset path by its final extension, case-insensitively.
pub fn package_asset_media_type(asset_path: &str) -> Option<&'static str> {
    let name = asset_path.rsplit(['/', '\\']).next().unwrap_or(asset_path);
    let dot = name.rfind('.')?;
    if dot == 0 {
        return None;
    }
    let extension = name[dot..].to_ascii_lowercase();
    MEDIA_TYPES
        .iter()
        .find(|(candidate, _)| *candidate == extension)
        .map(|(_, media_type)| *media_type)
}

/// First 12 hexadecimal digits of the asset's SHA-1 content digest.
pub fn package_asset_revision(bytes: &[u8]) -> String {
    let mut hasher = Sha1::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())[..PACKAGE_ASSET_REVISION_LENGTH].to_owned()
}

/// Insert an asset revision before its extension.
pub fn package_asset_revisioned_path(asset_path: &str, rev: &str) -> String {
    let dot = asset_path.rfind('.');
    let slash_next = asset_path.rfind('/').map_or(0, |index| index + 1);
    if dot.is_some_and(|dot| dot > slash_next) {
        let dot = dot.expect("checked above");
        format!("{}-{}{}", &asset_path[..dot], rev, &asset_path[dot..])
    } else {
        format!("{asset_path}-{rev}")
    }
}

fn encode_segment(segment: &str) -> String {
    let mut encoded = String::new();
    for byte in segment.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            encoded.push(byte as char);
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

/// Build the document-relative browser reference to one built asset.
pub fn package_asset_reference(package_name: &str, emitted_path: &str) -> String {
    let path = emitted_path
        .split('/')
        .map(encode_segment)
        .collect::<Vec<_>>()
        .join("/");
    format!("plugins/{package_name}/{PACKAGE_ASSET_SEGMENT}/{path}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asset_contract_matches_source_examples() {
        assert_eq!(package_asset_media_type("x/y.PNG"), Some("image/png"));
        assert_eq!(
            package_asset_revisioned_path("icons/a@2x.png", "abc"),
            "icons/a@2x-abc.png"
        );
        assert_eq!(
            package_asset_reference("@scope/pkg", "icons/a b!(x).png"),
            "plugins/@scope/pkg/assets/icons/a%20b%21%28x%29.png"
        );
    }
}
