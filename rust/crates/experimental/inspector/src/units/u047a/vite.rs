//! DevTools frontend compilation pipeline constants and deterministic transforms.
//!
//! Port of `scripts/devtools/vite.ts`. The Vite/Rolldown bundling itself is a
//! JavaScript toolchain step executed by the development script as a subprocess;
//! it is not runtime product behavior. This module owns the exact deterministic
//! logic the pipeline depends on — virtual module resolution, generated module
//! tables, entry-file mapping, HTML entry transformation, and asset enumeration —
//! so the native build orchestration can drive the bundler with byte-identical
//! inputs and validate its outputs.

use std::path::{Component, Path, PathBuf};

use crate::units::u047a::vite_inputs::{DevtoolsImage, frontend_images_module};

/// Virtual module prefix mirroring `\0dsh-devtools:`.
pub const VIRTUAL_PREFIX: &str = "\0dsh-devtools:";

/// Virtual empty-module identifier used for stubbed Node-only imports.
pub const EMPTY_MODULE: &str = "\0dsh-devtools:empty";

/// Compilation entrypoints in declaration order.
pub const ENTRIES: &[&str] = &[
    "devtools_app",
    "device_mode_emulation_frame",
    "formatter_worker",
    "heap_snapshot_worker",
    "wasmparser_worker",
    "lighthouse_worker",
];

/// Injected compilation scripts bundled before the main build.
pub const INJECTED_DIRECTORIES: &[&str] = &[
    "panels/recorder/injected/injected",
    "models/live-metrics/web-vitals-injected/web-vitals-injected",
];

/// Static asset directories copied verbatim into the bundle.
pub const STATIC_ASSET_DIRECTORIES: &[&str] = &[
    "models/issues_manager/descriptions",
    "panels/whats_new/resources",
    "emulated_devices/optimized",
];

/// Token stylesheets copied verbatim into the bundle root.
pub const TOKEN_STYLESHEETS: &[&str] = &["application_tokens.css", "design_system_tokens.css"];

/// Entries receiving HTML shells from the shared template.
pub const HTML_ENTRIES: &[&str] = &["devtools_app", "device_mode_emulation_frame"];

/// The empty-dictionary locale module forcing English UIStrings.
pub const LOCALES_MODULE: &str = "export const LOCALES = [\"en-US\"], BUNDLED_LOCALES = LOCALES, DEFAULT_LOCALE = \"en-US\";\nexport const LOCAL_FETCH_PATTERN = \"data:application/json,{}\", REMOTE_FETCH_PATTERN = LOCAL_FETCH_PATTERN;";

/// Disabled upstream Easter egg module.
pub const EASTER_EGG_MODULE: &str = "export const SHOULD_SHOW_EASTER_EGG = false;";

/// The virtual modules replacing upstream sources during compilation.
pub fn generated_modules(images: &[DevtoolsImage]) -> Vec<(String, String)> {
    vec![
        (
            "Images/Images.js".to_owned(),
            frontend_images_module(images),
        ),
        ("core/i18n/locales.js".to_owned(), LOCALES_MODULE.to_owned()),
        (
            "panels/timeline/EasterEgg.js".to_owned(),
            EASTER_EGG_MODULE.to_owned(),
        ),
    ]
}

/// Map one compilation entrypoint to its bundle output file name.
///
/// Worker entries other than `lighthouse_worker` use the `-entrypoint` suffix;
/// `connect` is emitted as `connect.js` at the bundle root.
pub fn entry_output_file(name: &str) -> String {
    let suffix = if name.ends_with("_worker") && name != "lighthouse_worker" {
        "-entrypoint"
    } else {
        ""
    };
    format!("entrypoints/{name}/{name}{suffix}.js")
}

/// Map one compilation entrypoint to its TypeScript source path relative to `front_end`.
pub fn entry_source_file(name: &str) -> String {
    entry_output_file(name).replace(".js", ".ts")
}

/// Test whether one resolution request is stubbed by the empty virtual module.
pub fn is_stubbed_request(request: &str) -> bool {
    request == "puppeteer"
        || request == "lighthouse"
        || request == "node:util"
        || request.contains("/NodeWebSocketTransport.js")
}

/// Virtual module identifier for one generated upstream replacement.
pub fn virtual_module_id(source_path: &str) -> String {
    format!("{VIRTUAL_PREFIX}{source_path}")
}

/// Virtual module identifier for one CSS-as-text module.
pub fn virtual_css_module_id(file: &str) -> String {
    let without_js = file.strip_suffix(".css.js").unwrap_or(file);
    format!("{VIRTUAL_PREFIX}css:{without_js}.mjs")
}

/// Transform one HTML entry template into a concrete entrypoint shell.
///
/// Exact port of the template substitution: the entrypoint name is injected, the
/// remote-appspot preconnect is removed, and the main entry additionally prepends
/// the `connect.js` script tag.
pub fn transform_entry_html(template: &str, name: &str) -> Result<String, String> {
    let mut source = template.replace("%ENTRYPOINT_NAME%", name);
    source = source.replace(" https://chrome-devtools-frontend.appspot.com", "");
    if name == "devtools_app" {
        source = source.replacen(
            "<script type=\"module\"",
            "<script type=\"module\" src=\"./connect.js\"></script><script type=\"module\"",
            1,
        );
    }
    if source.contains("%ENTRYPOINT_NAME%") {
        return Err("DevTools HTML entry placeholder changed".to_owned());
    }
    Ok(source)
}

/// Test whether one enumerated file belongs in the static asset copy.
///
/// TypeScript sources, GN build files, `*.md.in` templates, and README files are
/// excluded exactly as in the TypeScript enumerator.
pub fn is_static_asset_file(path: &str) -> bool {
    if path == "README.md" || path.ends_with("/README.md") {
        return false;
    }
    !(path.ends_with(".ts") || path.ends_with(".gn") || path.ends_with(".md.in"))
}

