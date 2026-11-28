//! Provider concurrency and kit rendering/font configuration.

use std::path::{Component, PathBuf};

use dsh_prelude::serde::{Deserialize, Serialize};

fn normalize_path(path: PathBuf) -> PathBuf {
    let mut normalized = PathBuf::new();
    let mut depth = 0usize;
    let mut anchored = false;
    for component in path.components() {
        match component {
            Component::Prefix(prefix) => {
                normalized.push(prefix.as_os_str());
                anchored = true;
            }
            Component::RootDir => {
                normalized.push(component.as_os_str());
                anchored = true;
            }
            Component::CurDir => {}
            Component::ParentDir => {
                if depth > 0 {
                    normalized.pop();
                    depth -= 1;
                } else if !anchored {
                    normalized.push(component.as_os_str());
                }
            }
            Component::Normal(part) => {
                normalized.push(part);
                depth += 1;
            }
        }
    }
    normalized
}

fn expand_home(path: &str, home: &str) -> String {
    if path == "~" {
        home.to_owned()
    } else if let Some(rest) = path.strip_prefix("~/") {
        PathBuf::from(home)
            .join(rest)
            .to_string_lossy()
            .into_owned()
    } else if let Some(rest) = path.strip_prefix("~\\") {
        PathBuf::from(home)
            .join(rest)
            .to_string_lossy()
            .into_owned()
    } else {
        path.to_owned()
    }
}

fn resolve_path(path: String) -> PathBuf {
    let mut path = PathBuf::from(path);
    if !path.is_absolute()
        && let Ok(current) = std::env::current_dir()
    {
        path = current.join(path);
    }
    normalize_path(path)
}

fn default_home() -> PathBuf {
    let home = std::env::var_os("HOME")
        .filter(|value| !value.is_empty())
        .or_else(|| std::env::var_os("USERPROFILE").filter(|value| !value.is_empty()))
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    if let Some(configured) = std::env::var("DSH_HOME")
        .ok()
        .filter(|value| !value.trim().is_empty())
    {
        return resolve_path(expand_home(&configured, &home.to_string_lossy()));
    }
    home.join(".dsh")
}

/// Provider concurrency and kit rendering/font configuration.
///
/// Values correspond to the validated TypeScript `Config` schema; construction with
/// [`Config::default`] uses the deployment defaults.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct Config {
    /// Maximum simultaneous conversions; queued callers remain cancellable.
    pub max_concurrent_conversions: u64,
    /// Maximum metadata-only jobs awaiting source admission.
    pub max_queued_jobs: u64,
    /// Maximum outstanding conversion readers.
    pub max_readers: u64,
    /// Maximum reserved bytes across admitted source reads and conversions.
    pub max_source_bytes: u64,
    /// Maximum concurrent background jobs; zero refuses speculative work.
    pub max_background_conversions: u64,
    /// Maximum retained content-addressed outputs.
    pub max_cached_entries: u64,
    /// Maximum retained output bytes.
    pub max_cached_bytes: u64,
    /// Maximum retained source-version aliases to cached content.
    pub max_source_entries: u64,
    /// Absolute directory for converted and recalculated files.
    pub output_directory: String,
    /// Milliseconds a converted or recalculated file is kept.
    pub output_retention_ms: u64,
    /// Maximum bytes across retained converted and recalculated files.
    pub max_output_store_bytes: u64,
    /// Conversion deadline in milliseconds; excludes the queue.
    pub timeout_ms: u64,
    /// Maximum authorized source bytes.
    pub max_input_bytes: u64,
    /// Maximum complete PDF, converted, or recalculated file bytes.
    pub max_output_bytes: u64,
    /// Image resolution in DPI of PDF exports.
    pub max_image_resolution: u64,
    /// Maximum OOXML ZIP entries.
    pub max_archive_entries: u64,
    /// Maximum total declared uncompressed OOXML bytes.
    pub max_uncompressed_bytes: u64,
    /// Absolute font roots; omission uses the kit's platform defaults.
    pub font_directories: Option<Vec<String>>,
    /// Ordered font-family preference groups; omission retains the kit defaults.
    pub font_fallbacks: Option<Vec<Vec<String>>>,
    /// Maximum physical font files indexed by each converter.
    pub max_font_files: u64,
    /// Maximum individual font-file bytes.
    pub max_font_file_bytes: u64,
    /// Maximum original font bytes loaded for a conversion.
    pub max_loaded_font_bytes: u64,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            max_concurrent_conversions: 2,
            max_queued_jobs: 8,
            max_readers: 32,
            max_source_bytes: 104_857_600,
            max_background_conversions: 1,
            max_cached_entries: 8,
            max_cached_bytes: 134_217_728,
            max_source_entries: 64,
            output_directory: default_home()
                .join("office-kit")
                .join("outputs")
                .to_string_lossy()
                .into_owned(),
            output_retention_ms: 24 * 60 * 60 * 1000,
            max_output_store_bytes: 512 * 1024 * 1024,
            timeout_ms: 60_000,
            max_input_bytes: 50 * 1024 * 1024,
            max_output_bytes: 100 * 1024 * 1024,
            max_image_resolution: 192,
            max_archive_entries: 10_000,
            max_uncompressed_bytes: 250 * 1024 * 1024,
            font_directories: None,
            font_fallbacks: None,
            max_font_files: 20_000,
            max_font_file_bytes: 256 * 1024 * 1024,
            max_loaded_font_bytes: 512 * 1024 * 1024,
        }
    }
}

