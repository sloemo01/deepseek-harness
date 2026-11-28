//! VFS image packer: repository roster to deterministic gzip-compressed ustar image.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};

use dsh_experimental_webworker_runtime::units::u052a::image_layout::{
    DEFAULT_ROOT, IMAGE_EMPTY_DIRECTORIES, IMAGE_LAZY_DIRECTORY, IMAGE_MANIFEST_PATH,
};
use dsh_experimental_webworker_runtime::units::u052a::image_manifest::{
    ImageLazyArchive, ImageLazyFile, ImageManifest, encode_image_manifest,
};
use dsh_experimental_webworker_runtime::units::u052b::image_gzip::compress_image;
use dsh_experimental_webworker_runtime::units::u052b::tar::pack_tar;
use sha2::{Digest, Sha256};

use super::repository::{collect_tree, read_package, resolve_dependency};
use super::rules::{IMAGE_ENTRY_SEEDS, excluded, page_asset, published_filter, workspace_excluded};
use super::transform::{ImageFiles, lower_module_source, scan_module_requests};

pub const MANIFEST_PATH: &str = IMAGE_MANIFEST_PATH;
pub const HOME_PATCH_PATH: &str = "home/cordis.patch.yml";

#[derive(Debug, Clone)]
pub struct ImageTree {
    pub mount: String,
    pub directory: PathBuf,
}

#[derive(Debug, Clone)]
pub struct ConfigTree {
    pub mount: String,
    pub directory: PathBuf,
    pub scan_roster: bool,
}

#[derive(Debug, Clone)]
pub struct ImageInstallation {
    pub name: String,
    pub manifest: PathBuf,
}

#[derive(Debug, Clone)]
pub struct PackOptions {
    pub profile: String,
    pub roster: Vec<String>,
    pub installation: Option<ImageInstallation>,
    pub root: String,
    pub workspaces: BTreeMap<String, PathBuf>,
    pub resolve_from: PathBuf,
    pub config_trees: Vec<ConfigTree>,
    pub empty_directories: Vec<String>,
    pub home_patch_yaml: Option<String>,
    pub entries: Vec<String>,
}

