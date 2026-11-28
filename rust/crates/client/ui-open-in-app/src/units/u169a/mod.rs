//! Migration unit `u169a` — native port of `packages/client/ui-open-in-app`.
//!
//! Scope of this unit:
//!
//! - [`locales`]: the complete `open-in-app` dictionaries (zh source of truth,
//!   en/ja/es/fr/de/ru/pt key-identical), product names shared verbatim.
//! - [`applications`]: nameable catalog ids (`APP_LABEL_KEY`) and the
//!   host-shared route strings (`dsh-host-open-in-app/shared`).
//! - [`outcome`]: settled gesture types (`PresentedOpenOutcome` projection).
//! - [`controller`]: directory catalog, persisted choice, launch carrier
//!   (`OpenInAppController`).
//! - [`open_path`]: desktop availability, per-association-class answer cache
//!   with icon interning and staleness ordering (`OpenInAppPathController`).
//! - [`open_toast`]: outcome announcement store with the mobile-success /
//!   everywhere-failure rule.
//! - [`view`]: the GPUI split button (`OpenTargetButton.tsx` +
//!   `OpenTargetButton.module.css` geometry) and the toast overlay banner.
//!
//! Cross-lane facades (each documented at its definition):
//!
//! - `SnapshotStore` is `dsh-client-store`'s crate-owned single-threaded cell
//!   (`dsh_client_store::cell`), standing in for the web client's
//!   `createSnapshotStore` uSES contract; the stores here intern `Rc` payloads
//!   and are never persisted, so the canonical engine's bounds do not apply.
//! - [`controller::OpenInAppFetch`] binds the browser `fetch` carrier.
//! - [`open_path::OpenInAppPathRemote`] binds `remote.session` path actions.
//!
//! Slot registrations, context menus, and the keyboard shortcut are adapter
//! concerns owned by the shell integration layer; this unit exposes the
//! behavior-complete pieces they compose.

pub mod applications;
pub mod controller;
pub mod locales;
pub mod open_path;
pub mod open_toast;
pub mod outcome;
pub mod view;

#[cfg(test)]
mod tests {
    use super::{
        applications::app_label_key,
        locales::{KEYS, message, message_with},
        open_path::association_key,
        open_toast::{OpenInAppToastSource, toast_copy_key},
        outcome::{OpenInAppOutcome, OpenInAppPathFailure},
    };
    use dsh_ui_prelude::Locale;

    #[test]
    fn association_classes_follow_the_extension_rule() {
        assert_eq!(association_key("/tmp/a.rs"), "extension:.rs");
        assert_eq!(association_key("C:\\x\\y.PNG"), "extension:.PNG");
        // A name without an extension (`Makefile`, `.env`) is its own class.
        assert_eq!(association_key("/tmp/Makefile"), "path:/tmp/Makefile");
        assert_eq!(association_key("/tmp/.env"), "path:/tmp/.env");
        assert_eq!(association_key("/tmp/a."), "path:/tmp/a.");
    }

    #[test]
    fn label_keys_cover_the_nameable_catalog() {
        assert_eq!(app_label_key("vscode"), Some("app.vscode"));
        assert_eq!(app_label_key("finder"), Some("app.finder"));
        assert_eq!(app_label_key("unknown-app"), None);
    }

    #[test]
    fn locale_fallback_and_substitution() {
        assert_eq!(message(Locale::En, "path.open"), "Open");
        assert_eq!(message(Locale::Zh, "path.open"), "打开");
        assert_eq!(
            message_with(Locale::En, "open.title", &[("app", "Zed")]),
            "Open in Zed"
        );
        assert_eq!(
            message_with(Locale::Zh, "path.appDefault", &[("app", "访达")]),
            "访达（默认）"
        );
        // Missing keys render the namespace path so gaps stay visible.
        assert_eq!(
            message(Locale::En, "no.such.key"),
            "open-in-app:no.such.key"
        );
        assert!(KEYS.contains(&"app.konsole"));
    }

    #[test]
    fn toast_announces_failures_and_mobile_successes_only() {
        let desktop = OpenInAppToastSource::new(false);
        desktop.report(OpenInAppOutcome::Opened);
        assert!(desktop.toast.get().is_none());
        desktop.report(OpenInAppOutcome::Skipped);
        assert!(desktop.toast.get().is_none());
        desktop.report(OpenInAppOutcome::Failed(OpenInAppPathFailure::RevealError));
        let state = desktop.toast.get().expect("failure announces everywhere");
        assert_eq!(state.seq, 1);
        assert_eq!(toast_copy_key(&state.outcome), "path.revealError");
        desktop.dismiss();
        assert!(desktop.toast.get().is_none());

        let mobile = OpenInAppToastSource::new(true);
        mobile.report(OpenInAppOutcome::Revealed);
        let state = mobile.toast.get().expect("mobile success announces");
        assert_eq!(toast_copy_key(&state.outcome), "path.revealed");
    }
}
