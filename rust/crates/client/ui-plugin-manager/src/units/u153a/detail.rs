//! Bundle detail read identities, invalidation, and authenticated image URLs.

use std::{
    cell::RefCell,
    collections::{HashMap, hash_map::Entry},
    rc::Rc,
    sync::Arc,
};

use dsh_prelude::{
    futures::future::LocalBoxFuture,
    serde::{Deserialize, Serialize},
    serde_json,
    tokio::sync::watch,
};
use dsh_ui_prelude::gpui::{App, Window, http_client::Url};

use super::registry::NPMMIRROR_REGISTRY;

/// Relative to the application's mounted base URL.
pub const DETAIL_FILE_ROUTE: &str = "api/plugin-manager/detail-file";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub enum DetailOrigin {
    Locale,
    Readme,
}

/// Wire response from `pluginManager/readBundleDetail`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    crate = "dsh_prelude::serde",
    tag = "status",
    rename_all = "kebab-case"
)]
pub enum BundleDetail {
    Found {
        origin: DetailOrigin,
        path: String,
        markdown: String,
    },
    None,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub enum DetailFailure {
    TooLarge,
    Network,
    Denied,
    GitUnavailable,
    Invalid,
    Other,
}

impl DetailFailure {
    pub fn from_remote(code: &str, reason: Option<&str>) -> Self {
        match (code, reason) {
            ("plugin-manager/detail-unavailable", Some("too-large")) => Self::TooLarge,
            ("plugin-manager/detail-unavailable", Some("network")) => Self::Network,
            ("plugin-manager/detail-unavailable", Some("denied")) => Self::Denied,
            ("plugin-manager/detail-unavailable", Some("git-unavailable")) => Self::GitUnavailable,
            ("plugin-manager/detail-unavailable", Some("invalid")) => Self::Invalid,
            _ => Self::Other,
        }
    }

    pub fn locale_key(self) -> &'static str {
        match self {
            Self::TooLarge => "detailTooLarge",
            Self::Network => "detailNetwork",
            Self::Invalid => "detailInvalid",
            Self::Denied | Self::GitUnavailable | Self::Other => "detailFailed",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DetailState {
    Loading,
    Ready(BundleDetail),
    Error(DetailFailure),
}

/// A read is unique to the bundle's installed or offered version and display language.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct DetailKey {
    pub name: String,
    pub version: Option<String>,
    pub language: String,
}

impl DetailKey {
    pub fn new(name: &str, version: Option<&str>, language: &str) -> Self {
        Self {
            name: name.into(),
            version: version.map(str::to_owned),
            language: language.into(),
        }
    }

    /// String key used by the legacy snapshot: `[name, versionOrNull, language]`.
    pub fn legacy_key(&self) -> String {
        serde_json::json!([self.name, self.version, self.language]).to_string()
    }
}

pub type DetailSnapshot = HashMap<DetailKey, DetailState>;

/// Opaque identity to carry across each asynchronous settlement.
#[derive(Debug)]
pub struct PendingDetail {
    key: DetailKey,
    sequence: u64,
}

/// First step of a new load. Only offered bundles compare registries.
#[derive(Debug)]
pub enum DetailCommand {
    Probe(PendingDetail),
    Read(ReadDetail),
}

/// Generated request for `pluginManager/readBundleDetail(name, language, { npmFileSources })`.
#[derive(Debug)]
pub struct ReadDetail {
    pub pending: PendingDetail,
    pub npm_file_sources: &'static [&'static str],
}

impl ReadDetail {
    pub fn key(&self) -> &DetailKey {
        &self.pending.key
    }
}

const MIRROR_SOURCE: &[&str] = &["npmmirror"];

/// The native page dispatches commands and feeds their answers back on its UI thread.
pub struct DetailController {
    snapshots: watch::Sender<Arc<DetailSnapshot>>,
    reads: HashMap<DetailKey, u64>,
    sequence: u64,
    npm_sources: &'static [&'static str],
    disposed: bool,
}

