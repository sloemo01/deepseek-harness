//! Migration unit `u005c`: host filesystem backend of the directory-picker seam.
//!
//! This is the Rust port of `packages/host/directory-picker-browse/src/index.ts`.
//! The directory-picker service-definition crate is still a migration placeholder,
//! so this unit carries a narrow, explicitly documented facade of its public seam
//! types (`DirectoryEntry`, `DirectoryListing`, `DirectoryPickerError`, and the
//! browse capability shape). Integrators should replace only that facade when the
//! upstream definition unit lands; the filesystem behavior here is complete.
//! Likewise JavaScript's `AbortSignal` is represented by the reason-carrying,
//! monotonic [`AbortSignal`] facade below.

use std::cmp::Ordering;
use std::fmt;
use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
use std::sync::{Arc, Mutex, OnceLock};

use dsh_cordis::{Context, Plugin};
use dsh_prelude::async_trait;
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::tokio;
use icu_collator::options::CollatorOptions;
use icu_collator::{Collator, CollatorBorrowed};
use icu_locale_core::Locale;

/// One directory row: a listing child or a breadcrumb ancestor.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirectoryEntry {
    /// Base name shown in a browser row (a root crumb carries its full path).
    pub name: String,
    /// Absolute host path — clients never join path segments themselves.
    pub path: String,
    /// Hidden by the host platform's convention (dot-prefixed on POSIX).
    pub hidden: bool,
}

/// One directory level plus its ancestry, as a browse backend reports it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirectoryListing {
    /// Absolute path of the listed directory.
    pub path: String,
    /// The host account's home directory (breadcrumb "Home" rooting).
    pub home: String,
    /// Ancestor chain from the filesystem root to the listed directory inclusive.
    pub crumbs: Vec<DirectoryEntry>,
    /// Direct child directories, name-sorted; symlinks to directories included.
    pub entries: Vec<DirectoryEntry>,
    /// True when the level has more child directories than reported.
    pub truncated: bool,
}

/// Closed failure vocabulary of the browse primitives, using the exact wire spellings.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DirectoryPickerErrorCode {
    /// The target cannot be listed, including a path that is not fully qualified.
    #[serde(rename = "directory-unreadable")]
    DirectoryUnreadable,
    /// The requested child directory already exists.
    #[serde(rename = "directory-exists")]
    DirectoryExists,
    /// Directory creation failed for any other reason.
    #[serde(rename = "directory-create-failed")]
    DirectoryCreateFailed,
}

impl DirectoryPickerErrorCode {
    /// The stable hyphenated code spelling of the TypeScript oracle.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::DirectoryUnreadable => "directory-unreadable",
            Self::DirectoryExists => "directory-exists",
            Self::DirectoryCreateFailed => "directory-create-failed",
        }
    }
}

/// Typed failure thrown by browse primitives so consumers can map business codes
/// without string matching.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirectoryPickerError {
    code: DirectoryPickerErrorCode,
    path: String,
    message: String,
}

impl DirectoryPickerError {
    /// Build one typed directory-picker failure.
    pub fn new(
        code: DirectoryPickerErrorCode,
        path: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            code,
            path: path.into(),
            message: message.into(),
        }
    }

    /// Closed business code of the failure.
    pub fn code(&self) -> DirectoryPickerErrorCode {
        self.code
    }

    /// The path the failure is about.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Operator-facing description.
    pub fn message(&self) -> &str {
        &self.message
    }

    /// Stable JavaScript error-class name mirrored by remote consumers.
    pub fn error_name(&self) -> &'static str {
        "DirectoryPickerError"
    }
}

impl fmt::Display for DirectoryPickerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for DirectoryPickerError {}

/// Cancellation reason carried by the local `AbortSignal` facade.
///
/// JavaScript accepts arbitrary abort values. Rust callers of this unit pass text;
/// connection-layer integrations that own richer abort values should map them to
/// their JavaScript `Error.message` before constructing this value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AbortReason {
    message: String,
}

impl AbortReason {
    /// Build a reason with the exact text the aborted operation reports.
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }

    /// The reason text.
    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for AbortReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for AbortReason {}

#[derive(Debug)]
struct AbortState {
    aborted: AtomicBool,
    reason: Mutex<Option<String>>,
    notify: tokio::sync::Notify,
}

/// Cloneable, monotonic cancellation signal with the lifecycle role of a
/// JavaScript `AbortSignal`.
#[derive(Clone, Debug)]
pub struct AbortSignal {
    inner: Arc<AbortState>,
}

impl AbortSignal {
    /// Create a live signal. Prefer [`AbortController`] when a producer must abort it.
    pub fn new() -> Self {
        Self {
            inner: Arc::new(AbortState {
                aborted: AtomicBool::new(false),
                reason: Mutex::new(None),
                notify: tokio::sync::Notify::new(),
            }),
        }
    }

    /// Create an already-aborted signal carrying `reason`.
    pub fn aborted(reason: impl Into<String>) -> Self {
        let signal = Self::new();
        signal.abort(reason);
        signal
    }

    /// Abort the signal. The first reason wins, matching abort-signal monotonicity.
    pub fn abort(&self, reason: impl Into<String>) {
        if let Ok(mut slot) = self.inner.reason.lock() {
            if self.inner.aborted.load(AtomicOrdering::SeqCst) {
                return;
            }
            if slot.is_none() {
                *slot = Some(reason.into());
            }
            self.inner.aborted.store(true, AtomicOrdering::SeqCst);
        } else {
            self.inner.aborted.store(true, AtomicOrdering::SeqCst);
        }
        self.inner.notify.notify_waiters();
    }

