//! Platform-neutral client-composition rules for the notification plugin.
//!
//! The concrete Cordis/slot owner supplies account-stream events, Settings-entry
//! refreshes, locale changes, and disposal. This module applies the exact lifecycle
//! decisions without depending on that unfinished integration layer.

use super::Event;
use super::lifecycle::{AccountNotificationId, NotificationLifecycle};
use super::view::Interaction;

/// Account UI status that owns a usable stored credential.
pub const CREDENTIAL_STORED: &str = "credential-stored";

/// Whether account notifications may run for the projected account state.
pub fn notification_account_signed_in(status: &str, failed: bool) -> bool {
    status == CREDENTIAL_STORED && !failed
}

/// Apply one `account-ui/change` projection. `reset` identifies credential or
/// connection replacement rather than a login-progress update.
pub fn account_ui_changed(lifecycle: &NotificationLifecycle, signed_in: bool, reset: bool) {
    if reset || !signed_in {
        lifecycle.end();
    }
    if signed_in && reset {
        lifecycle.begin();
    }
}

/// Apply the initial account snapshot after subscriptions are installed.
pub fn initial_account_snapshot(lifecycle: &NotificationLifecycle, signed_in: bool) {
    account_ui_changed(lifecycle, signed_in, true);
}

/// Settings entry restarts polling with an immediate read.
pub async fn account_ui_refreshed(lifecycle: &NotificationLifecycle) {
    lifecycle.refresh().await;
}

/// Locale changes refresh existing content without another roster read.
pub async fn locale_changed(lifecycle: &NotificationLifecycle, locale: impl Into<String>) {
    lifecycle.set_locale(locale).await;
}

/// Plugin disposal and account-carrier failure end the lifecycle identically.
pub fn notification_plugin_disposed(lifecycle: &NotificationLifecycle) {
    lifecycle.end();
}

/// Forward a GPUI card interaction into the authoritative controller exactly
/// as the source slot subscription does. Dismissed cards have already been
/// removed locally in the render model; lifecycle validation remains decisive.
pub fn notice_interaction(lifecycle: &NotificationLifecycle, interaction: &Interaction) {
    let id = AccountNotificationId::new(interaction.id.clone());
    match interaction.event {
        Event::Displayed => lifecycle.shown(&id),
        Event::CtaClicked => lifecycle.cta_clicked(&id),
        Event::Dismissed => lifecycle.dismiss(&id),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_unfailed_stored_credential_is_signed_in() {
        assert!(notification_account_signed_in("credential-stored", false));
        assert!(!notification_account_signed_in("credential-stored", true));
        assert!(!notification_account_signed_in("signed-out", false));
    }
}