impl Config {
    /// Validate the invariants the TypeScript configuration schema and provider enforce before use.
    pub fn validate(&self) -> Result<(), String> {
        fn at_least(name: &str, value: u64, minimum: u64) -> Result<(), String> {
            if value < minimum {
                Err(format!("{name} must be at least {minimum}."))
            } else {
                Ok(())
            }
        }
        fn at_most(name: &str, value: u64, maximum: u64) -> Result<(), String> {
            if value > maximum {
                Err(format!("{name} must be at most {maximum}."))
            } else {
                Ok(())
            }
        }
        at_least(
            "maxConcurrentConversions",
            self.max_concurrent_conversions,
            1,
        )?;
        at_least("maxQueuedJobs", self.max_queued_jobs, 1)?;
        at_least("maxReaders", self.max_readers, 1)?;
        at_least("maxSourceBytes", self.max_source_bytes, 1)?;
        at_least("maxCachedEntries", self.max_cached_entries, 1)?;
        at_least("maxCachedBytes", self.max_cached_bytes, 1)?;
        at_least("maxSourceEntries", self.max_source_entries, 1)?;
        at_least("outputRetentionMs", self.output_retention_ms, 1)?;
        at_most("outputRetentionMs", self.output_retention_ms, 2_147_483_647)?;
        at_least("maxOutputStoreBytes", self.max_output_store_bytes, 1)?;
        at_least("timeoutMs", self.timeout_ms, 1)?;
        at_most("timeoutMs", self.timeout_ms, 2_147_483_647)?;
        at_least("maxInputBytes", self.max_input_bytes, 1)?;
        at_least("maxOutputBytes", self.max_output_bytes, 1)?;
        at_least("maxImageResolution", self.max_image_resolution, 1)?;
        at_most(
            "maxImageResolution",
            self.max_image_resolution,
            2_147_483_647,
        )?;
        at_least("maxArchiveEntries", self.max_archive_entries, 1)?;
        at_least("maxUncompressedBytes", self.max_uncompressed_bytes, 1)?;
        at_least("maxFontFiles", self.max_font_files, 1)?;
        at_least("maxFontFileBytes", self.max_font_file_bytes, 1)?;
        at_least("maxLoadedFontBytes", self.max_loaded_font_bytes, 1)?;
        if self.output_directory.is_empty() {
            return Err("outputDirectory must not be empty.".to_owned());
        }
        if self
            .font_directories
            .as_ref()
            .is_some_and(|paths| paths.iter().any(|path| !PathBuf::from(path).is_absolute()))
        {
            return Err("fontDirectories must contain absolute paths.".to_owned());
        }
        if self
            .font_directories
            .as_ref()
            .is_some_and(|paths| paths.iter().any(String::is_empty))
        {
            return Err("fontDirectories must not contain empty paths.".to_owned());
        }
        if self.font_fallbacks.as_ref().is_some_and(|groups| {
            groups
                .iter()
                .any(|group| group.len() < 2 || group.iter().any(|family| family.trim().is_empty()))
        }) {
            return Err(
                "fontFallbacks must contain groups of at least two non-empty font families."
                    .to_owned(),
            );
        }
        if self.max_source_bytes < self.max_input_bytes {
            return Err("maxSourceBytes must be at least maxInputBytes.".to_owned());
        }
        if !PathBuf::from(&self.output_directory).is_absolute() {
            return Err("outputDirectory must be an absolute path.".to_owned());
        }
        Ok(())
    }
}
