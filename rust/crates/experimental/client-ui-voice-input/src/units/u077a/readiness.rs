//! Shared reconnecting Host readiness mirror semantics.

use crate::units::u077a::types::{SpeechCatalog, SpeechReadiness};

/// Publication semantics of `observeReadiness`: Host snapshots replace the
/// catalog, while carrier failures only mark the mirror disconnected and never
/// rewrite Host-owned preparation state.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SpeechReadinessMirror {
    state: SpeechReadiness,
    disposed: bool,
}

impl SpeechReadinessMirror {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn state(&self) -> &SpeechReadiness {
        &self.state
    }
    /// Accept one Host snapshot. Observation disposal intentionally does not
    /// reject or mutate already accepted Host preparation ownership.
    pub fn accept_catalog(&mut self, catalog: SpeechCatalog) {
        if self.disposed {
            return;
        }
        self.state = SpeechReadiness {
            catalog: Some(catalog),
            connected: true,
            error: None,
        };
    }
    /// Carrier or terminal stream failure text uses `Error.message`, or the
    /// lossless string form for non-error values supplied by the caller.
    pub fn fail(&mut self, message: impl Into<String>) {
        if self.disposed {
            return;
        }
        self.state.connected = false;
        self.state.error = Some(message.into());
    }
    /// End observation. A disposal-triggered stream rejection is deliberately
    /// swallowed and never published as a Host failure.
    pub fn dispose(&mut self) {
        self.disposed = true;
    }
    pub const fn disposed(&self) -> bool {
        self.disposed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u077a::types::{SpeechProviderId, SpeechSelection};

    #[test]
    fn readiness_failure_preserves_catalog() {
        let catalog = SpeechCatalog {
            providers: vec![],
            selection: SpeechSelection {
                provider_id: SpeechProviderId::from("local"),
                language: "auto".into(),
            },
            max_audio_bytes: 100,
            max_duration_seconds: 120.0,
        };
        let mut mirror = SpeechReadinessMirror::new();
        mirror.accept_catalog(catalog.clone());
        mirror.fail("connection lost");
        assert_eq!(mirror.state().catalog, Some(catalog));
        assert!(!mirror.state().connected);
        assert_eq!(mirror.state().error.as_deref(), Some("connection lost"));
        mirror.dispose();
        mirror.fail("disposed");
        assert_eq!(mirror.state().error.as_deref(), Some("connection lost"));
    }
}
