//! Shared test doubles for instruction IO providers.

use std::collections::HashMap;

use dsh_prelude::async_trait;

use crate::units::u028b::files::{InstructionIo, StatProbe};

/// In-memory provider double with versioned stat/read semantics.
pub(crate) struct MemoryIo {
    pub files: HashMap<String, (String, Option<u64>)>,
    pub markers: std::collections::HashSet<String>,
    pub version_clock: std::sync::atomic::AtomicU64,
}

impl MemoryIo {
    pub fn new() -> Self {
        MemoryIo {
            files: HashMap::new(),
            markers: std::collections::HashSet::new(),
            version_clock: std::sync::atomic::AtomicU64::new(0),
        }
    }

    pub fn write(&mut self, path: &str, content: &str) {
        let version = self
            .version_clock
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
            + 1;
        self.files
            .insert(path.to_string(), (content.to_string(), Some(version)));
    }
}

#[async_trait]
impl InstructionIo for MemoryIo {
    async fn stat_file(&self, path: &str) -> StatProbe {
        match self.files.get(path) {
            Some((content, version)) => StatProbe::Present {
                size: Some(content.len() as u64),
                version: version.map(|value| value.to_string()),
            },
            None => StatProbe::Absent,
        }
    }

    async fn read_text(&self, path: &str) -> Option<String> {
        self.files.get(path).map(|(content, _)| content.clone())
    }

    async fn marker_exists(&self, path: &str) -> Result<bool, std::io::Error> {
        Ok(self.markers.contains(path))
    }
}
