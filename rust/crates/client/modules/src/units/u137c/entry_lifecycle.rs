//! Loader lifecycle operations shared by live graph reconciliation and code replacement.

use std::sync::Arc;

use super::entries::ClientEntryPort;

/// Release a runtime before clearing its entry fiber so Loader refresh can import new code.
/// The concrete Loader port owns registry deletion and asynchronous inertia.
pub async fn tear_down_entry_fiber(entry: &Arc<dyn ClientEntryPort>) -> Result<(), String> {
    entry.tear_down_fiber().await
}
