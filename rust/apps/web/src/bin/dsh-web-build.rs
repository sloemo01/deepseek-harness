//! Reproducible Rust/WASM browser client artifact builder.
//!
//! This is build tooling only. The served product runtime is the compiled Rust
//! WASM module plus wasm-bindgen-generated glue; this command does not install
//! or invoke a JavaScript application runtime.

use std::env;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use dsh_client_web::webclient::{
    REQUIRED_STYLESHEETS, native_stylesheet_inputs, validate_stylesheet_inputs,
};
use dsh_client_web::webclient::validate_stylesheet_inputs;

const HELP: &str = "Usage: cargo run -p dsh-app-web --bin dsh-web-build -- [options]\n\n\
Build the Leptos browser client into a static dist directory.\n\n\
Options:\n\
  --dist <directory>   output directory (default: DSH_WEB_DIST or apps/web/dist)\n\
  --profile <profile>  cargo profile: dev or release (default: release)\n\
  -h, --help           show this help\n\n\
Requirements: the wasm32-unknown-unknown Rust target and a wasm-bindgen CLI\n\
whose version matches the wasm-bindgen crate resolved by Cargo. Install the\n\
matching tool with `cargo install wasm-bindgen-cli --locked` when it is absent.\n";

struct Options {
    dist: PathBuf,
    profile: String,
}

fn rust_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("apps/web is two directories below the Rust workspace root")
        .to_path_buf()
}

fn parse_args() -> Result<Option<Options>, String> {
    let root = rust_root();
    let mut dist = env::var_os("DSH_WEB_DIST")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("dist"));
    let mut profile = env::var("DSH_WEB_BUILD_PROFILE").unwrap_or_else(|_| "release".into());
    let args = env::args().skip(1).collect::<Vec<_>>();
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "-h" | "--help" => return Ok(None),
            "--dist" => {
                index += 1;
                dist = args
                    .get(index)
                    .ok_or("option '--dist <directory>' argument missing")?
                    .into();
            }
            "--profile" => {
                index += 1;
                profile = args
                    .get(index)
                    .ok_or("option '--profile <profile>' argument missing")?
                    .clone();
            }
            unknown if unknown.starts_with('-') => {
                return Err(format!("unknown option '{unknown}'"));
            }
            positional => return Err(format!("unexpected argument '{positional}'")),
        }
        index += 1;
    }
    if profile != "dev" && profile != "release" {
        return Err(format!("--profile must be dev or release, got {profile:?}"));
    }
    if dist.is_relative() {
        dist = root.join(dist);
    }
    Ok(Some(Options { dist, profile }))
}

fn run_command(command: &mut Command, description: &str) -> Result<(), String> {
    let status = command
        .status()
        .map_err(|error| format!("could not start {description}: {error}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{description} failed with {status}"))
    }
}

fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf29ce484222325_u64;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

fn digest(bytes: &[u8]) -> String {
    format!("{:016x}", fnv1a64(bytes))
}

fn copy_support_files(source: &Path, destination: &Path) -> Result<(), String> {
    for entry in
        fs::read_dir(source).map_err(|error| format!("cannot read staging dir: {error}"))?
    {
        let entry = entry.map_err(|error| format!("cannot read staging entry: {error}"))?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if name == "dsh_client_web.js"
            || name == "dsh_client_web_bg.wasm"
            || name.ends_with(".d.ts")
        {
            continue;
        }
        let file_type = entry
            .file_type()
            .map_err(|error| format!("cannot inspect staging entry {name}: {error}"))?;
        if file_type.is_file() {
            fs::copy(entry.path(), destination.join(name)).map_err(|error| {
                format!("cannot copy wasm-bindgen support file {name}: {error}")
            })?;
        } else if file_type.is_dir() {
            copy_tree(&entry.path(), &destination.join(name))?;
        }
    }
    Ok(())
}

