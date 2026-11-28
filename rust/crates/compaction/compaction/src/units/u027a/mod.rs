//! Compaction capability: triggers, strategy trait, circuit breaker for consecutive
//! `context_length_exceeded` failures, and compaction result envelope.
//!
//! Ported from `packages/compaction/compaction/src/index.ts`.

use std::sync::{Arc, RwLock};

use dsh_prelude::async_trait;
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub enum CompactionTrigger {
    Threshold,
    ContextLengthExceeded,
    Manual,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct CompactionRequest {
    pub session_id: String,
    pub trigger: CompactionTrigger,
    pub estimated_tokens: usize,
    pub target_tokens: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instructions: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct CompactionOutcome {
    pub compacted: bool,
    pub before_tokens: usize,
    pub after_tokens: usize,
    pub replacement_messages: Vec<Value>,
    pub summary: String,
}

#[async_trait]
pub trait CompactionStrategy: Send + Sync {
    fn id(&self) -> &str;
    async fn compact(
        &self,
        req: &CompactionRequest,
        messages: &[Value],
    ) -> Result<CompactionOutcome, String>;
}

/// Circuit breaker preventing infinite compaction retry loops on `context_length_exceeded`.
#[derive(Debug, Clone, Default)]
pub struct CompactionCircuitBreaker {
    consecutive_failures: Arc<RwLock<u32>>,
    max_failures: u32,
}

impl CompactionCircuitBreaker {
    pub fn new(max_failures: u32) -> Self {
        Self {
            consecutive_failures: Arc::new(RwLock::new(0)),
            max_failures: max_failures.max(1),
        }
    }

    pub fn allow_attempt(&self) -> bool {
        *self
            .consecutive_failures
            .read()
            .expect("circuit breaker lock poisoned")
            < self.max_failures
    }

    pub fn record_success(&self) {
        *self
            .consecutive_failures
            .write()
            .expect("circuit breaker lock poisoned") = 0;
    }

    pub fn record_failure(&self) {
        *self
            .consecutive_failures
            .write()
            .expect("circuit breaker lock poisoned") += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn circuit_breaker_trips_and_resets() {
        let cb = CompactionCircuitBreaker::new(2);
        assert!(cb.allow_attempt());
        cb.record_failure();
        assert!(cb.allow_attempt());
        cb.record_failure();
        assert!(!cb.allow_attempt());
        cb.record_success();
        assert!(cb.allow_attempt());
    }
}
