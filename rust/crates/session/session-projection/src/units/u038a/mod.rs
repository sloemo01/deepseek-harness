//! Incremental session projection framework (`SessionProjection`, `ProjectionRegistry`,
//! cursor-tracked folding).
//!
//! Ported from `packages/session/session-projection/src/index.ts`.

use std::collections::HashMap;
use std::sync::{Arc, RwLock};

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;

/// Lightweight event view consumed by pure session projections.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct ProjectionEvent {
    #[serde(rename = "type")]
    pub kind: String,
    pub seq: u64,
    pub time: i64,
    pub data: Value,
}

/// Pure incremental projection folded over contiguous session events.
pub trait SessionProjection: Send + Sync {
    fn id(&self) -> &str;
    fn version(&self) -> u32;
    fn initial_state(&self) -> Value;
    fn apply(&self, state: &mut Value, event: &ProjectionEvent);
}

/// Cursor-tracked projection instance over a single session.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct ProjectionCursor {
    pub projection_id: String,
    pub version: u32,
    pub next_seq: u64,
    pub state: Value,
}

/// Fold a slice of events onto `cursor`, skipping already-applied seqs (`ev.seq < cursor.next_seq`).
pub fn advance_projection(
    projection: &dyn SessionProjection,
    cursor: &mut ProjectionCursor,
    events: &[ProjectionEvent],
) {
    for ev in events {
        if ev.seq < cursor.next_seq {
            continue;
        }
        projection.apply(&mut cursor.state, ev);
        cursor.next_seq = ev.seq + 1;
    }
}

/// Registry of named session projections.
#[derive(Clone, Default)]
pub struct ProjectionRegistry {
    projections: Arc<RwLock<HashMap<String, Arc<dyn SessionProjection>>>>,
}

impl ProjectionRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&self, projection: Arc<dyn SessionProjection>) {
        self.projections
            .write()
            .expect("projection registry lock poisoned")
            .insert(projection.id().to_owned(), projection);
    }

    pub fn get(&self, id: &str) -> Option<Arc<dyn SessionProjection>> {
        self.projections
            .read()
            .expect("projection registry lock poisoned")
            .get(id)
            .cloned()
    }

    pub fn ids(&self) -> Vec<String> {
        let mut keys: Vec<String> = self
            .projections
            .read()
            .expect("projection registry lock poisoned")
            .keys()
            .cloned()
            .collect();
        keys.sort();
        keys
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    struct CountTurns;
    impl SessionProjection for CountTurns {
        fn id(&self) -> &str {
            "turn-count"
        }
        fn version(&self) -> u32 {
            1
        }
        fn initial_state(&self) -> Value {
            json!(0)
        }
        fn apply(&self, state: &mut Value, event: &ProjectionEvent) {
            if event.kind == "turn/start" {
                let n = state.as_u64().unwrap_or(0);
                *state = json!(n + 1);
            }
        }
    }

    #[test]
    fn incremental_fold_skips_already_applied_seqs() {
        let proj = CountTurns;
        let mut cursor = ProjectionCursor {
            projection_id: proj.id().into(),
            version: proj.version(),
            next_seq: 0,
            state: proj.initial_state(),
        };
        let evs = vec![
            ProjectionEvent {
                kind: "turn/start".into(),
                seq: 0,
                time: 1,
                data: json!({}),
            },
            ProjectionEvent {
                kind: "turn/end".into(),
                seq: 1,
                time: 2,
                data: json!({}),
            },
        ];
        advance_projection(&proj, &mut cursor, &evs);
        advance_projection(&proj, &mut cursor, &evs);
        assert_eq!(cursor.next_seq, 2);
        assert_eq!(cursor.state, json!(1));
    }
}
