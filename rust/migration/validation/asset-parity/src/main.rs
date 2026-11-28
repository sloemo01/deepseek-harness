use regex::Regex;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    error::Error,
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

const MANIFEST: &str = "rust/migration/fusion/asset-parity.json";
const PRELUDE: &str = "rust/crates/ui-prelude";
const GENERATED: [(&str, &[&str]); 3] = [
    ("tokens.rs", &["ui-theme/src/styles/design-platform.css"]),
    (
        "icons.rs",
        &[
            "ui-primitives/src/icons/artwork.ts",
            "ui-primitives/src/FishLogo.tsx",
        ],
    ),
    (
        "locales.rs",
        &[
            "locale/src/locales/de.ts",
            "locale/src/locales/en.ts",
            "locale/src/locales/es.ts",
            "locale/src/locales/fr.ts",
            "locale/src/locales/ja.ts",
            "locale/src/locales/pt.ts",
            "locale/src/locales/ru.ts",
            "locale/src/locales/zh.ts",
            "ui-sidebar/src/client/locales.ts",
            "ui-conversation/src/client/locales.ts",
        ],
    ),
];

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
enum Status {
    Present,
    Missing,
    Mismatch,
    Generated,
    Corrupt,
}

#[derive(Debug, Eq, PartialEq, Serialize)]
struct FileDigest {
    sha256: String,
    bytes: usize,
}

#[derive(Debug, Serialize)]
struct Asset {
    source: String,
    kind: &'static str,
    #[serde(flatten)]
    digest: FileDigest,
    status: Status,
    #[serde(skip_serializing_if = "Option::is_none")]
    native: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    generated_by: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    issue: Option<String>,
}

#[derive(Debug, Serialize)]
struct NativeAsset {
    path: String,
    #[serde(flatten)]
    digest: FileDigest,
    #[serde(skip_serializing_if = "Option::is_none")]
    issue: Option<String>,
}

#[derive(Serialize)]
struct Manifest {
    schema: u8,
    statuses: BTreeMap<Status, usize>,
    kinds: BTreeMap<&'static str, usize>,
    native: Vec<NativeAsset>,
    assets: Vec<Asset>,
}

fn digest(bytes: &[u8]) -> FileDigest {
    FileDigest {
        sha256: format!("{:x}", Sha256::digest(bytes)),
        bytes: bytes.len(),
    }
}

fn output(mut command: Command) -> Result<Output> {
    let result = command.output()?;
    if !result.status.success() {
        return Err(format!("{command:?}: {}", String::from_utf8_lossy(&result.stderr)).into());
    }
    Ok(result)
}

fn tracked(root: &Path) -> Result<Vec<String>> {
    let mut git = Command::new("git");
    git.current_dir(root)
        .args(["ls-files", "-z", "--", "apps", "packages", "rust"]);
    Ok(String::from_utf8(output(git)?.stdout)?
        .split_terminator('\0')
        .map(str::to_owned)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect())
}

fn extension(path: &str) -> &str {
    path.rsplit_once('.').map_or("", |(_, ext)| ext)
}

fn file_kind(path: &str) -> Option<&'static str> {
    match extension(path).to_ascii_lowercase().as_str() {
        "svg" | "svgz" => Some("svg"),
        "woff" | "woff2" | "ttf" | "otf" | "ttc" | "otc" => Some("font"),
        "png" | "apng" | "webp" | "gif" | "jpg" | "jpeg" | "ico" | "icns" | "avif" | "bmp"
        | "cur" | "tiff" | "tif" => Some("raster"),
        "css" | "scss" | "sass" | "less" => Some("stylesheet"),
        "webmanifest" => Some("launcher_manifest"),
        "json" | "yaml" | "yml"
            if path
                .split('/')
                .any(|part| matches!(part, "locale" | "locales" | "i18n")) =>
        {
            Some("locale_data")
        }
        _ if path.ends_with("/installer/theme.nsh") => Some("theme_source"),
        _ if path.ends_with("/Montserrat-OFL.txt") => Some("font_license"),
        _ => None,
    }
}

