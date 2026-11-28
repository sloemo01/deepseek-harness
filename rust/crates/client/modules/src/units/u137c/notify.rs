//! Subscriber notification for page-owned observable sources.

use std::sync::Arc;

/// Call every subscriber; one panicking subscriber does not skip the rest.
pub fn notify_subscribers(listeners: &[Arc<dyn Fn() + Send + Sync>], label: &str) {
    for listener in listeners {
        if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| listener())).is_err() {
            dsh_ui_prelude::tracing::error!("client-modules: {label} subscriber failed");
        }
    }
}
