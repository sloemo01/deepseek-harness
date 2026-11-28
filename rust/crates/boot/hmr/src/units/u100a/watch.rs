use super::{Hmr, ProfileFiles, Reconciliation, TransactionError, WatchConfig, modules::Stamp};
use dsh_boot_cmdline::units::u100a::AppReady;
use dsh_prelude::{
    anyhow::{Context, Result, ensure},
    serde_json::Value,
    tokio::{
        self,
        sync::watch,
        time::{self, Instant, MissedTickBehavior},
    },
    tracing,
};
use globset::{Glob, GlobSet, GlobSetBuilder};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    future::Future,
    io,
    path::{Component, Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use walkdir::WalkDir;

pub(super) struct Inputs {
    config: WatchConfig,
    ignored: GlobSet,
    exact: BTreeSet<PathBuf>,
    baseline: BTreeMap<PathBuf, Stamp>,
}

impl Inputs {
    pub fn new(mut config: WatchConfig) -> Result<Self> {
        ensure!(
            !config.interval.is_zero(),
            "HMR watch interval must be positive"
        );
        config.base = fs::canonicalize(&config.base)?;
        for root in &mut config.roots {
            *root = canonical_missing(&config.base.join(&root))?;
        }
        let mut builder = GlobSetBuilder::new();
        for pattern in &config.ignored {
            builder.add(Glob::new(pattern)?);
        }
        let mut exact = BTreeSet::new();
        if let Some(profile) = &mut config.profile {
            profile.manifest = canonical_missing(&config.base.join(&profile.manifest))?;
            exact.insert(profile.manifest.clone());
            let mut patches = Vec::new();
            for path in &profile.patches {
                let path = canonical_missing(&config.base.join(path))?;
                if exact.insert(path.clone()) {
                    patches.push(path);
                }
            }
            profile.patches = patches;
        }
        let mut input = Self {
            config,
            ignored: builder.build()?,
            exact,
            baseline: BTreeMap::new(),
        };
        input.baseline = input.snapshot()?;
        Ok(input)
    }

    fn snapshot(&self) -> Result<BTreeMap<PathBuf, Stamp>> {
        let mut files = BTreeMap::new();
        for root in &self.config.roots {
            if !root.try_exists()? {
                continue;
            }
            let paths = WalkDir::new(root).into_iter().filter_entry(|entry| {
                let path = entry.path();
                !self
                    .ignored
                    .is_match(path.strip_prefix(&self.config.base).unwrap_or(path))
            });
            for entry in paths {
                let entry = match entry {
                    Ok(entry) => entry,
                    Err(error)
                        if error
                            .io_error()
                            .is_some_and(|cause| cause.kind() == io::ErrorKind::NotFound) =>
                    {
                        continue;
                    }
                    Err(error) => return Err(error.into()),
                };
                if !entry.file_type().is_file() {
                    continue;
                }
                let path = entry.into_path();
                if self.exact.contains(&path) {
                    continue;
                }
                match Stamp::read(&path) {
                    Ok(stamp) => {
                        files.insert(path, stamp);
                    }
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                    Err(error) => return Err(error.into()),
                }
            }
        }
        Ok(files)
    }

    pub fn exact(&self) -> &BTreeSet<PathBuf> {
        &self.exact
    }

    pub fn config(&self) -> &WatchConfig {
        &self.config
    }
}

pub(super) fn canonical_missing(path: &Path) -> io::Result<PathBuf> {
    let mut normalized = PathBuf::new();
    for part in path.components() {
        match part {
            Component::ParentDir => {
                normalized.pop();
            }
            Component::CurDir => {}
            _ => normalized.push(part),
        }
    }
    fn from_parent(path: &Path) -> io::Result<PathBuf> {
        match fs::canonicalize(path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
                    return Err(error);
                };
                let parent = from_parent(parent)?;
                if parent.try_exists()? && !parent.is_dir() {
                    return Err(io::Error::new(
                        io::ErrorKind::NotADirectory,
                        "config watch parent is not a directory",
                    ));
                }
                Ok(parent.join(name))
            }
            result => result,
        }
    }
    from_parent(&normalized)
}

#[derive(PartialEq, Eq)]
struct ProfileState {
    bundles: Vec<String>,
    contents: Vec<Option<Vec<u8>>>,
}

