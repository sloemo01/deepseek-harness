//! Lens registrations, bounded classification inputs, frame conversion, and result cache.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use super::types::{ForgeLensFile, ForgeLensKeep, ForgeLensSource, ForgeRegisteredLens};

pub type LensFiles = HashMap<String, ForgeLensKeep>;

/// Native lens implementation contract. Synchronous by design; adapters may run it on a blocking executor.
pub trait ForgeLensBehavior: Send {
    fn id(&self) -> &str;
    fn version(&self) -> &str;
    fn classify(&mut self, input: &mut dyn ForgeLensInput) -> Result<LensFiles, String>;
}

pub trait ForgeLensInput {
    fn source(&self) -> &ForgeLensSource;
    fn files(&self) -> &[ForgeLensFile];
    fn text(&mut self, side: LensSide, path: &str) -> Result<Option<String>, String>;
    fn progress(&mut self, done: u64, total: u64);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LensSide {
    Old,
    New,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LensError {
    Failed(String),
    Withdrawn(String),
    Timeout(u64),
    ReadBudget(usize),
    ResultBudget(usize),
    Cancelled,
}

pub struct LensRegistration {
    pub lens: Box<dyn ForgeLensBehavior>,
    withdrawn: bool,
}

impl LensRegistration {
    pub fn registered(&self) -> ForgeRegisteredLens {
        ForgeRegisteredLens {
            id: self.lens.id().to_string(),
            version: self.lens.version().to_string(),
        }
    }
}

/// Lenses registered on one panel host.
pub struct LensRegistry {
    entries: Vec<LensRegistration>,
    closed: bool,
    generation: u64,
}

impl LensRegistry {
    pub fn new() -> Self {
        Self {
            entries: vec![],
            closed: false,
            generation: 0,
        }
    }
    pub fn generation(&self) -> u64 {
        self.generation
    }
    pub fn snapshot(&self) -> Vec<ForgeRegisteredLens> {
        self.entries
            .iter()
            .map(LensRegistration::registered)
            .collect()
    }
    pub fn close(&mut self) {
        self.closed = true;
        self.generation += 1
    }
    pub fn is_closed(&self) -> bool {
        self.closed
    }

    pub fn add(&mut self, lens: Box<dyn ForgeLensBehavior>) -> Result<usize, String> {
        if self
            .entries
            .iter()
            .any(|entry| entry.lens.id() == lens.id())
        {
            return Err(format!(
                "forge-panel: a lens {:?} is already registered",
                lens.id()
            ));
        }
        self.entries.push(LensRegistration {
            lens,
            withdrawn: false,
        });
        self.generation += 1;
        Ok(self.entries.len() - 1)
    }

    pub fn remove(&mut self, index: usize) -> Option<ForgeRegisteredLens> {
        if index >= self.entries.len() {
            return None;
        }
        let mut entry = self.entries.remove(index);
        entry.withdrawn = true;
        self.generation += 1;
        Some(entry.registered())
    }

    pub fn get_mut(&mut self, id: &str) -> Option<&mut LensRegistration> {
        self.entries.iter_mut().find(|entry| entry.lens.id() == id)
    }
}

impl Default for LensRegistry {
    fn default() -> Self {
        Self::new()
    }
}

/// One diff a lens classifies, with a side reader supplied by the backend adapter.
pub struct LensSubject<'a> {
    pub source: ForgeLensSource,
    pub files: Vec<ForgeLensFile>,
    pub read:
        Box<dyn FnMut(LensSide, &ForgeLensFile) -> Result<Option<String>, String> + Send + 'a>,
    pub progress: Box<dyn FnMut(u64, u64) + Send + 'a>,
}

pub struct BoundedLensInput<'a> {
    source: ForgeLensSource,
    files: Vec<ForgeLensFile>,
    read: Box<dyn FnMut(LensSide, &ForgeLensFile) -> Result<Option<String>, String> + Send + 'a>,
    progress: Box<dyn FnMut(u64, u64) + Send + 'a>,
    read_bytes: usize,
    max_read_bytes: usize,
}

impl<'a> BoundedLensInput<'a> {
    pub fn read_bytes(&self) -> usize {
        self.read_bytes
    }
}

