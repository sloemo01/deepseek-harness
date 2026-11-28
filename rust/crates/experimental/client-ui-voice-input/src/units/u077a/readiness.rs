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
    /// Carrier failure text uses `Error.message`, or the lossless string form
    /// for non-error values supplied by the caller. Like the browser callback,
    /// this reducer does not decide whether the transport is already disposed.
    pub fn carrier_failed(&mut self, message: impl Into<String>) {
        self.state.connected = false;
        self.state.error = Some(message.into());
    }
    /// Terminal stream failure. The async iterator catches disposal-triggered
    /// rejections too, so this path is the one suppressed after disposal.
    pub fn terminal_failed(&mut self, message: impl Into<String>) {
        if !self.disposed {
            self.carrier_failed(message);
        }
    }
    /// Backwards-compatible reducer used before the carrier/terminal split.
    pub fn fail(&mut self, message: impl Into<String>) {
        self.carrier_failed(message);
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

/// One item yielded by the reconnecting Remote stream. `accept` consumes the
/// acknowledgement token after the catalog has been published, mirroring the
/// ordered `state.set(...); item.accept()` sequence in the TypeScript observer.
pub trait SpeechReadinessStreamItem {
    fn catalog(&self) -> &SpeechCatalog;
    fn accept(self);
}

/// Drive one readiness stream into the mirror until transport termination.
/// `Err` items represent the Gateway-owned carrier/ended failure already
/// materialized by the transport adapter. Disposal is checked at publication
/// time, so a disposal-triggered terminal rejection is never published.
pub async fn drive_readiness_stream<S, I>(stream: &mut S, mirror: &mut SpeechReadinessMirror)
where
    S: dsh_prelude::futures::Stream<Item = Result<I, String>> + Unpin,
    I: SpeechReadinessStreamItem,
{
    use dsh_prelude::futures::StreamExt;
    while let Some(item) = stream.next().await {
        match item {
            Ok(item) => {
                let catalog = item.catalog().clone();
                mirror.accept_catalog(catalog);
                item.accept();
            }
            Err(error) => {
                mirror.terminal_failed(error);
                break;
            }
        }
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
        mirror.terminal_failed("disposed");
        assert_eq!(mirror.state().error.as_deref(), Some("connection lost"));
    }

    struct Item {
        catalog: SpeechCatalog,
        accepted: std::sync::Arc<std::sync::Mutex<usize>>,
    }
    impl SpeechReadinessStreamItem for Item {
        fn catalog(&self) -> &SpeechCatalog {
            &self.catalog
        }
        fn accept(self) {
            *self.accepted.lock().unwrap() += 1;
        }
    }

    #[test]
    fn stream_driver_accepts_snapshots_and_reports_terminal_failure() {
        let runtime = dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let catalog = SpeechCatalog {
                providers: vec![],
                selection: SpeechSelection {
                    provider_id: SpeechProviderId::from("local"),
                    language: "auto".into(),
                },
                max_audio_bytes: 100,
                max_duration_seconds: 120.0,
            };
            let accepted = std::sync::Arc::new(std::sync::Mutex::new(0));
            let values = vec![
                Ok(Item {
                    catalog,
                    accepted: accepted.clone(),
                }),
                Err("invalid snapshot".to_owned()),
            ];
            let mut stream = dsh_prelude::futures::stream::iter(values);
            let mut mirror = SpeechReadinessMirror::new();
            drive_readiness_stream(&mut stream, &mut mirror).await;
            assert_eq!(*accepted.lock().unwrap(), 1);
            assert!(!mirror.state().connected);
            assert_eq!(mirror.state().error.as_deref(), Some("invalid snapshot"));
        });
    }
}