fn source_kind(path: &str, bytes: &[u8], inline_svg: &Regex) -> Option<&'static str> {
    file_kind(path).or_else(|| {
        let ext = extension(path);
        if !matches!(ext, "ts" | "tsx" | "js" | "jsx" | "mts" | "mjs" | "html")
            || path.ends_with(".d.ts")
        {
            return None;
        }
        let stem = Path::new(path).file_stem()?.to_str()?.to_ascii_lowercase();
        if path.split('/').any(|part| part == "locales") || stem.contains("locale") {
            Some("locale_source")
        } else if stem.contains("theme") || stem.contains("font") {
            Some("theme_source")
        } else if path.contains("/icons/")
            || stem.ends_with("artwork")
            || inline_svg.is_match(std::str::from_utf8(bytes).ok()?)
        {
            Some("inline_artwork")
        } else {
            None
        }
    })
}

fn generated_by(path: &str) -> Option<&'static str> {
    match path {
        "apps/web/public/icon-192.png"
        | "apps/web/public/icon-512.png"
        | "apps/web/public/icon-maskable-512.png"
        | "apps/web/public/apple-touch-icon.png" => Some("apps/web/scripts/render-app-icons.ts"),
        "apps/desktop/resources/tray-windows.ico" => {
            Some("apps/desktop/scripts/render-tray-icon.ts")
        }
        _ => None,
    }
}

fn svg(bytes: &[u8]) -> Result<()> {
    usvg::Tree::from_data(bytes, &usvg::Options::default())?;
    Ok(())
}

fn font(bytes: &[u8], woff2: bool) -> Result<()> {
    let decoded;
    let bytes = if woff2 {
        decoded = woff2_patched::convert_woff2_to_ttf(&mut &bytes[..])?;
        &decoded
    } else {
        bytes
    };
    let count = ttf_parser::fonts_in_collection(bytes).unwrap_or(1);
    for index in 0..count {
        ttf_parser::Face::parse(bytes, index)?;
    }
    Ok(())
}

fn decode(path: &str, bytes: &[u8]) -> Result<()> {
    if bytes.is_empty() {
        return Err("empty file".into());
    }
    let ext = extension(path).to_ascii_lowercase();
    match ext.as_str() {
        "svg" | "svgz" => svg(bytes),
        "woff2" | "ttf" | "otf" | "ttc" | "otc" => font(bytes, ext == "woff2"),
        "icns" => {
            let len = u32::try_from(bytes.len())?.to_be_bytes();
            if bytes.get(..4) != Some(b"icns") || bytes.get(4..8) != Some(&len) {
                return Err("invalid ICNS container header".into());
            }
            Ok(())
        }
        "json" | "webmanifest" => {
            serde_json::from_slice::<serde_json::Value>(bytes)?;
            Ok(())
        }
        _ => {
            if let Some(format) = image::ImageFormat::from_extension(ext) {
                if format.reading_enabled() {
                    image::load_from_memory_with_format(bytes, format)?;
                }
            }
            Ok(())
        }
    }
}

fn format_rust(path: &Path) -> Result<()> {
    let mut fmt = Command::new("rustfmt");
    fmt.args(["--edition", "2024"]).arg(path);
    output(fmt)?;
    Ok(())
}

fn projection_status(exists: bool, matches: bool, issue: &Option<String>) -> Status {
    if issue.is_some() {
        Status::Corrupt
    } else if !exists {
        Status::Missing
    } else if matches {
        Status::Generated
    } else {
        Status::Mismatch
    }
}

