//! Package-asset format shared by the client build preset, asset route, and gates.

use sha1::{Digest, Sha1};

pub const PACKAGE_ASSET_SEGMENT: &str = "assets";
pub const PACKAGE_ASSET_EXPORT: &str = "./assets/*";
pub const PACKAGE_ASSET_EXPORT_TARGET: &str = "./lib/assets/*";
pub const PACKAGE_ASSET_FILES_ENTRY: &str = "lib/assets";
const REVISION_LENGTH: usize = 12;

pub fn package_asset_media_type(asset_path: &str) -> Option<&'static str> {
    let name = asset_path.rsplit(['/', '\\']).next().unwrap_or(asset_path);
    let dot = name.rfind('.')?;
    if dot == 0 {
        return None;
    }
    match &name[dot..].to_ascii_lowercase()[..] {
        ".svg" => Some("image/svg+xml"),
        ".png" => Some("image/png"),
        ".webp" => Some("image/webp"),
        ".jpg" | ".jpeg" => Some("image/jpeg"),
        _ => None,
    }
}

pub fn package_asset_revision(bytes: &[u8]) -> String {
    let mut hasher = Sha1::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())[..REVISION_LENGTH].to_owned()
}

pub fn package_asset_revisioned_path(asset_path: &str, rev: &str) -> String {
    let dot = asset_path.rfind('.');
    let slash = asset_path.rfind('/').map_or(0, |index| index + 1);
    if dot.is_some_and(|dot| dot > slash) {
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

pub fn package_asset_reference(package_name: &str, emitted_path: &str) -> String {
    let path = emitted_path
        .split('/')
        .map(encode_segment)
        .collect::<Vec<_>>()
        .join("/");
    format!("plugins/{package_name}/{PACKAGE_ASSET_SEGMENT}/{path}")
}
