//! Desktop renderer analytics sender; browser applications have no collection capability.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use dsh_prelude::futures::{Stream, StreamExt};

use super::{Event, Policy, ProductEvent, Subscription, now_millis};

/// Cordis injection declaration of the browser client plugin.
pub const CLIENT_INJECT: [&str; 2] = ["remote", "remote.productAnalytics"];

/// Transport-owned submission hook. The hook is responsible for RPC dispatch; this service never
/// retains an event for reconnect or later enablement.
pub type EventDispatcher = Arc<dyn Fn(ProductEvent) + Send + Sync>;

/// Adapt any synchronous dispatcher. Asynchronous gateway adapters should spawn or enqueue inside
/// the closure and swallow transport settlement there, just as the TypeScript async submit closure does.
pub fn event_dispatcher<F>(dispatch: F) -> EventDispatcher
where
    F: Fn(ProductEvent) + Send + Sync + 'static,
{
    Arc::new(dispatch)
}

/// Adapt an asynchronous authenticated RPC report method. The report future is spawned and its
/// success or transport rejection is intentionally ignored: analytics never interrupts the user
/// action and never retries or backfills a dropped event.
pub fn spawning_event_dispatcher<F, Fut, E>(report: F) -> EventDispatcher
where
    F: Fn(ProductEvent) -> Fut + Send + Sync + 'static,
    Fut: std::future::Future<Output = Result<(), E>> + Send + 'static,
{
    Arc::new(move |event| {
        let submission = report(event);
        drop(dsh_prelude::tokio::spawn(async move {
            let _ = submission.await;
        }));
    })
}

/// One frame of the reconnecting Remote policy stream. The transport integration owns frame
/// acknowledgement; this trait preserves the oracle's accept-after-state-commit ordering.
pub trait PolicyStreamFrame {
    fn collecting(&self) -> bool;
    fn accept(self);
}

/// Consume a reconnecting policy stream generation.
///
/// Every received frame commits its value before acknowledgement. Stream termination, carrier
/// failure, or an error fails closed; a reconnect must use a fresh subscription generation.
pub async fn consume_policy_stream<S, F, E>(
    analytics: &mut DesktopAnalytics,
    subscription: Subscription,
    mut stream: S,
) where
    S: Stream<Item = Result<F, E>> + Unpin,
    F: PolicyStreamFrame,
{
    while let Some(frame) = stream.next().await {
        let Ok(frame) = frame else {
            analytics.carrier_failed();
            return;
        };
        let collecting = frame.collecting();
        analytics.policy_frame(subscription, collecting);
        frame.accept();
    }
    analytics.carrier_failed();
}

/// Fail-closed desktop analytics facade synchronized from the Host policy stream.
pub struct DesktopAnalytics {
    policy: Policy,
    dispatch: EventDispatcher,
}

impl DesktopAnalytics {
    /// Create the desktop facade. A native desktop integration drives the policy stream with
    /// [`DesktopAnalytics::begin_policy_stream`], [`DesktopAnalytics::policy_frame`], and
    /// [`DesktopAnalytics::carrier_failed`].
    pub fn desktop(dispatch: EventDispatcher) -> Self {
        Self {
            policy: Policy::desktop(),
            dispatch,
        }
    }

    /// Create the browser facade. It never starts a policy stream and never emits events.
    pub fn browser(dispatch: EventDispatcher) -> Self {
        Self {
            policy: Policy::default(),
            dispatch,
        }
    }

    /// Start a fresh policy carrier generation. Browser facades receive no subscription.
    pub fn begin_policy_stream(&mut self) -> Option<Subscription> {
        self.policy.subscribe()
    }

    /// Accept one policy frame for a live carrier generation.
    pub fn policy_frame(&mut self, subscription: Subscription, collecting: bool) -> bool {
        self.policy.update(subscription, collecting)
    }

    /// Carrier failure invalidates the current generation and immediately disables collection.
    pub fn carrier_failed(&mut self) {
        self.policy.invalidate();
    }

    /// Dispose the service. Existing stale frames cannot re-enable it.
    pub fn dispose(&mut self) {
        self.policy.invalidate();
    }

    /// Whether the synchronized Host configuration currently permits collection.
    pub fn enabled(&self) -> bool {
        self.policy.enabled()
    }

    /// Send an event without retaining it for reconnect or later enablement.
    ///
    /// `timestamp` is milliseconds since the Unix epoch; `None` uses the occurrence time at the
    /// track call, matching the TypeScript `Date.now()` default.
    pub fn track(&self, event: Event, timestamp: Option<f64>) {
        self.track_product_event(ProductEvent {
            event,
            timestamp: timestamp.unwrap_or_else(now_millis),
        });
    }

    /// Send a pre-correlated approved event envelope.
    pub fn track_product_event(&self, event: ProductEvent) {
        if !self.enabled() {
            return;
        }
        // In the TypeScript boundary even a synchronous Remote access failure becomes a rejected
        // submit promise that is caught. A dispatcher panic is the closest Rust synchronous
        // transport failure and is likewise isolated from the user interaction.
        let _ = catch_unwind(AssertUnwindSafe(|| (self.dispatch)(event)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    use crate::units::u143a::AuthButton;

    #[test]
    fn browser_never_collects_even_when_host_policy_is_true() {
        let events = Arc::new(Mutex::new(Vec::new()));
        let written = Arc::clone(&events);
        let mut analytics = DesktopAnalytics::browser(event_dispatcher(move |event| {
            written.lock().unwrap().push(event);
        }));
        assert!(analytics.begin_policy_stream().is_none());
        analytics.track(Event::AuthPageView {}, None);
        assert!(events.lock().unwrap().is_empty());
    }

    #[test]
    fn drops_disabled_events_and_does_not_backfill() {
        let events = Arc::new(Mutex::new(Vec::new()));
        let written = Arc::clone(&events);
        let mut analytics = DesktopAnalytics::desktop(event_dispatcher(move |event| {
            written.lock().unwrap().push(event);
        }));
        let subscription = analytics.begin_policy_stream().unwrap();
        analytics.track(Event::AuthPageView {}, None);
        assert!(events.lock().unwrap().is_empty());
        assert!(analytics.policy_frame(subscription, true));
        analytics.track(
            Event::AuthPageClick {
                button_name: AuthButton::SignIn,
            },
            Some(123.0),
        );
        let events = events.lock().unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].timestamp, 123.0);
    }

    #[test]
    fn stale_policy_frames_cannot_reenable_a_reconnected_carrier() {
        let events = Arc::new(Mutex::new(Vec::new()));
        let written = Arc::clone(&events);
        let mut analytics = DesktopAnalytics::desktop(event_dispatcher(move |event| {
            written.lock().unwrap().push(event);
        }));
        let first = analytics.begin_policy_stream().unwrap();
        assert!(analytics.policy_frame(first, true));
        let second = analytics.begin_policy_stream().unwrap();
        assert!(!analytics.policy_frame(first, true));
        assert!(!analytics.enabled());
        assert!(analytics.policy_frame(second, true));
        assert!(analytics.enabled());
    }
}