fn read_optional(path: &Path) -> io::Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(contents) => Ok(Some(contents)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

impl ProfileState {
    fn read(profile: &ProfileFiles) -> Result<Self> {
        let bundles = if let Some(contents) = read_optional(&profile.manifest)? {
            let manifest: Value =
                dsh_prelude::serde_json::from_slice(&contents).with_context(|| {
                    format!("reading profile manifest {}", profile.manifest.display())
                })?;
            manifest
                .pointer("/dsh/profile/bundles")
                .cloned()
                .map(dsh_prelude::serde_json::from_value)
                .transpose()?
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let contents = profile
            .patches
            .iter()
            .map(|path| read_optional(path))
            .collect::<io::Result<_>>()?;
        Ok(Self { bundles, contents })
    }
}

async fn stopping(closed: &mut watch::Receiver<bool>, stop: &mut watch::Receiver<bool>) {
    tokio::select! {
        _ = closed.wait_for(|closed| *closed) => {}
        _ = stop.wait_for(|stop| *stop) => {}
    }
}

fn report(result: Reconciliation) {
    if let Some(reason) = result.restart_reason {
        tracing::warn!("restart required: {reason}");
    }
    if !result.pending.is_empty() {
        let files: Vec<_> = result
            .pending
            .iter()
            .map(|item| format!("{} ({})", item.file.display(), item.reason))
            .collect();
        tracing::warn!(
            "changed modules keep running their previous code until a restart: {files:?}"
        );
    }
    for warning in result.warnings {
        tracing::warn!("{warning}");
    }
}

pub(super) async fn run_exact<F, Fut>(
    path: PathBuf,
    interval: Duration,
    refresh: F,
    hmr: Arc<Hmr>,
    mut closed: watch::Receiver<bool>,
    mut stop: watch::Receiver<bool>,
) where
    F: Fn() -> Fut,
    Fut: Future<Output = Result<()>>,
{
    let mut previous = None;
    let mut interval = time::interval(interval);
    interval.set_missed_tick_behavior(MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            biased;
            _ = stopping(&mut closed, &mut stop) => return,
            _ = interval.tick() => {}
        }
        let filename = path.clone();
        let result = hmr
            .run_exclusive(async {
                if *stop.borrow() {
                    return Ok(());
                }
                let state = tokio::task::spawn_blocking(move || read_optional(&filename)).await??;
                if previous != state {
                    previous = state;
                    refresh().await?;
                }
                Ok(())
            })
            .await;
        if let Err(error) = result {
            if error.is::<TransactionError>() {
                return;
            }
            tracing::warn!(%error, path = %path.display(), "config reload failed");
        }
    }
}

pub(super) async fn run(
    mut input: Inputs,
    hmr: Arc<Hmr>,
    ready: Option<Arc<AppReady>>,
    mut closed: watch::Receiver<bool>,
    mut stop: watch::Receiver<bool>,
) {
    // Capture pre-ready inputs so edits during startup are reconciled afterwards.
    let mut files = std::mem::take(&mut input.baseline);
    let input = Arc::new(input);
    if let Some(ready) = ready {
        tokio::select! {
            biased;
            _ = stopping(&mut closed, &mut stop) => return,
            ready = ready.ready() => if !ready { return; },
        }
    }
    if let Err(error) = hmr.run_exclusive(hmr.observe_startup()).await {
        tracing::warn!(%error, "recording initial module generation failed");
    }
    let mut profile_state = input.config.profile.as_ref().map(|profile| ProfileState {
        bundles: profile.started_bundles.clone(),
        contents: vec![None; profile.patches.len()],
    });
    let mut profile_error = None;
    let mut paths = BTreeSet::new();
    let mut deadline = None;
    let mut interval = time::interval(input.config.interval);
    interval.set_missed_tick_behavior(MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            biased;
            _ = stopping(&mut closed, &mut stop) => return,
            _ = interval.tick() => {
                let scanner = input.clone();
                match tokio::task::spawn_blocking(move || scanner.snapshot()).await {
                    Ok(Ok(current)) => {
                        let changes: BTreeSet<_> = current.iter()
                            .filter(|(path, stamp)| files.get(*path) != Some(stamp))
                            .map(|(path, _)| path.clone())
                            .chain(files.keys().filter(|path| !current.contains_key(*path)).cloned())
                            .collect();
                        if !changes.is_empty() {
                            paths.extend(changes);
                            deadline = Some(Instant::now() + input.config.debounce);
                        }
                        files = current;
                    }
                    Ok(Err(error)) => tracing::warn!(%error, "reading HMR watch roots failed"),
                    Err(error) => tracing::warn!(%error, "reading HMR watch task failed"),
                }
                if let Some(profile) = &input.config.profile {
                    let profile = profile.clone();
                    let result = hmr.run_exclusive(async {
                        let state = tokio::task::spawn_blocking(move || ProfileState::read(&profile)).await??;
                        if profile_state.as_ref() == Some(&state) { return Ok(()); }
                        profile_state = Some(state);
                        report(hmr.reconcile_current(&[]).await?);
                        Ok(())
                    }).await;
                    match result {
                        Ok(()) => profile_error = None,
                        Err(error) if error.is::<TransactionError>() => return,
                        Err(error) => {
                            let message = error.to_string();
                            if profile_error.as_ref() != Some(&message) {
                                tracing::warn!(%error, "profile reload failed");
                                profile_error = Some(message);
                            }
                        }
                    }
                }
            }
            _ = async { time::sleep_until(deadline.expect("active deadline")).await }, if deadline.is_some() => {
                deadline = None;
                let batch = std::mem::take(&mut paths).into_iter().collect();
                if let Err(error) = hmr.run_exclusive(hmr.reload_paths(batch)).await {
                    if error.is::<TransactionError>() { return; }
                    tracing::warn!(%error, "module reload failed");
                }
            }
        }
    }
}
