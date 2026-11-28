use std::{
    collections::{BTreeSet, HashMap},
    fs, io,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

#[derive(Debug, Clone)]
pub struct LoadedModule {
    pub file: PathBuf,
    pub dependencies: Vec<PathBuf>,
    pub entries: Vec<String>,
    pub host_owned: bool,
    pub unmanaged: bool,
    pub profile_owned: bool,
    pub failed: bool,
}

#[derive(Debug, Default)]
pub struct ModuleGraph {
    pub modules: Vec<LoadedModule>,
    pub profile_roots: Vec<PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PendingReason {
    HostModule,
    UnmanagedPlugin,
    /// Loaded modules could not be compared with disk or their replacement
    /// could not be planned, so changed files keep their previous code.
    ModuleComparison,
}

impl std::fmt::Display for PendingReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::HostModule => "host-module",
            Self::UnmanagedPlugin => "unmanaged-plugin",
            Self::ModuleComparison => "module-comparison",
        })
    }
}

#[derive(Debug)]
pub struct PendingModule {
    pub file: PathBuf,
    pub reason: PendingReason,
}

#[derive(Debug, Default)]
pub struct Replacement {
    pub modules: BTreeSet<PathBuf>,
    pub manifests: BTreeSet<PathBuf>,
    pub entries: BTreeSet<String>,
    pub failed: BTreeSet<PathBuf>,
    pub pending: Vec<PendingModule>,
}

impl ModuleGraph {
    pub fn plan(&self, stale: &[PathBuf]) -> Replacement {
        let mut importers: HashMap<&Path, Vec<&Path>> = HashMap::new();
        let mut loaded = HashMap::new();
        for module in &self.modules {
            let file = module.file.as_path();
            loaded.insert(file, module);
            for dependency in &module.dependencies {
                importers.entry(dependency).or_default().push(file);
            }
        }
        let mut plan = Replacement::default();
        for file in stale {
            let mut queue = vec![file.as_path()];
            let mut affected = BTreeSet::new();
            while let Some(path) = queue.pop() {
                if affected.insert(path) {
                    queue.extend(importers.get(path).into_iter().flatten().copied());
                }
            }
            let running: Vec<_> = affected
                .iter()
                .filter_map(|path| loaded.get(path))
                .collect();
            let reason = if running.iter().any(|module| module.host_owned) {
                Some(PendingReason::HostModule)
            } else if running.iter().any(|module| module.unmanaged) {
                Some(PendingReason::UnmanagedPlugin)
            } else {
                None
            };
            if let Some(reason) = reason {
                plan.pending.push(PendingModule {
                    file: file.clone(),
                    reason,
                });
                continue;
            }
            plan.modules
                .extend(affected.into_iter().map(Path::to_owned));
            for module in running {
                plan.entries.extend(module.entries.iter().cloned());
            }
            let root = self
                .profile_roots
                .iter()
                .filter(|root| file.starts_with(root))
                .max_by_key(|root| root.components().count());
            if let Some(root) = root {
                // Like `packageManifests` in the source, only manifests that
                // exist on disk are expired.
                plan.manifests.extend(
                    file.ancestors()
                        .skip(1)
                        .take_while(|directory| directory.starts_with(root))
                        .map(|directory| directory.join("package.json"))
                        .filter(|candidate| candidate.try_exists().unwrap_or(false)),
                );
            }
        }
        plan
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Stamp {
    modified: SystemTime,
    size: u64,
    #[cfg(unix)]
    inode: u64,
}

impl Stamp {
    pub(super) fn read(path: &Path) -> io::Result<Self> {
        let metadata = fs::metadata(path)?;
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;
        Ok(Self {
            modified: metadata.modified()?,
            size: metadata.len(),
            #[cfg(unix)]
            inode: metadata.ino(),
        })
    }
}

/// The current time of the clock the operating system stamps local file
/// writes with, read from a new marker file that is removed again. The system
/// clock and file timestamps can differ by a clock tick in either direction,
/// so module files are compared with this time; when no marker can be
/// created, the system clock is used. Ported from `ModuleFiles.now()`.
pub(super) fn file_clock_now() -> SystemTime {
    let base = std::env::temp_dir();
    let unique = format!(
        "dsh-hmr-clock-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or_default()
    );
    let directory = base.join(unique);
    if fs::create_dir(&directory).is_err() {
        // An unwritable temporary directory leaves the less precise system clock.
        return SystemTime::now();
    }
    let marker = directory.join("now");
    let stamped = fs::write(&marker, "")
        .ok()
        .and_then(|()| fs::metadata(&marker).ok())
        .and_then(|metadata| metadata.modified().ok());
    let _removed = fs::remove_dir_all(&directory);
    stamped.unwrap_or_else(SystemTime::now)
}

pub(super) struct Identities {
    files: HashMap<PathBuf, Option<Stamp>>,
    observed_at: SystemTime,
}

impl Default for Identities {
    fn default() -> Self {
        Self {
            files: HashMap::new(),
            observed_at: SystemTime::now(),
        }
    }
}

pub(super) struct Comparison {
    pub stale: Vec<PathBuf>,
    seen: HashMap<PathBuf, Option<Stamp>>,
    at: SystemTime,
}

fn profile_modules(graph: &ModuleGraph) -> impl Iterator<Item = &PathBuf> {
    graph
        .modules
        .iter()
        .filter(|module| module.profile_owned)
        .map(|module| &module.file)
}

impl Identities {
    pub fn observe(&mut self, graph: &ModuleGraph) {
        self.observed_at = file_clock_now();
        self.files = profile_modules(graph)
            .map(|file| (file.clone(), Stamp::read(file).ok()))
            .collect();
    }

    pub fn compare(&self, graph: &ModuleGraph) -> Comparison {
        let at = file_clock_now();
        let mut stale = Vec::new();
        let mut seen = HashMap::new();
        let floor = self
            .observed_at
            .checked_sub(Duration::from_secs(2))
            .unwrap_or(self.observed_at);
        for file in profile_modules(graph) {
            let observed = Stamp::read(file).ok();
            let changed = match (&observed, self.files.get(file)) {
                (None, _) => true,
                (_, Some(previous)) => &observed != previous,
                (Some(observed), None) => observed.modified >= floor,
            };
            if changed {
                stale.push(file.clone());
            }
            seen.insert(file.clone(), observed);
        }
        Comparison { stale, seen, at }
    }

    pub fn record(
        &mut self,
        graph: &ModuleGraph,
        mut compared: Comparison,
        pending: &[PendingModule],
    ) {
        let retained: BTreeSet<_> = pending.iter().map(|module| &module.file).collect();
        self.files = profile_modules(graph)
            .map(|file| {
                let observed = if retained.contains(file) {
                    self.files.get(file).cloned().flatten()
                } else if let Some(observed) = compared.seen.remove(file) {
                    observed
                } else {
                    Stamp::read(file)
                        .ok()
                        .filter(|stamp| stamp.modified <= compared.at)
                };
                (file.clone(), observed)
            })
            .collect();
        self.observed_at = compared.at;
    }

    pub fn refresh(&mut self, files: &BTreeSet<PathBuf>) {
        for file in files {
            self.files.insert(file.clone(), Stamp::read(file).ok());
        }
    }
}