fn copy_tree(source: &Path, destination: &Path) -> Result<(), String> {
    fs::create_dir_all(destination)
        .map_err(|error| format!("cannot create {}: {error}", destination.display()))?;
    for entry in fs::read_dir(source)
        .map_err(|error| format!("cannot read {}: {error}", source.display()))?
    {
        let entry = entry.map_err(|error| format!("cannot read support entry: {error}"))?;
        let target = destination.join(entry.file_name());
        let file_type = entry
            .file_type()
            .map_err(|error| format!("cannot inspect support entry: {error}"))?;
        if file_type.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else if file_type.is_file() {
            fs::copy(entry.path(), &target)
                .map_err(|error| format!("cannot copy {}: {error}", target.display()))?;
        }
    }
    Ok(())
}

fn clear_generated_outputs(dist: &Path) -> Result<(), String> {
    // Only the artifact namespaces owned by this builder are removable. An
    // operator mistake in --dist must never recursively delete an arbitrary
    // directory, while stale hashed assets still disappear on every rebuild.
    for entry in
        fs::read_dir(dist).map_err(|error| format!("cannot read {}: {error}", dist.display()))?
    {
        let entry = entry.map_err(|error| format!("cannot read dist entry: {error}"))?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        let owned = name == "index.html"
            || name == "snippets"
            || name == "Montserrat-OFL.txt"
            || name == "fonts"
            || name.starts_with("dsh_client_web")
            || name.starts_with("montserrat-")
            || name.starts_with(".wasm-bindgen-");
        if !owned {
            continue;
        }
        let path = entry.path();
        let file_type = entry
            .file_type()
            .map_err(|error| format!("cannot inspect dist entry {name}: {error}"))?;
        if file_type.is_dir() {
            fs::remove_dir_all(&path).map_err(|error| {
                format!(
                    "cannot remove generated directory {}: {error}",
                    path.display()
                )
            })?;
        } else {
            fs::remove_file(&path).map_err(|error| {
                format!("cannot remove generated file {}: {error}", path.display())
            })?;
        }
    }
    Ok(())
}

/// One bounded build input. The `take` read cap protects the build process
/// even when a file is replaced or grows after opening.
fn read_limited(path: &Path, maximum_bytes: u64, kind: &str) -> Result<Vec<u8>, String> {
    use std::io::Read as _;

    let file = fs::File::open(path)
        .map_err(|error| format!("cannot open {kind} {}: {error}", path.display()))?;
    let mut bytes = Vec::new();
    file.take(maximum_bytes + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("cannot read {kind} {}: {error}", path.display()))?;
    if bytes.len() as u64 > maximum_bytes {
        return Err(format!(
            "{} is {} bytes, above the {} byte {kind} budget",
            path.display(),
            bytes.len(),
            maximum_bytes
        ));
    }
    Ok(bytes)
}

const MAX_STYLESHEET_INPUT_BYTES: u64 = 1024 * 1024;
const MAX_STYLESHEET_ARTIFACT_BYTES: usize = 3 * 1024 * 1024;
const MAX_FONT_ASSET_BYTES: u64 = 256 * 1024;
const MAX_FONT_LICENSE_BYTES: u64 = 128 * 1024;

struct FontAsset {
    source_name: &'static str,
    output_name: String,
    bytes: Vec<u8>,
}

fn font_assets(root: &Path) -> Result<Vec<FontAsset>, String> {
    [
        "montserrat-light.woff2",
        "montserrat-regular.woff2",
        "montserrat-medium.woff2",
    ]
    .into_iter()
    .map(|source_name| {
        let path = root
            .join("crates/client/ui-core/assets/theme")
            .join(source_name);
        let bytes = read_limited(&path, MAX_FONT_ASSET_BYTES, "font asset")?;
        let stem = source_name.trim_end_matches(".woff2");
        Ok(FontAsset {
            source_name,
            output_name: format!("{stem}-{}.woff2", digest(&bytes)),
            bytes,
        })
    })
    .collect()
}