    /// Whether the signal has aborted.
    pub fn is_aborted(&self) -> bool {
        self.inner.aborted.load(AtomicOrdering::SeqCst)
    }

    /// Cancellation reason text when known.
    pub fn reason(&self) -> Option<String> {
        self.inner
            .reason
            .lock()
            .ok()
            .and_then(|slot| slot.as_ref().cloned())
    }

    /// The reason as a typed error, using JavaScript's default abort text when
    /// the producer did not supply one.
    pub fn reason_error(&self) -> AbortReason {
        AbortReason::new(
            self.reason()
                .unwrap_or_else(|| "This operation was aborted".to_owned()),
        )
    }

    /// Resolve once cancellation occurs. If already aborted this is ready.
    pub async fn wait(&self) {
        loop {
            let notified = self.inner.notify.notified();
            tokio::pin!(notified);
            if self.is_aborted() {
                return;
            }
            notified.await;
            if self.is_aborted() {
                return;
            }
        }
    }

    /// Return the abort reason when aborted, mirroring `throwIfAborted()`.
    pub fn throw_if_aborted(&self) -> Result<(), AbortReason> {
        if self.is_aborted() {
            Err(self.reason_error())
        } else {
            Ok(())
        }
    }
}

impl Default for AbortSignal {
    fn default() -> Self {
        Self::new()
    }
}

/// Owner half of an [`AbortSignal`], analogous to JavaScript's `AbortController`.
#[derive(Clone, Debug)]
pub struct AbortController {
    signal: AbortSignal,
}

impl AbortController {
    /// Create a controller and its live signal.
    pub fn new() -> Self {
        Self {
            signal: AbortSignal::new(),
        }
    }

    /// The signal passed to operations.
    pub fn signal(&self) -> AbortSignal {
        self.signal.clone()
    }

    /// Abort with `reason`; repeated aborts keep the first reason.
    pub fn abort(&self, reason: impl Into<String>) {
        self.signal.abort(reason);
    }
}

impl Default for AbortController {
    fn default() -> Self {
        Self::new()
    }
}

/// Result of racing one fallible operation against an abort signal.
#[derive(Debug)]
pub enum RaceAbortError<E> {
    /// The operation settled first and failed with its own error.
    Operation(E),
    /// The signal aborted first and carries its own reason.
    Aborted(AbortReason),
}

impl<E: fmt::Display> fmt::Display for RaceAbortError<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Operation(error) => fmt::Display::fmt(error, f),
            Self::Aborted(reason) => fmt::Display::fmt(reason, f),
        }
    }
}

impl<E> std::error::Error for RaceAbortError<E>
where
    E: std::error::Error + 'static,
{
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Operation(error) => Some(error),
            Self::Aborted(reason) => Some(reason),
        }
    }
}

/// Await `operation`, but fail with the signal's reason the moment it aborts.
///
/// Dropping the losing Rust future detaches any non-retractable Tokio filesystem
/// blocking work. Unlike JavaScript promises, abandoned Rust futures cannot produce
/// global unhandled rejections; their completion is simply not observed.
pub async fn race_abort<F, T, E>(
    operation: F,
    signal: Option<&AbortSignal>,
) -> Result<T, RaceAbortError<E>>
where
    F: Future<Output = Result<T, E>>,
{
    let Some(signal) = signal else {
        return operation.await.map_err(RaceAbortError::Operation);
    };
    if signal.is_aborted() {
        return Err(RaceAbortError::Aborted(signal.reason_error()));
    }
    tokio::select! {
        biased;
        _ = signal.wait() => Err(RaceAbortError::Aborted(signal.reason_error())),
        result = operation => result.map_err(RaceAbortError::Operation),
    }
}

/// True when `path` names one fixed filesystem location regardless of process
/// state on the current host platform.
pub fn fully_qualified(path: &str) -> bool {
    fully_qualified_on(path, host_platform_name())
}

/// True when `path` is fully qualified for `platform` (`"win32"` follows Node's
/// Windows rules; every other value follows POSIX rules).
pub fn fully_qualified_on(path: &str, platform: &str) -> bool {
    if platform == "win32" {
        win32_is_absolute(path) && windows_drive_qualified_or_complete_unc(path)
    } else {
        path.starts_with('/')
    }
}

fn host_platform_name() -> &'static str {
    if cfg!(windows) {
        "win32"
    } else if cfg!(target_os = "macos") {
        "darwin"
    } else if cfg!(target_os = "linux") {
        "linux"
    } else {
        std::env::consts::OS
    }
}

fn is_windows_separator(byte: u8) -> bool {
    byte == b'/' || byte == b'\\'
}

fn win32_is_absolute(path: &str) -> bool {
    let bytes = path.as_bytes();
    if bytes.is_empty() {
        return false;
    }
    if is_windows_separator(bytes[0]) {
        return true;
    }
    bytes.len() > 2
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && is_windows_separator(bytes[2])
}

fn windows_drive_qualified_or_complete_unc(path: &str) -> bool {
    let bytes = path.as_bytes();
    if bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && is_windows_separator(bytes[2])
    {
        return true;
    }
    if bytes.len() < 5 || !is_windows_separator(bytes[0]) || !is_windows_separator(bytes[1]) {
        return false;
    }
    let mut index = 2;
    let server_start = index;
    while index < bytes.len() && !is_windows_separator(bytes[index]) {
        index += 1;
    }
    if index == server_start || index == bytes.len() {
        return false;
    }
    while index < bytes.len() && is_windows_separator(bytes[index]) {
        index += 1;
    }
    index < bytes.len()
}

