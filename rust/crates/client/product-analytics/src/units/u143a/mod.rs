//! Fail-closed desktop analytics policy synchronized from the Host.

mod client;
mod environment;
mod environment_query;
mod events;
mod host;
pub use client::*;
pub use environment::*;
pub use environment_query::*;
pub use events::*;
pub use host::*;

pub const POLICY_STREAM_NAME: &str = "product analytics policy";
pub const POLICY_STREAM_ENDED: &str = "product analytics policy stream ended";
pub const POLICY_ROUTE: &str = "productAnalytics/watchPolicy";
pub const REPORT_ROUTE: &str = "productAnalytics/report";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Subscription(u64);

#[derive(Default)]
pub struct Policy {
    generation: u64,
    desktop: bool,
    collecting: bool,
}

impl Policy {
    pub fn desktop() -> Self {
        Self {
            desktop: true,
            ..Self::default()
        }
    }

    pub fn subscribe(&mut self) -> Option<Subscription> {
        self.invalidate();
        self.desktop.then_some(Subscription(self.generation))
    }

    pub fn invalidate(&mut self) {
        self.generation += 1;
        self.collecting = false;
    }

    pub fn update(&mut self, subscription: Subscription, collecting: bool) -> bool {
        if !self.desktop || self.generation != subscription.0 {
            return false;
        }
        self.collecting = collecting;
        true
    }

    pub fn enabled(&self) -> bool {
        self.collecting
    }

    pub fn send<E>(&self, event: impl FnOnce() -> E, dispatch: impl FnOnce(E)) {
        if self.enabled() {
            dispatch(event());
        }
    }
}

pub struct HostPolicy {
    active: bool,
    enabled: bool,
}

impl HostPolicy {
    pub fn new(enabled: bool) -> Self {
        Self {
            active: true,
            enabled,
        }
    }
    pub fn enabled(&self) -> bool {
        self.active && self.enabled
    }
    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
    }
    pub fn dispose(&mut self) {
        self.active = false;
    }

    pub fn accept(&self, event: ProductEvent) -> Option<AcceptedEvent> {
        self.enabled().then_some(AcceptedEvent(event))
    }

    pub fn emit(
        &self,
        event: AcceptedEvent,
        environment: &Environment,
        identity: &Identity,
        app_version: Option<&str>,
        dispatch: impl FnOnce(Telemetry),
    ) -> Result<bool, dsh_prelude::serde_json::Error> {
        if !self.enabled() {
            return Ok(false);
        }
        dispatch(event.0.telemetry(environment, identity, app_version)?);
        Ok(true)
    }
}

pub struct AcceptedEvent(ProductEvent);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_live_desktop_policy_allows_immediate_dispatch() {
        assert!(Policy::default().subscribe().is_none());
        let mut policy = Policy::desktop();
        let mut sent = Vec::new();
        let first = policy.subscribe().unwrap();
        policy.send(|| "before policy", |e| sent.push(e));
        policy.update(first, true);
        policy.send(|| "enabled", |e| sent.push(e));
        let second = policy.subscribe().unwrap();
        assert!(!policy.update(first, true));
        policy.send(|| "disconnected", |e| sent.push(e));
        policy.update(second, true);
        assert_eq!(sent, ["enabled"]);
    }

    #[test]
    fn pending_metadata_cannot_emit_after_collection_is_revoked() {
        let mut policy = HostPolicy::new(true);
        assert!(policy.enabled());
        let event = policy
            .accept(ProductEvent {
                event: Event::DesktopAppLaunch {},
                timestamp: 25.0,
            })
            .unwrap();
        policy.set_enabled(false);
        assert!(!policy.enabled());
        let metadata = Environment::project(SystemData {
            release: None,
            app_arch: "x64".into(),
            first_cpu_model: None,
            logical_processors: None,
            total_memory: None,
            platform: PlatformData::Other("linux".into()),
        });
        assert!(
            !policy
                .emit(event, &metadata, &Identity::default(), None, |_| panic!(
                    "collection disabled"
                ))
                .unwrap()
        );
        policy.set_enabled(true);
        assert!(policy.enabled());
        policy.dispose();
        assert!(!policy.enabled());
    }
}