impl Default for DetailController {
    fn default() -> Self {
        Self {
            snapshots: watch::Sender::new(Arc::default()),
            reads: HashMap::new(),
            sequence: 0,
            npm_sources: &[],
            disposed: false,
        }
    }
}

impl DetailController {
    pub fn needs_load(&self, key: &DetailKey) -> bool {
        !self.disposed && !self.reads.contains_key(key)
    }

    pub fn snapshot(&self) -> Arc<DetailSnapshot> {
        self.snapshots.borrow().clone()
    }

    pub fn subscribe(&self) -> watch::Receiver<Arc<DetailSnapshot>> {
        self.snapshots.subscribe()
    }

    /// Start a missing read. An explicit retry can replace any previous read.
    pub fn begin(&mut self, key: DetailKey, from_npm: bool, retry: bool) -> Option<DetailCommand> {
        if self.disposed {
            return None;
        }
        let entry = self.reads.entry(key.clone());
        if !retry && matches!(entry, Entry::Occupied(_)) {
            return None;
        }
        self.sequence += 1;
        entry.insert_entry(self.sequence);
        if !matches!(self.snapshot().get(&key), Some(DetailState::Ready(_))) {
            self.publish(key.clone(), DetailState::Loading);
        }
        let pending = PendingDetail {
            key,
            sequence: self.sequence,
        };
        Some(if from_npm {
            DetailCommand::Probe(pending)
        } else {
            DetailCommand::Read(ReadDetail {
                pending,
                npm_file_sources: &[],
            })
        })
    }

    /// Ignore a superseded comparison before issuing the Host read. Pass no winner on an RPC failure.
    pub fn probe_finished(
        &mut self,
        pending: PendingDetail,
        winner: Option<&str>,
    ) -> Option<ReadDetail> {
        if !self.is_current(&pending) {
            return None;
        }
        self.npm_sources = if winner == Some(NPMMIRROR_REGISTRY) {
            MIRROR_SOURCE
        } else {
            &[]
        };
        Some(ReadDetail {
            pending,
            npm_file_sources: self.npm_sources,
        })
    }

    pub fn read_finished(
        &self,
        pending: PendingDetail,
        result: Result<BundleDetail, DetailFailure>,
    ) {
        if self.is_current(&pending) {
            self.publish(
                pending.key,
                match result {
                    Ok(detail) => DetailState::Ready(detail),
                    Err(failure) => DetailState::Error(failure),
                },
            );
        }
    }

    /// Invalidate request identities and keep settled documents visible while fetching replacements.
    pub fn reset(&mut self) {
        self.reads.clear();
        let mut current = (*self.snapshot()).clone();
        current.retain(|_, state| matches!(state, DetailState::Ready(_)));
        self.snapshots.send_replace(Arc::new(current));
    }

    /// Close publications from in-flight requests for this mount.
    pub fn dispose(&mut self) {
        self.disposed = true;
    }

    /// Preserve route mounting and URLSearchParams encoding. Absolute/protocol-relative/fragment
    /// destinations belong to the Markdown renderer.
    pub fn image(
        &self,
        base: &Url,
        name: &str,
        document: &str,
        path: &str,
        from_npm: bool,
    ) -> Option<Url> {
        let has_scheme = path.split_once(':').is_some_and(|(scheme, _)| {
            let mut chars = scheme.bytes();
            chars
                .next()
                .is_some_and(|first| first.is_ascii_alphabetic())
                && chars.all(|next| next.is_ascii_alphanumeric() || b"+.-".contains(&next))
        });
        if has_scheme || path.starts_with("//") || path.starts_with('#') {
            return None;
        }
        let mut url = base.join(DETAIL_FILE_ROUTE).ok()?;
        let mut query = url.query_pairs_mut();
        query
            .append_pair("bundle", name)
            .append_pair("document", document)
            .append_pair("path", path);
        if from_npm && !self.npm_sources.is_empty() {
            query.append_pair("sources", &self.npm_sources.join(","));
        }
        drop(query);
        Some(url)
    }

