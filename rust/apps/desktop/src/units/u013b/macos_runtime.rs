//! Mach-O discovery and signing policy for final native runtime files.

use std::fs;
use std::io::{self, Read};
use std::path::Path;

use regex::Regex;
use sha2::{Digest, Sha256};

const MACH_O_MAGICS: [&str; 8] = [
    "cafebabe", "cafebabf", "cefaedfe", "cffaedfe", "feedface", "feedfacf", "bebafeca", "bfbafeca",
];
const THIN_MAGICS: [&str; 4] = ["cefaedfe", "cffaedfe", "feedface", "feedfacf"];

pub fn mach_o_magic(path: &Path) -> io::Result<String> {
    let mut header = [0_u8; 4];
    let mut file = fs::File::open(path)?;
    let read = file.read(&mut header)?;
    Ok(if read == 4 {
        hex::encode(header)
    } else {
        String::new()
    })
}

/// The notarized Computer Use helper bundle path prefix.
pub fn cua_helper_bundle(path: &str) -> Option<&str> {
    let regex = Regex::new(
        r"^(node_modules/@deepseek-ai/dsh-cua-macos/native/bin/darwin-[^/]+/[^/]+/[^/]+\.app)/",
    )
    .unwrap();
    regex.captures(path)?.get(1).map(|capture| capture.as_str())
}

/// Recursively inventory a runtime, rejecting special filesystem entries. Symlink aliases
/// admitted by the primary-runtime owner are supplied by name.
pub fn inventory_runtime_files(
    root: &Path,
    admitted_aliases: &[String],
) -> io::Result<Vec<String>> {
    fn walk(
        root: &Path,
        directory: &Path,
        admitted_aliases: &[String],
        output: &mut Vec<String>,
    ) -> io::Result<()> {
        for entry in fs::read_dir(directory)? {
            let entry = entry?;
            let path = entry.path();
            let relative = path
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            let metadata = fs::symlink_metadata(&path)?;
            if metadata.is_dir() {
                walk(root, &path, admitted_aliases, output)?;
            } else if metadata.file_type().is_symlink() && admitted_aliases.contains(&relative) {
                continue;
            } else if !metadata.is_file() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("desktop runtime: unsupported filesystem entry {relative}"),
                ));
            } else {
                output.push(relative);
            }
        }
        Ok(())
    }
    let mut output = Vec::new();
    walk(root, root, admitted_aliases, &mut output)?;
    output.sort();
    Ok(output)
}

/// One native file's exact signing policy decision.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MacOSRuntimeSigningPlan {
    pub path: String,
    pub identifier: String,
    pub needs_jit: bool,
    pub entitlements_file: Option<&'static str>,
    pub thin: bool,
    pub cacheable: bool,
}

/// Derive the signing plan for one runtime file after helper-bundle exclusion.
pub fn macos_runtime_signing_plan(
    path: &str,
    magic: &str,
    app_id: &str,
    arch: &str,
    cache_enabled: bool,
) -> Option<MacOSRuntimeSigningPlan> {
    if cua_helper_bundle(path).is_some() || !MACH_O_MAGICS.contains(&magic) {
        return None;
    }
    let identifier = format!(
        "{}.runtime.{}",
        app_id,
        hex::encode(Sha256::digest(path.as_bytes()))
    );
    let is_node = path == "dependencies/node/bin/node";
    let libreoffice =
        Regex::new(r"^node_modules/@deepseek-ai/libreoffice-kit-darwin-(?:arm64|x64)/bin/[^/]+$")
            .unwrap()
            .is_match(path);
    let needs_jit = is_node || libreoffice;
    let entitlements_file = if needs_jit {
        Some(if is_node && arch == "x64" {
            "node-x64-entitlements.plist"
        } else {
            "jit-entitlements.plist"
        })
    } else {
        None
    };
    let thin = THIN_MAGICS.contains(&magic);
    Some(MacOSRuntimeSigningPlan {
        path: path.into(),
        identifier,
        needs_jit,
        entitlements_file,
        thin,
        cacheable: cache_enabled && thin,
    })
}

/// Split inventory into helper bundles and signable Mach-O files.
pub fn macos_runtime_signing_inventory(
    root: &Path,
    files: &[String],
) -> io::Result<(Vec<String>, Vec<String>)> {
    let mut bundles = Vec::new();
    let mut signable = Vec::new();
    for path in files {
        if let Some(bundle) = cua_helper_bundle(path) {
            if !bundles.contains(&bundle.to_string()) {
                bundles.push(bundle.to_string());
            }
        } else if MACH_O_MAGICS.contains(&mach_o_magic(&root.join(path))?.as_str()) {
            signable.push(path.clone());
        }
    }
    bundles.sort();
    Ok((bundles, signable))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signing_policy_matches_oracle() {
        let node = macos_runtime_signing_plan(
            "dependencies/node/bin/node",
            "cefaedfe",
            "com.example.app",
            "x64",
            true,
        )
        .unwrap();
        assert_eq!(node.entitlements_file, Some("node-x64-entitlements.plist"));
        assert!(node.cacheable);
        assert!(macos_runtime_signing_plan("node_modules/@deepseek-ai/dsh-cua-macos/native/bin/darwin-arm64/g/h.app/Contents/MacOS/h", "cafebabe", "id", "arm64", true).is_none());
        assert!(macos_runtime_signing_plan("plain.txt", "", "id", "arm64", true).is_none());
    }
}