/// One streamed listing candidate: the dirent facts a row needs, nothing else retained.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListingCandidate {
    /// Base name within the streamed level.
    pub name: String,
    /// Dirent says directory (no probe needed).
    #[serde(rename = "isDirectory")]
    pub is_directory: bool,
    /// Dirent says symlink (enterability needs a stat probe).
    #[serde(rename = "isSymbolicLink")]
    pub is_symbolic_link: bool,
}

fn default_locale() -> Locale {
    let english_default = || Locale::try_from_str("en-US").expect("en-US is a valid ICU locale");
    let root_locale = || Locale::try_from_str("und").expect("und is a valid ICU locale");
    // Node's ICU default locale observes LC_ALL before LANG, treats the C/POSIX
    // spellings as the built-in en-US default, and deliberately does not consult
    // LC_COLLATE for the collator's default locale.
    let raw = match std::env::var("LC_ALL") {
        Ok(value) => Some(value),
        Err(_) => std::env::var("LANG").ok(),
    };
    let Some(raw) = raw else {
        return english_default();
    };
    if raw == "C" || raw == "POSIX" {
        return english_default();
    }
    let without_encoding = raw.split(['.', '@']).next().unwrap_or_default();
    if without_encoding.is_empty() {
        return root_locale();
    }
    Locale::try_from_str(&without_encoding.replace('_', "-")).unwrap_or_else(|_| root_locale())
}

fn default_collator() -> &'static CollatorBorrowed<'static> {
    static COLLATOR: OnceLock<CollatorBorrowed<'static>> = OnceLock::new();
    COLLATOR.get_or_init(|| {
        Collator::try_new(default_locale().into(), CollatorOptions::default())
            .expect("compiled ICU collation data includes the fallback locale")
    })
}

/// Compare names with the host default collation, the behavior behind
/// JavaScript's ambient `localeCompare` in the TypeScript oracle.
pub fn locale_compare(left: &str, right: &str) -> Ordering {
    default_collator().compare(left, right)
}

/// Insert a streamed candidate into the name-sorted bounded window, evicting
/// the name-largest candidate when the window exceeds `keep`.
pub fn bounded_insert(
    window: &mut Vec<ListingCandidate>,
    candidate: ListingCandidate,
    keep: usize,
) -> bool {
    assert!(keep > 0, "the listing window bound must be positive");
    if window.len() == keep
        && locale_compare(&candidate.name, &window[window.len() - 1].name) != Ordering::Less
    {
        return true;
    }
    let mut lo = 0;
    let mut hi = window.len();
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        if locale_compare(&candidate.name, &window[mid].name) == Ordering::Less {
            hi = mid;
        } else {
            lo = mid + 1;
        }
    }
    window.insert(lo, candidate);
    if window.len() <= keep {
        return false;
    }
    window.pop();
    true
}

fn normalize_posix(path: &str) -> String {
    let absolute = path.starts_with('/');
    let mut segments: Vec<&str> = Vec::new();
    for segment in path.split('/') {
        if segment.is_empty() || segment == "." {
            continue;
        }
        if segment == ".." {
            if segments.last().is_some_and(|last| *last != "..") {
                segments.pop();
            } else if !absolute {
                segments.push(segment);
            }
        } else {
            segments.push(segment);
        }
    }
    let joined = segments.join("/");
    if absolute {
        if joined.is_empty() {
            "/".to_owned()
        } else {
            format!("/{joined}")
        }
    } else if joined.is_empty() {
        ".".to_owned()
    } else {
        joined
    }
}

fn windows_root_and_rest(path: &str) -> Option<(String, &str)> {
    let bytes = path.as_bytes();
    if bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && is_windows_separator(bytes[2])
    {
        let drive = &path[..2];
        let rest = path[3..].trim_start_matches(['/', '\\']);
        return Some((format!("{drive}\\"), rest));
    }
    if bytes.len() >= 2 && is_windows_separator(bytes[0]) && is_windows_separator(bytes[1]) {
        let mut index = 2;
        let server_start = index;
        while index < bytes.len() && !is_windows_separator(bytes[index]) {
            index += 1;
        }
        if index == server_start {
            return None;
        }
        let server = &path[server_start..index];
        while index < bytes.len() && is_windows_separator(bytes[index]) {
            index += 1;
        }
        let share_start = index;
        while index < bytes.len() && !is_windows_separator(bytes[index]) {
            index += 1;
        }
        if index == share_start {
            return None;
        }
        let share = &path[share_start..index];
        let rest = path[index..].trim_start_matches(['/', '\\']);
        return Some((format!("\\\\{server}\\{share}\\"), rest));
    }
    None
}

fn normalize_windows_absolute(path: &str) -> String {
    let slash_normalized = path.replace('/', "\\");
    let Some((root, rest)) = windows_root_and_rest(&slash_normalized) else {
        return slash_normalized;
    };
    let mut segments: Vec<&str> = Vec::new();
    for segment in rest.split('\\') {
        if segment.is_empty() || segment == "." {
            continue;
        }
        if segment == ".." {
            segments.pop();
        } else {
            segments.push(segment);
        }
    }
    if segments.is_empty() {
        root
    } else {
        format!("{}{}", root, segments.join("\\"))
    }
}

fn resolve_path(path: &str) -> String {
    if cfg!(windows) {
        if windows_drive_qualified_or_complete_unc(path) {
            return normalize_windows_absolute(path);
        }
        let cwd = std::env::current_dir()
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_else(|_| "C:\\".to_owned());
        normalize_windows_absolute(&format!("{cwd}\\{path}"))
    } else if path.starts_with('/') {
        normalize_posix(path)
    } else {
        let cwd = std::env::current_dir()
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_else(|_| "/".to_owned());
        normalize_posix(&format!("{cwd}/{path}"))
    }
}