    fn is_current(&self, request: &PendingDetail) -> bool {
        !self.disposed && self.reads.get(&request.key) == Some(&request.sequence)
    }

    fn publish(&self, key: DetailKey, state: DetailState) {
        let mut snapshot = (*self.snapshot()).clone();
        snapshot.insert(key, state);
        self.snapshots.send_replace(Arc::new(snapshot));
    }
}

/// The native Remote bridge retains the existing method names and option encoding.
pub trait BundleDetailRemote {
    /// Call `pluginRegistryProbe/fastest`; an RPC failure has the same effect as no winner.
    fn fastest(&self) -> LocalBoxFuture<'static, Option<String>>;
    /// Call `pluginManager/readBundleDetail` and map a structured failure with `DetailFailure::from_remote`.
    fn read(
        &self,
        name: String,
        language: String,
        npm_file_sources: &'static [&'static str],
    ) -> LocalBoxFuture<'static, Result<BundleDetail, DetailFailure>>;
}

/// GPUI driver for the detail controller. Closing the owner prevents late publication.
pub struct BundleDetailReads {
    state: RefCell<DetailController>,
    remote: Rc<dyn BundleDetailRemote>,
}

impl BundleDetailReads {
    pub fn new(remote: Rc<dyn BundleDetailRemote>) -> Self {
        Self {
            state: RefCell::default(),
            remote,
        }
    }

    pub fn snapshot(&self) -> Arc<DetailSnapshot> {
        self.state.borrow().snapshot()
    }

    pub fn reset(&self) {
        self.state.borrow_mut().reset();
    }

    pub fn dispose(&self) {
        self.state.borrow_mut().dispose();
    }

    pub fn ensure(
        self: &Rc<Self>,
        key: &DetailKey,
        from_npm: bool,
        window: &mut Window,
        cx: &mut App,
    ) {
        if self.state.borrow().needs_load(key) {
            let reads = self.clone();
            let key = key.clone();
            window.defer(cx, move |window, cx| {
                reads.request(key, from_npm, false, window, cx)
            });
        }
    }

    pub fn retry(self: &Rc<Self>, key: DetailKey, from_npm: bool, window: &mut Window, cx: &App) {
        self.request(key, from_npm, true, window, cx);
    }

    pub fn image(
        &self,
        base: &Url,
        name: &str,
        document: &str,
        path: &str,
        from_npm: bool,
    ) -> Option<Url> {
        self.state
            .borrow()
            .image(base, name, document, path, from_npm)
    }

    fn request(
        self: &Rc<Self>,
        key: DetailKey,
        from_npm: bool,
        retry: bool,
        window: &mut Window,
        cx: &App,
    ) {
        let command = self.state.borrow_mut().begin(key, from_npm, retry);
        let Some(command) = command else {
            return;
        };
        window.refresh();
        let reads = Rc::downgrade(self);
        let remote = self.remote.clone();
        window
            .spawn(cx, async move |cx| {
                let request = match command {
                    DetailCommand::Read(request) => request,
                    DetailCommand::Probe(pending) => {
                        let winner = remote.fastest().await;
                        let Some(reads) = reads.upgrade() else {
                            return;
                        };
                        let Some(request) = reads
                            .state
                            .borrow_mut()
                            .probe_finished(pending, winner.as_deref())
                        else {
                            return;
                        };
                        request
                    }
                };
                let result = remote
                    .read(
                        request.key().name.clone(),
                        request.key().language.clone(),
                        request.npm_file_sources,
                    )
                    .await;
                if let Some(reads) = reads.upgrade() {
                    reads.state.borrow().read_finished(request.pending, result);
                    let _closed_window = cx.update(|window, _| window.refresh());
                }
            })
            .detach();
    }
}
