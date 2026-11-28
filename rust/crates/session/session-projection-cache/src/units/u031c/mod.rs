//! Persistent projection cache (`version: 7`, keyed by `(session_id, projection_id)`),
//! with strict version + seq invalidation.
//!
//! Ported from `packages/session/session-projection-cache/src/index.ts`.

use std::collections::HashMap;
use std::sync::{Arc, RwLock};

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;

pub const PROJECTION_CACHE_DOMAIN_NAME: &str = "session_projcache";
pub const PROJECTION_CACHE_DOMAIN_VERSION: u32 = 7;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct CachedProjectionRecord {
    pub session_id: String,
    pub projection_id: String,
    pub projection_version: u32,
    pub next_seq: u64,
    pub state: Value,
    pub updated_at_ms: i64,
}

#[derive(Clone, Default)]
pub struct SessionProjectionCache {
    entries: Arc<RwLock<HashMap<(String, String), CachedProjectionRecord>>>,
}

impl SessionProjectionCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get(
        &self,
        session_id: &str,
        projection_id: &str,
        expected_version: u32,
        max_valid_seq: u64,
    ) -> Option<CachedProjectionRecord> {
        let guard = self.entries.read().expect("projcache lock poisoned");
        let rec = guard.get(&(session_id.to_owned(), projection_id.to_owned()))?;
        if rec.projection_version != expected_version || rec.next_seq > max_valid_seq {
            return None;
        }
        Some(rec.clone())
    }

    pub fn put(&self, record: CachedProjectionRecord) {
        self.entries
            .write()
            .expect("projcache lock poisoned")
            .insert(
                (record.session_id.clone(), record.projection_id.clone()),
                record,
            );
    }

    pub fn invalidate_session(&self, session_id: &str) {
        self.entries
            .write()
            .expect("projcache lock poisoned")
            .retain(|(sid, _), _| sid != session_id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn cache_invalidates_on_version_or_seq_mismatch() {
        let cache = SessionProjectionCache::new();
        cache.put(CachedProjectionRecord {
            session_id: "s1".into(),
            projection_id: "stats".into(),
            projection_version: 2,
            next_seq: 10,
            state: json!({ "turns": 3 }),
            updated_at_ms: 100,
        });
        assert!(cache.get("s1", "stats", 2, 10).is_some());
        assert!(cache.get("s1", "stats", 3, 10).is_none());
        assert!(cache.get("s1", "stats", 2, 9).is_none());
        cache.invalidate_session("s1");
        assert!(cache.get("s1", "stats", 2, 10).is_none());
    }
}