fn join_path(parent: &str, name: &str) -> String {
    if cfg!(windows) {
        if name.is_empty() {
            normalize_windows_absolute(parent)
        } else {
            normalize_windows_absolute(&format!("{parent}\\{name}"))
        }
    } else if name.is_empty() {
        normalize_posix(parent)
    } else {
        normalize_posix(&format!("{parent}/{name}"))
    }
}

fn dirname_posix(path: &str) -> String {
    if path == "/" {
        return "/".to_owned();
    }
    let trimmed = path.trim_end_matches('/');
    let Some(index) = trimmed.rfind('/') else {
        return ".".to_owned();
    };
    if index == 0 {
        "/".to_owned()
    } else {
        trimmed[..index].to_owned()
    }
}

fn normalized_windows_root_len(path: &str) -> Option<usize> {
    let bytes = path.as_bytes();
    if bytes.len() >= 3 && bytes[1] == b':' && bytes[2] == b'\\' {
        return Some(3);
    }
    if bytes.starts_with(b"\\\\") {
        let mut separators = 0;
        for (index, byte) in bytes.iter().enumerate().skip(2) {
            if *byte == b'\\' {
                separators += 1;
                if separators == 2 {
                    return Some(index + 1);
                }
            }
        }
    }
    None
}

fn dirname_windows(path: &str) -> String {
    let Some(root_len) = normalized_windows_root_len(path) else {
        return ".".to_owned();
    };
    if path.len() <= root_len {
        return path.to_owned();
    }
    let root = &path[..root_len];
    let trimmed = path.trim_end_matches('\\');
    let Some(index) = trimmed.rfind('\\') else {
        return root.to_owned();
    };
    if index < root_len {
        root.to_owned()
    } else {
        trimmed[..index].to_owned()
    }
}

fn dirname_path(path: &str) -> String {
    if cfg!(windows) {
        dirname_windows(path)
    } else {
        dirname_posix(path)
    }
}

fn basename_posix(path: &str) -> String {
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() {
        return String::new();
    }
    trimmed.rsplit('/').next().unwrap_or_default().to_owned()
}

fn basename_windows(path: &str) -> String {
    let trimmed = path.trim_end_matches('\\');
    if trimmed.is_empty() {
        return String::new();
    }
    trimmed.rsplit('\\').next().unwrap_or_default().to_owned()
}

fn basename_path(path: &str) -> String {
    if cfg!(windows) {
        basename_windows(path)
    } else {
        basename_posix(path)
    }
}

/// Ancestor chain from the filesystem root to `target` inclusive — the
/// breadcrumb rows of a listing, every one a jump target.
pub fn ancestry_crumbs(target: &str) -> Vec<DirectoryEntry> {
    let mut crumbs = Vec::new();
    let mut current = target.to_owned();
    loop {
        let parent = dirname_path(&current);
        let name = if parent == current {
            current.clone()
        } else {
            basename_path(&current)
        };
        crumbs.insert(
            0,
            DirectoryEntry {
                name,
                path: current.clone(),
                hidden: false,
            },
        );
        if parent == current {
            return crumbs;
        }
        current = parent;
    }
}

fn host_home_directory() -> String {
    if cfg!(windows) {
        if let Some(profile) = std::env::var_os("USERPROFILE") {
            return resolve_path(&profile.to_string_lossy());
        }
        let drive = std::env::var_os("HOMEDRIVE");
        let path = std::env::var_os("HOMEPATH");
        if let (Some(drive), Some(path)) = (drive, path) {
            return resolve_path(&format!(
                "{}{}",
                drive.to_string_lossy(),
                path.to_string_lossy()
            ));
        }
    } else if let Some(home) = std::env::var_os("HOME") {
        return resolve_path(&home.to_string_lossy());
    }
    #[allow(deprecated)]
    if let Some(home) = std::env::home_dir() {
        return resolve_path(&home.to_string_lossy());
    }
    String::new()
}

fn io_error_code(error: &std::io::Error) -> &'static str {
    match error.kind() {
        std::io::ErrorKind::NotFound => "ENOENT",
        std::io::ErrorKind::PermissionDenied => "EACCES",
        std::io::ErrorKind::AlreadyExists => "EEXIST",
        std::io::ErrorKind::NotADirectory => "ENOTDIR",
        std::io::ErrorKind::IsADirectory => "EISDIR",
        std::io::ErrorKind::DirectoryNotEmpty => "ENOTEMPTY",
        std::io::ErrorKind::InvalidInput => "EINVAL",
        std::io::ErrorKind::TimedOut => "ETIMEDOUT",
        std::io::ErrorKind::ReadOnlyFilesystem => "EROFS",
        std::io::ErrorKind::StorageFull => "ENOSPC",
        std::io::ErrorKind::QuotaExceeded => "EDQUOT",
        std::io::ErrorKind::FileTooLarge => "EFBIG",
        std::io::ErrorKind::CrossesDevices => "EXDEV",
        _ => "EIO",
    }
}