impl<'a> ForgeLensInput for BoundedLensInput<'a> {
    fn source(&self) -> &ForgeLensSource {
        &self.source
    }
    fn files(&self) -> &[ForgeLensFile] {
        &self.files
    }
    fn text(&mut self, side: LensSide, path: &str) -> Result<Option<String>, String> {
        let Some(file) = self.files.iter().find(|file| file.path == path).cloned() else {
            return Err(format!("forge-panel: {path:?} is not a file of this diff"));
        };
        if self.read_bytes > self.max_read_bytes {
            return Err(format!(
                "the lens read more than maxLensReadBytes ({} bytes) of file text",
                self.max_read_bytes
            ));
        }
        let text = (self.read)(side, &file)?;
        if let Some(text) = &text {
            self.read_bytes += text.len();
            if self.read_bytes > self.max_read_bytes {
                return Err(format!(
                    "the lens read more than maxLensReadBytes ({} bytes) of file text",
                    self.max_read_bytes
                ));
            }
        }
        Ok(text)
    }
    fn progress(&mut self, done: u64, total: u64) {
        (self.progress)(done, total)
    }
}

/// Run one lens synchronously and filter unknown paths/oversized results exactly.
pub fn run_lens(
    lens: &mut dyn ForgeLensBehavior,
    subject: &mut LensSubject<'_>,
    max_read_bytes: usize,
    max_result_bytes: usize,
) -> Result<LensFiles, LensError> {
    let valid: std::collections::HashSet<String> =
        subject.files.iter().map(|file| file.path.clone()).collect();
    let source = subject.source.clone();
    let files_for_input = subject.files.clone();
    let read = std::mem::replace(&mut subject.read, Box::new(|_, _| Ok(None)));
    let progress = std::mem::replace(&mut subject.progress, Box::new(|_, _| {}));
    let mut input = BoundedLensInput {
        source,
        files: files_for_input,
        read,
        progress,
        read_bytes: 0,
        max_read_bytes,
    };
    let classified = lens.classify(&mut input);
    subject.read = std::mem::replace(&mut input.read, Box::new(|_, _| Ok(None)));
    subject.progress = std::mem::replace(&mut input.progress, Box::new(|_, _| {}));
    let result = classified.map_err(|message| {
        if message.contains("maxLensReadBytes") {
            LensError::ReadBudget(max_read_bytes)
        } else {
            LensError::Failed(format!("the lens failed: {message}"))
        }
    })?;
    let files: LensFiles = result
        .into_iter()
        .filter(|(path, _)| valid.contains(path))
        .collect();
    if serde_json::to_string(&files).map_or(usize::MAX, |json| json.len()) > max_result_bytes {
        return Err(LensError::ResultBudget(max_result_bytes));
    }
    Ok(files)
}

/// Lens results kept for later requests, least recently used dropped first.
pub struct LensCache {
    entries: HashMap<String, (LensFiles, usize)>,
    order: Vec<String>,
    bytes: usize,
    max_bytes: usize,
}

impl LensCache {
    pub fn new(max_bytes: usize) -> Self {
        Self {
            entries: HashMap::new(),
            order: vec![],
            bytes: 0,
            max_bytes,
        }
    }
    pub fn get(&mut self, key: &str) -> Option<&LensFiles> {
        if !self.entries.contains_key(key) {
            return None;
        }
        self.order.retain(|item| item != key);
        self.order.push(key.to_string());
        self.entries.get(key).map(|(files, _)| files)
    }
    pub fn set(&mut self, key: String, files: LensFiles) {
        if let Some((_, bytes)) = self.entries.remove(&key) {
            self.bytes -= bytes
        }
        self.order.retain(|item| item != &key);
        let bytes = serde_json::to_string(&files).map_or(usize::MAX, |json| json.len());
        self.entries.insert(key.clone(), (files, bytes));
        self.order.push(key);
        self.bytes += bytes;
        while self.bytes > self.max_bytes {
            let Some(oldest) = self.order.first().cloned() else {
                break;
            };
            if let Some((_, bytes)) = self.entries.remove(&oldest) {
                self.bytes -= bytes
            }
            self.order.retain(|item| item != &oldest);
        }
    }
}