impl PackOptions {
    pub fn new(profile: impl Into<String>, roster: Vec<String>, resolve_from: PathBuf) -> Self {
        Self {
            profile: profile.into(),
            roster,
            installation: None,
            root: DEFAULT_ROOT.into(),
            workspaces: BTreeMap::new(),
            resolve_from,
            config_trees: vec![],
            empty_directories: IMAGE_EMPTY_DIRECTORIES
                .iter()
                .map(|path| path.to_string())
                .collect(),
            home_patch_yaml: None,
            entries: IMAGE_ENTRY_SEEDS
                .iter()
                .map(|seed| seed.to_string())
                .collect(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct PackedLazyArchive {
    pub name: String,
    pub image: Vec<u8>,
    pub files: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct PackResult {
    pub image: Vec<u8>,
    pub files: ImageFiles,
    pub lazy_archives: Vec<PackedLazyArchive>,
    pub packages: BTreeMap<String, usize>,
    pub workspace_packages: usize,
    pub roster: Vec<String>,
    pub missing: Vec<String>,
    pub executables: Vec<String>,
    pub page_bundles: Vec<String>,
    pub javascript_entries: usize,
    pub dropped_javascript_entries: usize,
    pub unresolved_external_requests: Vec<String>,
    pub rewritten_entries: usize,
    pub unsupported_entries: Vec<String>,
    pub contract: String,
}

fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn insert_file(files: &mut ImageFiles, path: String, bytes: Vec<u8>) {
    let path = path.trim_start_matches('/').replace('\\', "/");
    files.insert(path, bytes);
}

fn collect_package_files(
    directory: &Path,
    workspace: bool,
    package_files: Option<&[String]>,
) -> anyhow::Result<ImageFiles> {
    let inventory = collect_tree(
        directory,
        |path| {
            if workspace && workspace_excluded(path) {
                return false;
            }
            if !workspace && excluded(path) {
                return false;
            }
            if let Some(files) = package_files {
                published_filter(files)(path)
            } else {
                true
            }
        },
        false,
    )?;
    let mut out = ImageFiles::new();
    for (relative, bytes) in inventory {
        out.insert(relative, bytes);
    }
    Ok(out)
}

fn materialize_closure(
    options: &PackOptions,
) -> (BTreeMap<String, (PathBuf, bool, ImageFiles)>, Vec<String>) {
    let mut materialized: BTreeMap<String, (PathBuf, bool, ImageFiles)> = BTreeMap::new();
    let mut missing = vec![];
    let mut queue: VecDeque<String> = options.roster.clone().into();
    let mut seen = BTreeSet::new();
    while let Some(name) = queue.pop_front() {
        if !seen.insert(name.clone()) {
            continue;
        }
        let workspace = options.workspaces.get(&name).cloned();
        let directory = workspace.clone().or_else(|| {
            // Start at each already materialized package when possible, then the caller root.
            resolve_dependency(&options.resolve_from, &name).or_else(|| {
                materialized
                    .values()
                    .find_map(|(base, _, _)| resolve_dependency(base, &name))
            })
        });
        let Some(directory) = directory else {
            missing.push(name);
            continue;
        };
        let Ok(Some(package)) = read_package(&directory) else {
            missing.push(name);
            continue;
        };
        let files = match collect_package_files(
            &directory,
            workspace.is_some(),
            package.files.as_deref(),
        ) {
            Ok(files) => files,
            Err(_) => {
                missing.push(name);
                continue;
            }
        };
        for dependency in &package.dependencies {
            queue.push_back(dependency.clone());
        }
        materialized.insert(name, (directory, workspace.is_some(), files));
    }
    (materialized, missing)
}

fn image_path_for_package(name: &str, relative: &str) -> String {
    format!("node_modules/{name}/{relative}")
}

fn package_name_from_image_path(path: &str) -> Option<String> {
    let rest = path.strip_prefix("node_modules/")?;
    if rest.starts_with('@') {
        let mut parts = rest.split('/');
        Some(format!("{}/{}", parts.next()?, parts.next()?))
    } else {
        rest.split('/').next().map(str::to_owned)
    }
}

fn relative_or_package(request: &str, importer: &str) -> String {
    if request.starts_with("./") || request.starts_with("../") {
        let base = importer.rsplit_once('/').map(|(dir, _)| dir).unwrap_or("");
        let mut parts: Vec<&str> = base.split('/').filter(|part| !part.is_empty()).collect();
        for part in request.split('/') {
            match part {
                "" | "." => {}
                ".." => {
                    parts.pop();
                }
                other => parts.push(other),
            }
        }
        parts.join("/")
    } else {
        let root = if request.starts_with('@') {
            let mut pieces = request.split('/');
            format!(
                "{}/{}",
                pieces.next().unwrap_or(""),
                pieces.next().unwrap_or("")
            )
        } else {
            request.split('/').next().unwrap_or(request).into()
        };
        format!("node_modules/{root}")
    }
}

fn reachability_filter(files: &ImageFiles) -> (ImageFiles, usize, BTreeSet<String>) {
    let mut alive = BTreeSet::new();
    let mut unresolved = BTreeSet::new();
    let mut queue = VecDeque::new();
    for path in files
        .keys()
        .filter(|path| path.ends_with(".js") || path.ends_with(".cjs"))
    {
        if path.ends_with("/lib/index.js")
            || path.ends_with("/lib/bin.js")
            || path.ends_with("/bin.js")
        {
            queue.push_back(path.clone());
        }
    }
    let extensions = [
        "",
        ".js",
        ".json",
        ".mjs",
        ".cjs",
        "/index.js",
        "/index.json",
        "/index.mjs",
        "/index.cjs",
    ];
    while let Some(path) = queue.pop_front() {
        if !alive.insert(path.clone()) {
            continue;
        }
        let Some(bytes) = files.get(&path) else {
            continue;
        };
        let Ok(source) = std::str::from_utf8(bytes) else {
            continue;
        };
        for request in scan_module_requests(source) {
            if request.starts_with("node:")
                || request.starts_with("mock:")
                || request.starts_with("external:")
            {
                continue;
            }
            let base = relative_or_package(&request, &path);
            let mut hit = None;
            for suffix in extensions {
                let candidate = format!("{base}{suffix}");
                if files.contains_key(&candidate) {
                    hit = Some(candidate);
                    break;
                }
            }
            if let Some(hit) = hit {
                queue.push_back(hit);
            } else if !request.starts_with('.') {
                unresolved.insert(request);
            }
        }
    }
    // Never drop non-JS assets. Only JavaScript is subject to reachability.
    let mut out = ImageFiles::new();
    let mut dropped = 0;
    for (path, bytes) in files.iter() {
        let javascript = path.ends_with(".js") || path.ends_with(".mjs") || path.ends_with(".cjs");
        if !javascript || alive.contains(path) || page_asset(&path) {
            out.insert(path.clone(), bytes.clone());
        } else {
            dropped += 1;
        }
    }
    (out, dropped, unresolved)
}

/// Pack the configured roster into a deterministic base image and one archive per page chunk.
pub fn pack(options: &PackOptions) -> anyhow::Result<PackResult> {
    let (materialized, missing) = materialize_closure(options);
    let mut files = ImageFiles::new();
    let mut package_counts = BTreeMap::new();
    let mut workspace_count = 0;
    for (name, (_, is_workspace, package_files)) in &materialized {
        if *is_workspace {
            workspace_count += 1;
        }
        package_counts.insert(name.clone(), package_files.len());
        for (relative, bytes) in package_files {
            insert_file(
                &mut files,
                image_path_for_package(name, relative),
                bytes.clone(),
            );
        }
    }
    for tree in &options.config_trees {
        let tree_files = collect_tree(&tree.directory, |path| !excluded(path), true)?;
        for (relative, bytes) in tree_files {
            insert_file(
                &mut files,
                format!("{}/{relative}", tree.mount.trim_matches('/')),
                bytes,
            );
        }
    }
    if let Some(installation) = &options.installation {
        insert_file(
            &mut files,
            format!("node_modules/{}/package.json", installation.name),
            fs::read(&installation.manifest)?,
        );
    }
    if let Some(patch) = &options.home_patch_yaml {
        insert_file(
            &mut files,
            HOME_PATCH_PATH.into(),
            patch.clone().into_bytes(),
        );
    }
    for directory in &options.empty_directories {
        insert_file(
            &mut files,
            directory.trim_end_matches('/').to_owned() + "/",
            vec![],
        );
    }

    let (mut files, dropped, unresolved) = reachability_filter(&files);
    let mut rewritten = 0;
    let mut unsupported = vec![];
    let mut page_bundles = vec![];
    for (path, bytes) in files.clone() {
        if !(path.ends_with(".js") || path.ends_with(".mjs")) || page_asset(&path) {
            if page_asset(&path) {
                page_bundles.push(path.clone());
            }
            continue;
        }
        if let Ok(source) = std::str::from_utf8(&bytes) {
            let (lowered, did_rewrite, did_unsupported) = lower_module_source(&path, source);
            if did_rewrite {
                rewritten += 1;
                files.insert(
                    path.clone(),
                    format!("{lowered}\n//# sourceURL=webworker:{path}\n").into_bytes(),
                );
            }
            if did_unsupported {
                unsupported.push(path.clone());
            }
        }
    }

    // Move page chunks out of the eagerly-loaded base image, one lazy archive each.
    let page_paths: Vec<String> = files
        .keys()
        .filter(|path| page_asset(path))
        .cloned()
        .collect();
    let mut lazy_archives = vec![];
    let mut manifest_lazy = vec![];
    for path in page_paths {
        let Some(bytes) = files.remove(&path) else {
            continue;
        };
        let entries = vec![(path.clone(), bytes.clone())];
        let tar = pack_tar(&entries).map_err(anyhow::Error::msg)?;
        let image = compress_image(&tar)?;
        let name = format!("{IMAGE_LAZY_DIRECTORY}/{}.tar.gz", sha256(&image));
        manifest_lazy.push(ImageLazyArchive {
            archive: name.clone(),
            files: vec![ImageLazyFile {
                path: path.clone(),
                size: bytes.len() as u64,
            }],
        });
        lazy_archives.push(PackedLazyArchive {
            name,
            image,
            files: vec![path],
        });
    }

    let javascript_entries = files
        .keys()
        .filter(|path| path.ends_with(".js") || path.ends_with(".mjs") || path.ends_with(".cjs"))
        .count();
    let manifest = ImageManifest {
        root: options.root.clone(),
        profile: options.profile.clone(),
        installation: options
            .installation
            .as_ref()
            .map(|installation| installation.name.clone()),
        lowered: dsh_experimental_webworker_runtime::units::u052a::image_layout::LOWERING_VERSION
            .into(),
        javascript_entries: javascript_entries as u64,
        visited_entries: javascript_entries as u64,
        rewritten_entries: rewritten as u64,
        lazy: manifest_lazy,
    };
    insert_file(
        &mut files,
        MANIFEST_PATH.into(),
        encode_image_manifest(&manifest)?.into_bytes(),
    );
    let entries: Vec<(String, Vec<u8>)> = files.clone().into_iter().collect();
    let tar = pack_tar(&entries).map_err(anyhow::Error::msg)?;
    let image = compress_image(&tar)?;
    Ok(PackResult {
        image,
        files,
        lazy_archives,
        packages: package_counts,
        workspace_packages: workspace_count,
        roster: options.roster.clone(),
        missing,
        executables: vec![],
        page_bundles,
        javascript_entries,
        dropped_javascript_entries: dropped,
        unresolved_external_requests: unresolved.into_iter().collect(),
        rewritten_entries: rewritten,
        unsupported_entries: unsupported,
        contract: dsh_experimental_webworker_runtime::units::u052a::image_layout::LOWERING_VERSION
            .into(),
    })
}

#[derive(Debug, Clone)]
pub struct PackOverlayResult {
    pub image: Vec<u8>,
    pub files: ImageFiles,
}

/// Pack one deterministic data overlay. Overlay mounts are deliberately byte/data-only:
/// executability and file identity are supplied by the runtime host, not by this artifact.
pub fn pack_overlay(files: ImageFiles) -> anyhow::Result<PackOverlayResult> {
    for path in files.keys() {
        if path.starts_with('/')
            || path
                .split('/')
                .any(|part| part.is_empty() || part == "." || part == "..")
        {
            anyhow::bail!("webworker overlay: path {path:?} is not a safe relative path");
        }
    }
    let entries: Vec<(String, Vec<u8>)> = files.clone().into_iter().collect();
    let image = compress_image(&pack_tar(&entries).map_err(anyhow::Error::msg)?)?;
    Ok(PackOverlayResult { image, files })
}