fn io_error_description(error: &std::io::Error) -> String {
    match error.kind() {
        std::io::ErrorKind::NotFound => "no such file or directory".to_owned(),
        std::io::ErrorKind::PermissionDenied => "permission denied".to_owned(),
        std::io::ErrorKind::AlreadyExists => "file already exists".to_owned(),
        std::io::ErrorKind::NotADirectory => "not a directory".to_owned(),
        std::io::ErrorKind::IsADirectory => "is a directory".to_owned(),
        std::io::ErrorKind::DirectoryNotEmpty => "directory not empty".to_owned(),
        std::io::ErrorKind::InvalidInput => "invalid argument".to_owned(),
        std::io::ErrorKind::TimedOut => "connection timed out".to_owned(),
        std::io::ErrorKind::ReadOnlyFilesystem => "read-only file system".to_owned(),
        std::io::ErrorKind::StorageFull => "no space left on device".to_owned(),
        std::io::ErrorKind::QuotaExceeded => "disk quota exceeded".to_owned(),
        std::io::ErrorKind::FileTooLarge => "file too large".to_owned(),
        std::io::ErrorKind::CrossesDevices => "cross-device link".to_owned(),
        _ => {
            let text = error.to_string();
            let stripped = text
                .strip_suffix(&format!(
                    " (os error {})",
                    error.raw_os_error().unwrap_or_default()
                ))
                .unwrap_or(&text);
            let mut chars = stripped.chars();
            match chars.next() {
                Some(first) => first.to_lowercase().chain(chars).collect(),
                None => "i/o error".to_owned(),
            }
        }
    }
}

fn node_io_message(error: &std::io::Error, syscall: &str, path: &str) -> String {
    format!(
        "{}: {}, {} '{}'",
        io_error_code(error),
        io_error_description(error),
        syscall,
        path
    )
}

/// Failure returned by browse operations. Typed directory failures and caller
/// aborts remain distinct exactly as the two rejection shapes do in TypeScript.
#[derive(Debug)]
pub enum BrowseFailure {
    /// A typed directory-picker failure.
    DirectoryPicker(DirectoryPickerError),
    /// The caller aborted; the reason is the rejection value.
    Aborted(AbortReason),
}

impl BrowseFailure {
    /// The directory-picker business code when this is not an abort.
    pub fn code(&self) -> Option<DirectoryPickerErrorCode> {
        match self {
            Self::DirectoryPicker(error) => Some(error.code()),
            Self::Aborted(_) => None,
        }
    }

    /// The path a typed directory failure is about.
    pub fn path(&self) -> Option<&str> {
        match self {
            Self::DirectoryPicker(error) => Some(error.path()),
            Self::Aborted(_) => None,
        }
    }
}

impl fmt::Display for BrowseFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DirectoryPicker(error) => fmt::Display::fmt(error, f),
            Self::Aborted(reason) => fmt::Display::fmt(reason, f),
        }
    }
}

impl std::error::Error for BrowseFailure {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::DirectoryPicker(error) => Some(error),
            Self::Aborted(reason) => Some(reason),
        }
    }
}

impl From<DirectoryPickerError> for BrowseFailure {
    fn from(error: DirectoryPickerError) -> Self {
        Self::DirectoryPicker(error)
    }
}

impl From<AbortReason> for BrowseFailure {
    fn from(reason: AbortReason) -> Self {
        Self::Aborted(reason)
    }
}

fn is_ecmascript_trim_whitespace(character: char) -> bool {
    matches!(
        character,
        '\u{0009}'..='\u{000d}'
            | '\u{0020}'
            | '\u{00a0}'
            | '\u{1680}'
            | '\u{2000}'..='\u{200a}'
            | '\u{2028}'..='\u{2029}'
            | '\u{202f}'
            | '\u{205f}'
            | '\u{3000}'
            | '\u{feff}'
    )
}

fn blank_after_javascript_trim(name: &str) -> bool {
    name.chars().all(is_ecmascript_trim_whitespace)
}

fn abort_if_signalled(signal: Option<&AbortSignal>) -> Result<(), BrowseFailure> {
    if let Some(signal) = signal {
        signal.throw_if_aborted().map_err(BrowseFailure::Aborted)?;
    }
    Ok(())
}

fn list_io_failure(target: &str, error: std::io::Error, syscall: &str) -> DirectoryPickerError {
    DirectoryPickerError::new(
        DirectoryPickerErrorCode::DirectoryUnreadable,
        target,
        format!(
            "cannot list {target}: {}",
            node_io_message(&error, syscall, target)
        ),
    )
}

async fn scan_level(
    target: &str,
    keep: usize,
    signal: Option<&AbortSignal>,
) -> Result<(Vec<ListingCandidate>, bool), BrowseFailure> {
    let mut level = match race_abort(tokio::fs::read_dir(target), signal).await {
        Ok(level) => level,
        Err(RaceAbortError::Aborted(reason)) => return Err(BrowseFailure::Aborted(reason)),
        Err(RaceAbortError::Operation(error)) => {
            abort_if_signalled(signal)?;
            return Err(list_io_failure(target, error, "opendir").into());
        }
    };

    let mut window = Vec::new();
    let mut evicted = false;
    loop {
        let next = match race_abort(level.next_entry(), signal).await {
            Ok(next) => next,
            Err(RaceAbortError::Aborted(reason)) => return Err(BrowseFailure::Aborted(reason)),
            Err(RaceAbortError::Operation(error)) => {
                abort_if_signalled(signal)?;
                return Err(list_io_failure(target, error, "readdir").into());
            }
        };
        let Some(entry) = next else {
            break;
        };
        let file_type = match race_abort(entry.file_type(), signal).await {
            Ok(file_type) => file_type,
            Err(RaceAbortError::Aborted(reason)) => return Err(BrowseFailure::Aborted(reason)),
            Err(RaceAbortError::Operation(_)) => {
                abort_if_signalled(signal)?;
                // Node's dirent only exposes the type bits it already has. If the
                // host cannot supply them for one row, that row is not enterable.
                continue;
            }
        };
        let is_directory = file_type.is_dir();
        let is_symbolic_link = file_type.is_symlink();
        if !is_directory && !is_symbolic_link {
            continue;
        }
        let candidate = ListingCandidate {
            name: entry.file_name().to_string_lossy().into_owned(),
            is_directory,
            is_symbolic_link,
        };
        if bounded_insert(&mut window, candidate, keep) {
            evicted = true;
        }
    }
    Ok((window, evicted))
}

