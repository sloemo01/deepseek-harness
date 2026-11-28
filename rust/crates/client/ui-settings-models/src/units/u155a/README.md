# Models configuration and onboarding copy

The generated `src/units/mod.rs` must declare `pub mod u155a;` (already present on the fetched scaffold). The Models Host binds `ModelsConfig::credential_onboarding` to the `credentialOnboarding` volatile composition field, defaulting to true. The original Host plugin performs no other registration.

The GPUI Models onboarding owner passes the app locale to `onboarding_copy`. Its eight dictionaries preserve paragraph boundaries, punctuation and the original localized button labels. The welcome notice checks and writes `WELCOME_NOTICE_VERSION` under `WELCOME_NOTICE_ACK_FIELD` in `WELCOME_NOTICE_SETTINGS_NAMESPACE`. Leave credentials and acknowledgement persistence to their existing Host owners; this module does not duplicate the Models panel or the onboarding dialog.