fn concatenate_css(root: &Path, fonts: &[FontAsset]) -> Result<Vec<u8>, String> {
    let logical_inputs = REQUIRED_STYLESHEETS
        .iter()
        .map(|stylesheet| stylesheet.source)
        .collect::<Vec<_>>();
    validate_stylesheet_inputs(&logical_inputs)?;

    let mut output = String::new();
    for input in native_stylesheet_inputs() {
fn concatenate_css(root: &Path) -> Result<Vec<u8>, String> {
    // The first two entries are exact copies of the oracle compile-time
    // imports (`client/web/base.css` and `ui-theme/brand-font.css`); the
    // Leptos class-token sheets follow in dependency order.
    let inputs = [
        "apps/web/assets/base.css",
        "apps/web/assets/brand-font.css",
        "crates/client/ui-leptos/src/base.css",
        "crates/client/ui-leptos/src/brand-font.css",
        "crates/client/ui-leptos/src/primitives/foundation.css",
        "crates/client/ui-leptos/src/theme.css",
        "crates/client/ui-leptos/src/shell/shell.css",
        "crates/client/ui-leptos/src/geometry.css",
    ];
    validate_stylesheet_inputs(&inputs)?;
    let mut output = Vec::new();
    for input in inputs {
        let path = root.join(input);
        let bytes = read_limited(&path, MAX_STYLESHEET_INPUT_BYTES, "stylesheet")?;
        let text = String::from_utf8(bytes)
            .map_err(|error| format!("stylesheet {} is not UTF-8: {error}", path.display()))?;
        output.push_str(&text);
        output.push('\n');
        if output.len() > MAX_STYLESHEET_ARTIFACT_BYTES {
            return Err(format!(
                "stylesheet artifact exceeds the {} byte budget while reading {}",
                MAX_STYLESHEET_ARTIFACT_BYTES,
                path.display()
            ));
        }
    }
    for font in fonts {
        output = output.replace(
            &format!("url(./{})", font.source_name),
            &format!("url(./{})", font.output_name),
        );
    }
    for source_name in [
        "montserrat-light.woff2",
        "montserrat-regular.woff2",
        "montserrat-medium.woff2",
    ] {
        if output.contains(source_name) {
            return Err(format!(
                "stylesheet artifact retains an unhashed font reference {source_name}"
            ));
        }
    }
    let bytes = output.into_bytes();
    if bytes.len() > MAX_STYLESHEET_ARTIFACT_BYTES {
        return Err(format!(
            "stylesheet artifact is {} bytes, above the {} byte budget",
            bytes.len(),
            MAX_STYLESHEET_ARTIFACT_BYTES
        ));
    }
    Ok(bytes)
}

fn write_font_assets(root: &Path, dist: &Path, fonts: &[FontAsset]) -> Result<(), String> {
    for font in fonts {
        fs::write(dist.join(&font.output_name), &font.bytes).map_err(|error| {
            format!(
                "cannot write hashed font asset {}: {error}",
                font.output_name
            )
        })?;
    }
    let license_path = root
        .join("crates/client/ui-core/assets/theme")
        .join("Montserrat-OFL.txt");
    let license = read_limited(&license_path, MAX_FONT_LICENSE_BYTES, "font license")?;
    fs::write(dist.join("Montserrat-OFL.txt"), license)
        .map_err(|error| format!("cannot write font license: {error}"))?;
    Ok(())
}

const STYLESHEET_RUNTIME_FILES: &[&str] = &[
    "montserrat-regular.woff2",
    "montserrat-light.woff2",
    "montserrat-medium.woff2",
    "Montserrat-OFL.txt",
];

const INSTALL_ASSET_FILES: &[&str] = &[
    "manifest.webmanifest",
    "apple-touch-icon.png",
    "icon-192.png",
    "icon-512.png",
    "icon-maskable-512.png",
    "favicon.svg",
    "favicon-dark.svg",
];

fn copy_install_assets(root: &Path, dist: &Path) -> Result<(), String> {
    let source = root.join("apps/web/assets");
    for name in INSTALL_ASSET_FILES
        .iter()
        .chain(STYLESHEET_RUNTIME_FILES.iter())
    {
        fs::copy(source.join(name), dist.join(name)).map_err(|error| {
            format!(
                "cannot copy install asset {} from {}: {error}",
                name,
                source.display()
            )
        })?;
    }
    Ok(())
fn copy_brand_fonts(root: &Path, dist: &Path) -> Result<(), String> {
    copy_tree(
        &root.join("crates/client/ui-leptos/src/fonts"),
        &dist.join("fonts"),
    )
}

fn boot_config(glue_js: &str, wasm: &str, css: &str) -> String {
    serde_json::json!({
        "api_base": "/api",
        "asset_manifest": {
            "glue_js": glue_js,
            "wasm": wasm,
            "css": [css],
        },
        "workspace_id": null,
        "session_id": null,
    })
    .to_string()
    .replace('<', "\\u003c")
}

fn index_html(glue_js: &str, css: &str) -> String {
    format!(
        "<!doctype html>\n<html lang=\"en\">\n  <head>\n    <meta charset=\"utf-8\" />\n    <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\" />\n    <link rel=\"manifest\" href=\"./manifest.webmanifest\" />\n    <link rel=\"apple-touch-icon\" href=\"./apple-touch-icon.png\" />\n    <meta name=\"mobile-web-app-capable\" content=\"yes\" />\n    <meta name=\"apple-mobile-web-app-title\" content=\"DSH\" />\n    <link rel=\"icon\" type=\"image/svg+xml\" href=\"./favicon-dark.svg\" media=\"(prefers-color-scheme: dark)\" />\n    <link rel=\"icon\" type=\"image/svg+xml\" href=\"./favicon.svg\" media=\"(prefers-color-scheme: light)\" />\n    <title>DSH Local Build</title>\n    <link rel=\"stylesheet\" href=\"./{css}\">\n    <script type=\"module\" src=\"./{glue_js}\"></script>\n  </head>\n  <body>\n    <div id=\"root\"></div>\n    <noscript>DeepSeek Harness requires WebAssembly.</noscript>\n  </body>\n</html>\n"
    )
}

fn build(options: &Options) -> Result<(), String> {
    let root = rust_root();
    let target_dir = env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("target"));

    let mut cargo =
        Command::new(env::var_os("CARGO").unwrap_or_else(|| OsStr::new("cargo").into()));
    cargo
        .current_dir(&root)
        .arg("build")
        .arg("-p")
        .arg("dsh-client-web")
        .arg("--target")
        .arg("wasm32-unknown-unknown")
        // Browser payloads exclude the native GPUI boot adapter; the WASM
        // target activates the Leptos/browser dependency graph instead.
        .arg("--no-default-features");
    if options.profile == "release" {
        cargo.arg("--release");
    }
    run_command(&mut cargo, "cargo browser-client build")?;

    let profile_dir = if options.profile == "dev" {
        "debug"
    } else {
        "release"
    };
    let input = target_dir
        .join("wasm32-unknown-unknown")
        .join(profile_dir)
        .join("dsh_client_web.wasm");
    if !input.is_file() {
        return Err(format!(
            "cargo did not produce the expected WASM artifact {}",
            input.display()
        ));
    }

    fs::create_dir_all(&options.dist)
        .map_err(|error| format!("cannot create {}: {error}", options.dist.display()))?;
    clear_generated_outputs(&options.dist)?;
    let staging = options
        .dist
        .join(format!(".wasm-bindgen-{}", std::process::id()));
    fs::create_dir(&staging)
        .map_err(|error| format!("cannot create {}: {error}", staging.display()))?;

    let bindgen = env::var_os("WASM_BINDGEN").unwrap_or_else(|| OsStr::new("wasm-bindgen").into());
    let mut bindgen_command = Command::new(bindgen);
    bindgen_command
        .arg("--target")
        .arg("web")
        .arg("--out-dir")
        .arg(&staging)
        .arg(&input);
    let bindgen_result = run_command(&mut bindgen_command, "wasm-bindgen");
    if let Err(error) = bindgen_result {
        let _ = fs::remove_dir_all(&staging);
        return Err(format!(
            "{error}\nwasm-bindgen CLI is required; install the version matching the Cargo lockfile with `cargo install wasm-bindgen-cli --locked` or set WASM_BINDGEN"
        ));
    }

    let glue_path = staging.join("dsh_client_web.js");
    let wasm_path = staging.join("dsh_client_web_bg.wasm");
    let wasm_bytes = fs::read(&wasm_path).map_err(|error| {
        format!(
            "cannot read generated WASM {}: {error}",
            wasm_path.display()
        )
    })?;
    let wasm_name = format!("dsh_client_web_bg-{}.wasm", digest(&wasm_bytes));

    let glue = fs::read_to_string(&glue_path).map_err(|error| {
        format!(
            "cannot read generated glue {}: {error}",
            glue_path.display()
        )
    })?;
    if !glue.contains("dsh_client_web_bg.wasm") {
        let _ = fs::remove_dir_all(&staging);
        return Err("wasm-bindgen glue does not reference dsh_client_web_bg.wasm; unsupported generator output".into());
    }
    let mut glue = glue.replace("dsh_client_web_bg.wasm", &wasm_name);
    if !glue.contains("__wbg_init") {
        let _ = fs::remove_dir_all(&staging);
        return Err(
            "wasm-bindgen glue does not define __wbg_init; unsupported generator output".into(),
        );
    }
    // wasm-bindgen leaves instantiation to the embedding document. Appending
    // this one generated-boot call keeps the entire executable browser runtime
    // in the generator-owned module rather than adding a handwritten JS shim.
    glue.push_str("\n__wbg_init();\n");
    let glue_name = format!("dsh_client_web-{}.js", digest(glue.as_bytes()));

    let fonts = font_assets(&root)?;
    let css = concatenate_css(&root, &fonts)?;
    let css_name = format!("dsh_client_web-{}.css", digest(&css));

    fs::write(options.dist.join(&wasm_name), wasm_bytes)
        .map_err(|error| format!("cannot write hashed WASM: {error}"))?;
    fs::write(options.dist.join(&glue_name), glue)
        .map_err(|error| format!("cannot write hashed glue: {error}"))?;
    fs::write(options.dist.join(&css_name), css)
        .map_err(|error| format!("cannot write stylesheet: {error}"))?;
    write_font_assets(&root, &options.dist, &fonts)?;
    copy_install_assets(&root, &options.dist)?;
    copy_support_files(&staging, &options.dist)?;
    copy_brand_fonts(&root, &options.dist)?;
    fs::write(
        options.dist.join("index.html"),
        index_html(&glue_name, &css_name),
    )
    .map_err(|error| format!("cannot write index.html: {error}"))?;
    fs::remove_dir_all(&staging)
        .map_err(|error| format!("cannot remove staging dir {}: {error}", staging.display()))?;
    println!("built browser client dist: {}", options.dist.display());
    println!("  index: index.html");
    println!("  glue:  {glue_name}");
    println!("  wasm:  {wasm_name}");
    println!("  css:   {css_name}");
    Ok(())
}

fn main() -> ExitCode {
    match parse_args() {
        Ok(None) => {
            print!("{HELP}");
            ExitCode::SUCCESS
        }
        Ok(Some(options)) => match build(&options) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("dsh-web-build: error: {error}");
                ExitCode::FAILURE
            }
        },
        Err(error) => {
            eprintln!("dsh-web-build: error: {error}\n\n{HELP}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stylesheet_input_contract_is_closed_and_unique() {
        assert_eq!(REQUIRED_STYLESHEETS.len(), 12);
        let logical = REQUIRED_STYLESHEETS
            .iter()
            .map(|stylesheet| stylesheet.source)
            .collect::<Vec<_>>();
        validate_stylesheet_inputs(&logical).unwrap();
        let native = native_stylesheet_inputs().collect::<std::collections::BTreeSet<_>>();
        assert_eq!(native.len(), REQUIRED_STYLESHEETS.len());
    }

    #[test]
    fn stylesheet_artifact_contains_theme_and_component_css_with_hashed_fonts() {
        let root = rust_root();
        let fonts = font_assets(&root).unwrap();
        let css = concatenate_css(&root, &fonts).unwrap();
        assert!(css.len() < MAX_STYLESHEET_ARTIFACT_BYTES);
        let css = String::from_utf8(css).unwrap();
        assert!(css.contains("body[data-ds-dark-theme]"));
        assert!(css.contains("--dsw-alias-bg-base"));
        assert!(css.contains(".dsh-button"));
        assert!(css.contains(".dsh-app-frame"));
        assert!(css.contains(".dsh-offscreen"));
        assert_eq!(fonts.len(), 3);
        for font in fonts {
            assert!(font.output_name.len() > font.source_name.len());
            assert!(css.contains(&format!("url(./{})", font.output_name)));
            assert!(!css.contains(&format!("url(./{})", font.source_name)));
        }
    }
}