/// One listing row for a dirent, following symlinks to directories; `None` for
/// non-directories and broken/cyclic links.
async fn directory_row(
    parent: &str,
    name: &str,
    is_directory: bool,
    is_symbolic_link: bool,
    signal: Option<&AbortSignal>,
) -> Result<Option<DirectoryEntry>, BrowseFailure> {
    let path = join_path(parent, name);
    let mut enterable = is_directory;
    if !enterable && is_symbolic_link {
        match race_abort(tokio::fs::metadata(&path), signal).await {
            Ok(metadata) => enterable = metadata.is_dir(),
            Err(RaceAbortError::Aborted(reason)) => return Err(BrowseFailure::Aborted(reason)),
            Err(RaceAbortError::Operation(_)) => {
                abort_if_signalled(signal)?;
                return Ok(None);
            }
        }
    }
    if !enterable {
        return Ok(None);
    }
    Ok(Some(DirectoryEntry {
        name: name.to_owned(),
        path,
        hidden: name.starts_with('.'),
    }))
}

/// Validated plugin configuration.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    /// Complete-result bound of one listing level. The TypeScript schema default
    /// is GitHub-web-UI-compatible 1,000 entries.
    #[serde(default = "default_max_entries")]
    pub max_entries: usize,
}

fn default_max_entries() -> usize {
    1000
}

impl Default for Config {
    fn default() -> Self {
        Self {
            max_entries: default_max_entries(),
        }
    }
}

/// Configuration rejection: the oracle schema requires a natural number of at least one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfigError {
    message: String,
}

impl ConfigError {
    /// Error text.
    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ConfigError {}

#[derive(Debug)]
struct BrowseState {
    config: Config,
}

/// The browse interaction capability: listing/creation primitives an in-app
/// browser drives one level at a time.
#[derive(Clone, Debug)]
pub struct DirectoryPickerBrowseCapability {
    /// Discriminant of the TypeScript capability object.
    pub kind: &'static str,
    state: Arc<BrowseState>,
}

impl DirectoryPickerBrowseCapability {
    /// List one directory level. `None` lists the host home directory.
    pub async fn list(
        &self,
        path: Option<&str>,
        signal: Option<&AbortSignal>,
    ) -> Result<DirectoryListing, BrowseFailure> {
        let home = host_home_directory();
        if let Some(path) = path
            && !fully_qualified(path)
        {
            return Err(DirectoryPickerError::new(
                DirectoryPickerErrorCode::DirectoryUnreadable,
                path,
                format!("cannot list \"{path}\": not a fully qualified path"),
            )
            .into());
        }
        let target = resolve_path(path.unwrap_or(&home));
        let keep = self.state.config.max_entries + 1;
        let (window, evicted) = scan_level(&target, keep, signal).await?;

        let mut entries = Vec::new();
        let mut truncated = evicted;
        for candidate in window {
            abort_if_signalled(signal)?;
            let Some(row) = directory_row(
                &target,
                &candidate.name,
                candidate.is_directory,
                candidate.is_symbolic_link,
                signal,
            )
            .await?
            else {
                continue;
            };
            if entries.len() == self.state.config.max_entries {
                truncated = true;
                break;
            }
            entries.push(row);
        }
        Ok(DirectoryListing {
            path: target.clone(),
            home,
            crumbs: ancestry_crumbs(&target),
            entries,
            truncated,
        })
    }

    /// Create one child directory under an existing parent.
    pub async fn create_directory(&self, path: &str, name: &str) -> Result<String, BrowseFailure> {
        if !fully_qualified(path) {
            return Err(DirectoryPickerError::new(
                DirectoryPickerErrorCode::DirectoryCreateFailed,
                path,
                format!("cannot create under \"{path}\": not a fully qualified parent path"),
            )
            .into());
        }
        let parent = resolve_path(path);
        if blank_after_javascript_trim(name)
            || name == "."
            || name == ".."
            || name.contains(['/', '\\'])
        {
            return Err(DirectoryPickerError::new(
                DirectoryPickerErrorCode::DirectoryCreateFailed,
                join_path(&parent, name),
                format!("\"{name}\" is not a single path segment"),
            )
            .into());
        }
        let target = join_path(&parent, name);
        match tokio::fs::create_dir(&target).await {
            Ok(()) => Ok(target),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                Err(DirectoryPickerError::new(
                    DirectoryPickerErrorCode::DirectoryExists,
                    target.clone(),
                    format!("{target} already exists"),
                )
                .into())
            }
            Err(error) => Err(DirectoryPickerError::new(
                DirectoryPickerErrorCode::DirectoryCreateFailed,
                target.clone(),
                format!(
                    "cannot create {target}: {}",
                    node_io_message(&error, "mkdir", &target)
                ),
            )
            .into()),
        }
    }
}

/// Merge-extensible capability union facade. Only the browse member exists in
/// this unit because native and future backends belong to their own crates.
#[derive(Clone, Debug)]
pub enum DirectoryPickerCapability {
    /// Browse capability.
    Browse(DirectoryPickerBrowseCapability),
}

impl DirectoryPickerCapability {
    /// The discriminant consumers switch on.
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Browse(_) => "browse",
        }
    }
}

/// The `directoryPicker` browse implementation. The capability object is stable
/// for the service lifetime; cloning this service shares the same backing state.
#[derive(Clone, Debug)]
pub struct BrowseDirectoryPicker {
    capability: DirectoryPickerBrowseCapability,
}

