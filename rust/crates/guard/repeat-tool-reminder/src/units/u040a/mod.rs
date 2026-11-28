//! Repeat-tool-call loop guard: detects consecutive identical tool invocations and
//! emits a model-visible reminder to break unproductive loops.
//!
//! Ported from `packages/guard/repeat-tool-reminder/src/index.ts`.

use dsh_prelude::serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct RepeatToolReminderConfig {
    pub threshold: usize,
}

impl Default for RepeatToolReminderConfig {
    fn default() -> Self {
        Self { threshold: 3 }
    }
}

#[derive(Debug, Clone, Default)]
pub struct RepeatToolTracker {
    last_signature: Option<String>,
    streak: usize,
}

impl RepeatToolTracker {
    pub fn record_call(
        &mut self,
        tool_name: &str,
        canonical_args: &str,
        cfg: &RepeatToolReminderConfig,
    ) -> Option<String> {
        let sig = format!("{tool_name}:{canonical_args}");
        if self.last_signature.as_deref() == Some(&sig) {
            self.streak += 1;
        } else {
            self.last_signature = Some(sig);
            self.streak = 1;
        }
        if self.streak >= cfg.threshold.max(2) {
            Some(format!(
                "You have called `{tool_name}` with identical arguments {} times in a row. Change approach or inspect the previous result.",
                self.streak
            ))
        } else {
            None
        }
    }

    pub fn reset(&mut self) {
        self.last_signature = None;
        self.streak = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emits_reminder_on_threshold_streak() {
        let cfg = RepeatToolReminderConfig { threshold: 3 };
        let mut tr = RepeatToolTracker::default();
        assert!(tr.record_call("bash", "ls", &cfg).is_none());
        assert!(tr.record_call("bash", "ls", &cfg).is_none());
        assert!(tr.record_call("bash", "ls", &cfg).is_some());
        assert!(tr.record_call("bash", "pwd", &cfg).is_none());
    }
}