/// Test whether one `third_party` relative path is a license file copied into the bundle.
pub fn is_third_party_license_file(path: &str) -> bool {
    let file_name = path.rsplit('/').next().unwrap_or(path);
    for stem in ["LICENSE", "NOTICE", "COPYING"] {
        if file_name == stem || file_name.starts_with(&format!("{stem}.")) {
            return true;
        }
    }
    false
}

/// Enumerate files under one root with the enumerator's filter and sorted order.
pub fn files_under(root: &Path, prefix: &str) -> std::io::Result<Vec<String>> {
    let mut files = Vec::new();
    let directory = if prefix.is_empty() {
        root.to_path_buf()
    } else {
        root.join(prefix)
    };
    let mut entries: Vec<PathBuf> = std::fs::read_dir(&directory)?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .collect();
    entries.sort();
    for entry in entries {
        let name = entry
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let path = if prefix.is_empty() {
            name.clone()
        } else {
            format!("{prefix}/{name}")
        };
        if entry.is_dir() {
            files.extend(files_under(root, &path)?);
        } else if entry.is_file() && is_static_asset_file(&path) {
            files.push(path);
        }
    }
    files.sort();
    Ok(files)
}

/// Node-style ENOENT detection for fallible metadata lookups.
pub fn is_missing(error: &std::io::Error) -> bool {
    error.kind() == std::io::ErrorKind::NotFound
}

/// Normalize one path to forward slashes, matching the TypeScript `.split('\\').join('/')`.
pub fn forward_slashes(path: &str) -> String {
    path.replace('\\', "/")
}

/// Compute the front_end-relative module path for one resolved file.
pub fn relative_module_path(front: &Path, file: &Path) -> String {
    let relative = file
        .strip_prefix(front)
        .unwrap_or(file)
        .components()
        .map(|component| match component {
            Component::Normal(part) => part.to_string_lossy().into_owned(),
            _ => String::new(),
        })
        .collect::<Vec<_>>()
        .join("/");
    forward_slashes(&relative)
}

/// `core/platform/node/node.js` substitution with the browser implementation.
pub const NODE_PLATFORM_SUBSTITUTION: &str = "core/platform/node/node.js";
pub const BROWSER_PLATFORM_SOURCE: &str = "core/platform/browser/browser.ts";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entry_output_names_match_worker_suffix_rules() {
        assert_eq!(
            entry_output_file("devtools_app"),
            "entrypoints/devtools_app/devtools_app.js"
        );
        assert_eq!(
            entry_output_file("formatter_worker"),
            "entrypoints/formatter_worker/formatter_worker-entrypoint.js"
        );
        assert_eq!(
            entry_output_file("lighthouse_worker"),
            "entrypoints/lighthouse_worker/lighthouse_worker.js"
        );
        assert_eq!(
            entry_output_file("device_mode_emulation_frame"),
            "entrypoints/device_mode_emulation_frame/device_mode_emulation_frame.js"
        );
    }

    #[test]
    fn stubbed_requests_cover_node_only_imports() {
        assert!(is_stubbed_request("puppeteer"));
        assert!(is_stubbed_request("lighthouse"));
        assert!(is_stubbed_request("node:util"));
        assert!(is_stubbed_request("../transport/NodeWebSocketTransport.js"));
        assert!(!is_stubbed_request("./local.js"));
    }

    #[test]
    fn html_transform_injects_connect_script_only_for_main_entry() {
        // The upstream template references the hosted frontend with a space-separated
        // URL token (`href= https://...` style), matching the TypeScript replacement.
        let template = "<link rel=\"preconnect\" href=\" https://chrome-devtools-frontend.appspot.com\">\n<script type=\"module\" src=\"./%ENTRYPOINT_NAME%.js\"></script>";
        let main = transform_entry_html(template, "devtools_app").unwrap();
        assert!(main.contains("src=\"./connect.js\""));
        assert!(!main.contains("chrome-devtools-frontend.appspot.com"));
        let frame = transform_entry_html(template, "device_mode_emulation_frame").unwrap();
        assert!(!frame.contains("connect.js"));
        assert!(frame.contains("device_mode_emulation_frame.js"));
    }

    #[test]
    fn static_asset_filter_excludes_sources_and_docs() {
        assert!(is_static_asset_file("descriptions/x.md"));
        assert!(!is_static_asset_file("x.ts"));
        assert!(!is_static_asset_file("x.gn"));
        assert!(!is_static_asset_file("x.md.in"));
        assert!(!is_static_asset_file("README.md"));
    }

    #[test]
    fn license_detection_matches_upstream_names() {
        assert!(is_third_party_license_file("pkg/LICENSE"));
        assert!(is_third_party_license_file("pkg/LICENSE.apache"));
        assert!(is_third_party_license_file("NOTICE"));
        assert!(is_third_party_license_file("deep/COPYING.txt"));
        assert!(!is_third_party_license_file("LICENSEE"));
        assert!(!is_third_party_license_file("pkg/readme.md"));
    }

    #[test]
    fn generated_locale_module_is_exact() {
        assert!(LOCALES_MODULE.contains("DEFAULT_LOCALE = \"en-US\""));
        assert!(LOCALES_MODULE.contains("data:application/json,{}"));
        let modules = generated_modules(&[]);
        assert_eq!(modules.len(), 3);
        assert_eq!(modules[1].0, "core/i18n/locales.js");
        assert_eq!(modules[2].1, "export const SHOULD_SHOW_EASTER_EGG = false;");
    }
}