impl BrowseDirectoryPicker {
    /// Construct the backend, panicking on invalid configuration. Use
    /// [`Self::try_new`] when configuration arrives from an untrusted source.
    pub fn new(config: Config) -> Self {
        Self::try_new(config).expect("directory-picker browse maxEntries must be at least 1")
    }

    /// Construct the backend after applying the oracle schema's minimum of one.
    pub fn try_new(config: Config) -> Result<Self, ConfigError> {
        if config.max_entries < 1 {
            return Err(ConfigError {
                message: "maxEntries must be a natural number of at least 1".to_owned(),
            });
        }
        let state = Arc::new(BrowseState { config });
        Ok(Self {
            capability: DirectoryPickerBrowseCapability {
                kind: "browse",
                state,
            },
        })
    }

    /// The backend's discriminated interaction capability.
    pub fn capability(&self) -> DirectoryPickerCapability {
        DirectoryPickerCapability::Browse(self.capability.clone())
    }

    /// The concrete browse capability, avoiding a union match at backend-aware call sites.
    pub fn browse_capability(&self) -> DirectoryPickerBrowseCapability {
        self.capability.clone()
    }
}

impl Default for BrowseDirectoryPicker {
    fn default() -> Self {
        Self::new(Config::default())
    }
}

#[async_trait]
impl Plugin for BrowseDirectoryPicker {
    fn name(&self) -> &'static str {
        "directory-picker-browse"
    }

    async fn apply(&self, ctx: &Context) -> dsh_prelude::anyhow::Result<()> {
        ctx.provide("directoryPicker", Arc::new(self.clone()))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_cordis::Runtime;

    fn candidate(name: &str) -> ListingCandidate {
        ListingCandidate {
            name: name.to_owned(),
            is_directory: true,
            is_symbolic_link: false,
        }
    }

    #[test]
    fn bounded_insert_keeps_window_name_sorted_and_bounded() {
        let mut window = Vec::new();
        assert!(!bounded_insert(&mut window, candidate("m"), 2));
        assert!(!bounded_insert(&mut window, candidate("z"), 2));
        assert!(bounded_insert(&mut window, candidate("a"), 2));
        assert_eq!(
            window
                .iter()
                .map(|entry| entry.name.as_str())
                .collect::<Vec<_>>(),
            ["a", "m"]
        );
        assert!(bounded_insert(&mut window, candidate("t"), 2));
        assert!(bounded_insert(&mut window, candidate("m"), 2));
        assert_eq!(
            window
                .iter()
                .map(|entry| entry.name.as_str())
                .collect::<Vec<_>>(),
            ["a", "m"]
        );
    }

    #[test]
    fn collation_matches_node_default_order_for_ascii_and_accents() {
        let mut names = [
            "a", "A", "b", "B", "aa", "a-b", "a_b", "á", "Z", "z", "10", "2", ".x", "~",
        ];
        names.sort_by(|left, right| locale_compare(left, right));
        assert_eq!(
            names,
            [
                ".x", "~", "10", "2", "a", "A", "á", "a_b", "a-b", "aa", "b", "B", "z", "Z"
            ]
        );
    }

    #[test]
    fn classifies_fully_qualified_paths_per_platform() {
        assert!(fully_qualified_on("/home/x", "linux"));
        assert!(!fully_qualified_on("x/y", "darwin"));
        assert!(fully_qualified_on("C:\\projects", "win32"));
        assert!(fully_qualified_on("C:/projects", "win32"));
        assert!(fully_qualified_on("\\\\server\\share", "win32"));
        assert!(fully_qualified_on("//server/share/deep", "win32"));
        assert!(!fully_qualified_on("\\foo", "win32"));
        assert!(!fully_qualified_on("/foo", "win32"));
        assert!(!fully_qualified_on("C:relative", "win32"));
        assert!(!fully_qualified_on("\\\\", "win32"));
        assert!(!fully_qualified_on("\\\\server", "win32"));
        assert!(!fully_qualified_on("\\\\server\\", "win32"));
    }

    #[tokio::test]
    async fn race_abort_returns_the_abort_reason() {
        let controller = AbortController::new();
        let signal = controller.signal();
        let pending = std::future::pending::<Result<(), std::io::Error>>();
        let raced = tokio::spawn(async move {
            controller.abort("caller left");
            race_abort(pending, Some(&signal)).await
        });
        let failure = raced.await.unwrap();
        match failure {
            Err(RaceAbortError::Aborted(reason)) => assert_eq!(reason.message(), "caller left"),
            other => panic!("expected abort, got {other:?}"),
        }
    }

    fn temp_root(label: &str) -> String {
        use std::sync::atomic::{AtomicUsize, Ordering as AtomicUsizeOrdering};
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "dsh-browse-{label}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, AtomicUsizeOrdering::SeqCst)
        ));
        std::fs::create_dir(&root).unwrap();
        root.to_string_lossy().into_owned()
    }

    fn entry_names(listing: &DirectoryListing) -> Vec<&str> {
        listing
            .entries
            .iter()
            .map(|entry| entry.name.as_str())
            .collect()
    }

    #[tokio::test]
    async fn lists_directories_hidden_rows_and_symlinked_directories() {
        let root = temp_root("list");
        std::fs::create_dir(join_path(&root, "projects")).unwrap();
        std::fs::create_dir(join_path(&root, "projects/harness")).unwrap();
        std::fs::create_dir(join_path(&root, ".hidden-dir")).unwrap();
        std::fs::write(join_path(&root, "notes.txt"), "not a directory").unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(join_path(&root, "projects"), join_path(&root, "linked"))
                .unwrap();
            std::os::unix::fs::symlink(join_path(&root, "gone"), join_path(&root, "broken"))
                .unwrap();
            std::os::unix::fs::symlink(
                join_path(&root, "notes.txt"),
                join_path(&root, "file-link"),
            )
            .unwrap();
        }

        let capability = BrowseDirectoryPicker::default().browse_capability();
        let listing = capability.list(Some(&root), None).await.unwrap();
        assert_eq!(listing.path, root);
        #[cfg(unix)]
        assert_eq!(entry_names(&listing), [".hidden-dir", "linked", "projects"]);
        #[cfg(not(unix))]
        assert_eq!(entry_names(&listing), [".hidden-dir", "projects"]);
        #[cfg(unix)]
        assert_eq!(
            listing
                .entries
                .iter()
                .map(|entry| entry.hidden)
                .collect::<Vec<_>>(),
            [true, false, false]
        );
        #[cfg(not(unix))]
        assert_eq!(
            listing
                .entries
                .iter()
                .map(|entry| entry.hidden)
                .collect::<Vec<_>>(),
            [true, false]
        );
        assert!(
            listing
                .entries
                .iter()
                .all(|entry| entry.path == join_path(&root, &entry.name))
        );
        assert!(!listing.truncated);
        let tail = listing.crumbs.last().unwrap();
        assert_eq!(
            tail.name,
            std::path::Path::new(&root)
                .file_name()
                .unwrap()
                .to_string_lossy()
        );
        assert_eq!(tail.path, root);
        assert_eq!(listing.crumbs[0].name, listing.crumbs[0].path);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[tokio::test]
    async fn cuts_levels_at_max_entries_without_cutting_exact_fits() {
        let root = temp_root("bound");
        std::fs::create_dir(join_path(&root, "projects")).unwrap();
        std::fs::create_dir(join_path(&root, "projects/harness")).unwrap();
        std::fs::create_dir(join_path(&root, ".hidden-dir")).unwrap();

        let capability = BrowseDirectoryPicker::new(Config { max_entries: 1 }).browse_capability();
        let cut = capability.list(Some(&root), None).await.unwrap();
        assert_eq!(entry_names(&cut), [".hidden-dir"]);
        assert!(cut.truncated);

        let projects = join_path(&root, "projects");
        let exact = capability.list(Some(&projects), None).await.unwrap();
        assert_eq!(entry_names(&exact), ["harness"]);
        assert!(!exact.truncated);

        let harness = join_path(&projects, "harness");
        std::fs::create_dir(join_path(&harness, "a")).unwrap();
        std::fs::create_dir(join_path(&harness, "b")).unwrap();
        let in_window = capability.list(Some(&harness), None).await.unwrap();
        assert_eq!(entry_names(&in_window), ["a"]);
        assert!(in_window.truncated);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[tokio::test]
    async fn aborted_list_rejects_with_the_callers_reason() {
        let root = temp_root("abort");
        let capability = BrowseDirectoryPicker::default().browse_capability();
        let signal = AbortSignal::aborted("caller left");
        let failure = capability
            .list(Some(&root), Some(&signal))
            .await
            .unwrap_err();
        assert!(matches!(failure, BrowseFailure::Aborted(_)));
        assert_eq!(failure.to_string(), "caller left");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[tokio::test]
    async fn missing_target_is_a_typed_unreadable_directory() {
        let root = temp_root("missing");
        let missing = join_path(&root, "no-such-dir");
        let capability = BrowseDirectoryPicker::default().browse_capability();
        let failure = capability.list(Some(&missing), None).await.unwrap_err();
        assert_eq!(
            failure.code(),
            Some(DirectoryPickerErrorCode::DirectoryUnreadable)
        );
        assert_eq!(failure.path(), Some(missing.as_str()));
        #[cfg(unix)]
        assert_eq!(
            failure.to_string(),
            format!(
                "cannot list {missing}: ENOENT: no such file or directory, opendir '{missing}'"
            )
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[tokio::test]
    async fn create_directory_validates_segments_and_reports_existing_children() {
        let root = temp_root("create");
        let capability = BrowseDirectoryPicker::default().browse_capability();
        let created = capability.create_directory(&root, "fresh").await.unwrap();
        assert_eq!(created, join_path(&root, "fresh"));
        assert!(entry_names(&capability.list(Some(&root), None).await.unwrap()).contains(&"fresh"));

        let existing = capability
            .create_directory(&root, "fresh")
            .await
            .unwrap_err();
        assert_eq!(
            existing.code(),
            Some(DirectoryPickerErrorCode::DirectoryExists)
        );
        for name in ["", "  ", "\u{feff}", ".", "..", "a/b", "a\\b"] {
            let failure = capability.create_directory(&root, name).await.unwrap_err();
            assert_eq!(
                failure.code(),
                Some(DirectoryPickerErrorCode::DirectoryCreateFailed)
            );
        }
        let relative = capability
            .create_directory("projects", "child")
            .await
            .unwrap_err();
        assert_eq!(
            relative.code(),
            Some(DirectoryPickerErrorCode::DirectoryCreateFailed)
        );
        assert_eq!(relative.path(), Some("projects"));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[tokio::test]
    async fn plugin_registers_browse_service() {
        let plugin = BrowseDirectoryPicker::new(Config { max_entries: 1 });
        let mut runtime = Runtime::new();
        runtime.mount(&plugin).await.unwrap();
        let service = runtime
            .get::<BrowseDirectoryPicker>("directoryPicker")
            .unwrap();
        assert_eq!(service.capability().kind(), "browse");
        runtime.shutdown().await;
    }
}