fn inventory(root: &Path) -> Result<Manifest> {
    let tracked = tracked(root)?;
    let scratch = tempfile::tempdir()?;
    let generator = root.join(PRELUDE).join("tools/gen_assets.py");
    let mut python = Command::new("python3");
    python
        .env("PYTHONDONTWRITEBYTECODE", "1")
        .args([
            "-c",
            "import pathlib,runpy,sys; g=runpy.run_path(sys.argv[1]); f=g['gen_tokens']; f.__globals__['OUT']=pathlib.Path(sys.argv[2]); f.__globals__['CORE_LOCALES']=pathlib.Path(sys.argv[2])/'core-locales.rs'; f(); g['gen_icons'](); g['gen_locales']()",
        ])
        .arg(generator)
        .arg(scratch.path());
    output(python)?;

    let mut native = Vec::new();
    let mut projections = BTreeMap::new();
    let icon_svg = Regex::new(r###"(?s)r##"(<svg\b.*?)"##"###)?;
    for (file, sources) in GENERATED {
        let path = format!("{PRELUDE}/src/generated/{file}");
        let actual = root.join(&path);
        let mut exists = actual.is_file();
        let mut issue = None;
        let mut matches = false;
        if exists {
            let bytes = fs::read(&actual)?;
            let expected = scratch.path().join(file);
            let candidate = scratch.path().join("actual.rs");
            fs::write(&candidate, &bytes)?;
            format_rust(&expected)?;
            format_rust(&candidate)?;
            matches = fs::read(&candidate)? == fs::read(&expected)?;
            if file == "icons.rs" {
                let text = std::str::from_utf8(&bytes)?;
                let failures: Vec<_> = icon_svg
                    .captures_iter(text)
                    .enumerate()
                    .filter_map(|(i, cap)| {
                        svg(cap[1].as_bytes())
                            .err()
                            .map(|err| format!("SVG #{}: {err}", i + 1))
                    })
                    .collect();
                if !failures.is_empty() {
                    issue = Some(failures.join("; "));
                }
            }
            native.push(NativeAsset {
                path: path.clone(),
                digest: digest(&bytes),
                issue: issue.clone(),
            });
        }
        if file == "locales.rs" {
            let core_path = "rust/crates/client/ui-core/src/locale/generated.rs";
            let core_actual = root.join(core_path);
            let core_exists = core_actual.is_file();
            exists &= core_exists;
            if core_exists {
                let bytes = fs::read(&core_actual)?;
                let expected = scratch.path().join("core-locales.rs");
                let candidate = scratch.path().join("actual-core.rs");
                fs::write(&candidate, &bytes)?;
                format_rust(&expected)?;
                format_rust(&candidate)?;
                matches &= fs::read(&candidate)? == fs::read(&expected)?;
                native.push(NativeAsset {
                    path: core_path.to_owned(),
                    digest: digest(&bytes),
                    issue: None,
                });
            } else {
                matches = false;
            }
        }
        let status = projection_status(exists, matches, &issue);
        for source in sources {
            projections.insert(
                format!("packages/client/{source}"),
                (path.clone(), status, issue.clone()),
            );
        }
    }

    let assets_rs = format!("{PRELUDE}/src/assets.rs");
    let includes = Regex::new(r#"include_bytes!\(\s*"([^"]+)"\s*\)"#)?;
    let binding = fs::read_to_string(root.join(&assets_rs))?;
    native.push(NativeAsset {
        path: assets_rs.clone(),
        digest: digest(binding.as_bytes()),
        issue: None,
    });
    let mut embedded = BTreeSet::new();
    for include in includes.captures_iter(&binding) {
        embedded.insert(
            root.join(PRELUDE)
                .join("src")
                .join(&include[1])
                .canonicalize()?,
        );
    }

    let mut native_files = BTreeMap::new();
    let mut native_by_hash = BTreeMap::new();
    for path in tracked
        .iter()
        .filter(|path| path.starts_with("rust/") && !path.starts_with("rust/migration/"))
    {
        if file_kind(path).is_none() {
            continue;
        }
        let bytes = fs::read(root.join(path))?;
        let digest = digest(&bytes);
        let issue = decode(path, &bytes).err().map(|err| err.to_string());
        if issue.is_none() {
            native_by_hash
                .entry(digest.sha256.clone())
                .or_insert(path.clone());
        }
        native_files.insert(path.clone(), issue.clone());
        native.push(NativeAsset {
            path: path.clone(),
            digest,
            issue,
        });
    }
    native.sort_by(|a, b| a.path.cmp(&b.path));

    let inline_svg = Regex::new(
        r"(?i)<(?:svg|symbol)\b|<path\s+[^>]*\bd=|data:image/(?:svg\+xml|png|webp|gif|jpeg)",
    )?;
    let mut assets = Vec::new();
    let mut statuses = BTreeMap::from([
        (Status::Present, 0),
        (Status::Missing, 0),
        (Status::Mismatch, 0),
        (Status::Generated, 0),
        (Status::Corrupt, 0),
    ]);
    let mut kinds = BTreeMap::new();
    for source in tracked
        .into_iter()
        .filter(|path| !path.starts_with("rust/"))
    {
        let projection = projections.remove(&source);
        if file_kind(&source).is_none()
            && projection.is_none()
            && !matches!(
                extension(&source),
                "ts" | "tsx" | "js" | "jsx" | "mts" | "mjs" | "html"
            )
        {
            continue;
        }
        let source_path = root.join(&source);
        let bytes = fs::read(&source_path)?;
        let Some(kind) = source_kind(&source, &bytes, &inline_svg) else {
            continue;
        };
        let digest = digest(&bytes);
        let counterpart = source.strip_prefix("packages/").map_or_else(
            || format!("rust/{source}"),
            |rest| format!("rust/crates/{rest}"),
        );
        let (native, mut status, mut issue) = if let Some((path, status, issue)) = projection {
            (Some(path), status, issue)
        } else if embedded.contains(&source_path.canonicalize()?) {
            (Some(assets_rs.clone()), Status::Present, None)
        } else if let Some(path) = native_by_hash.get(&digest.sha256) {
            (Some(path.clone()), Status::Present, None)
        } else if let Some(issue) = native_files.get(&counterpart) {
            let status = if issue.is_some() {
                Status::Corrupt
            } else {
                Status::Mismatch
            };
            (Some(counterpart), status, issue.clone())
        } else {
            (None, Status::Missing, None)
        };
        if let Err(err) = decode(&source, &bytes) {
            status = Status::Corrupt;
            issue = Some(format!("oracle: {err}"));
        }
        *statuses.entry(status).or_default() += 1;
        *kinds.entry(kind).or_default() += 1;
        assets.push(Asset {
            generated_by: generated_by(&source),
            source,
            kind,
            digest,
            status,
            native,
            issue,
        });
    }
    if !projections.is_empty() {
        return Err(format!(
            "untracked or unclassified projection sources: {:?}",
            projections.keys()
        )
        .into());
    }
    Ok(Manifest {
        schema: 1,
        statuses,
        kinds,
        native,
        assets,
    })
}

fn run() -> Result<()> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../..")
        .canonicalize()?;
    let action = std::env::args().nth(1).unwrap_or_else(|| "check".into());
    let manifest = inventory(&root)?;
    let encoding = serialize(&manifest)?;
    let path = root.join(MANIFEST);
    match action.as_str() {
        "snapshot" => fs::write(path, encoding)?,
        "check" => {
            if fs::read_to_string(path)? != encoding {
                return Err(format!(
                    "{MANIFEST} is stale; inspect the changes after running snapshot"
                )
                .into());
            }
        }
        _ => return Err("usage: dsh-asset-parity [check|snapshot]".into()),
    }
    println!("{} assets: {:?}", manifest.assets.len(), manifest.statuses);
    println!(
        "{} native entries; {:?}",
        manifest.native.len(),
        manifest.kinds
    );
    Ok(())
}

fn serialize(manifest: &Manifest) -> Result<String> {
    fn rows<T: Serialize>(items: &[T]) -> Result<String> {
        let lines = items
            .iter()
            .map(serde_json::to_string)
            .collect::<serde_json::Result<Vec<_>>>()?;
        Ok(lines.join(",\n    "))
    }
    Ok(format!(
        "{{\n  \"schema\": {},\n  \"statuses\": {},\n  \"kinds\": {},\n  \"native\": [\n    {}\n  ],\n  \"assets\": [\n    {}\n  ]\n}}\n",
        manifest.schema,
        serde_json::to_string(&manifest.statuses)?,
        serde_json::to_string(&manifest.kinds)?,
        rows(&manifest.native)?,
        rows(&manifest.assets)?,
    ))
}

fn main() -> Result<()> {
    run()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_matches_checkout() -> Result<()> {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../..");
        let actual = serialize(&inventory(&root.canonicalize()?)?)?;
        assert!(
            fs::read_to_string(root.join(MANIFEST))? == actual,
            "asset parity manifest is stale"
        );
        Ok(())
    }

    #[test]
    fn rejects_corrupt_asset_formats_and_distinguishes_projection_states() {
        for path in [
            "bad.png",
            "bad.svg",
            "bad.icns",
            "bad.woff2",
            "bad.ttf",
            "bad.json",
        ] {
            assert!(decode(path, b"broken").is_err(), "{path}");
        }
        assert_eq!(projection_status(false, false, &None), Status::Missing);
        assert_eq!(projection_status(true, false, &None), Status::Mismatch);
        assert_eq!(projection_status(true, true, &None), Status::Generated);
        assert_eq!(
            projection_status(true, true, &Some("bad".into())),
            Status::Corrupt
        );
    }
}
