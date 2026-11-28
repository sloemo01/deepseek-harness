use std::sync::Arc;

use dsh_prelude::futures::future::BoxFuture;

use super::{ModelsSettingsStore, ProviderDirectoryEntry, ProviderRow};

/// A registration guard. Dropping it withdraws the contribution or listener.
pub struct Subscription(Option<Box<dyn FnOnce() + Send>>);

impl Subscription {
    pub fn new(dispose: impl FnOnce() + Send + 'static) -> Self {
        Self(Some(Box::new(dispose)))
    }
}

impl Drop for Subscription {
    fn drop(&mut self) {
        if let Some(dispose) = self.0.take() {
            dispose();
        }
    }
}

pub const MODELS_COPY_NAMESPACE: &str = "settings.models";
pub const PROVIDER_CARD_SLOT: &str = "settings.models.provider-card";
pub const MODELS_FOOTER_SLOT: &str = "settings.models.footer";
pub const SIGN_IN_SLOT: &str = "settings.models.sign-in";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlotKind {
    Keyed,
    List,
    Single,
}

/// Child slot declared by a Models contribution; all children have root scope.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChildSlot {
    pub name: &'static str,
    pub kind: SlotKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModelsRegistration {
    pub parent: &'static str,
    pub id: &'static str,
    pub order: i32,
    pub label_key: Option<&'static str>,
    pub children: &'static [ChildSlot],
}

const MODELS: ModelsRegistration = ModelsRegistration {
    parent: "settings.section",
    id: "models",
    order: 10,
    label_key: Some("nav"),
    children: &[
        ChildSlot {
            name: PROVIDER_CARD_SLOT,
            kind: SlotKind::Keyed,
        },
        ChildSlot {
            name: MODELS_FOOTER_SLOT,
            kind: SlotKind::List,
        },
    ],
};
const WELCOME: ModelsRegistration = ModelsRegistration {
    parent: "settings.onboarding",
    id: "welcome-notice",
    order: -100,
    label_key: None,
    children: &[],
};
const OFFICIAL: ModelsRegistration = ModelsRegistration {
    parent: "settings.onboarding",
    id: "deepseek-official",
    order: 0,
    label_key: None,
    children: &[ChildSlot {
        name: SIGN_IN_SLOT,
        kind: SlotKind::Single,
    }],
};

/// Electron excluded Web welcome and automatic DeepSeek onboarding because its
/// native shell owned onboarding. Explicit DeepSeek reopening remains registered.
pub fn registrations(
    native_shell_owns_onboarding: bool,
) -> impl Iterator<Item = ModelsRegistration> {
    [
        Some(MODELS),
        (!native_shell_owns_onboarding).then_some(WELCOME),
        Some(OFFICIAL),
    ]
    .into_iter()
    .flatten()
}

/// Read the synced choice live until the official step mounts.
pub fn official_automatic(
    native_shell_owns_onboarding: bool,
    credential_onboarding: Option<bool>,
) -> bool {
    !native_shell_owns_onboarding && credential_onboarding.unwrap_or(true)
}

/// Dispatch for a card with a directory row, including adopted-provider drafts.
pub struct ProviderCardExtras<'a> {
    pub entry_key: &'a str,
    pub provider: &'a ProviderDirectoryEntry,
    pub configured: bool,
    pub key_configured: bool,
}

impl<'a> From<&'a ProviderRow> for ProviderCardExtras<'a> {
    fn from(row: &'a ProviderRow) -> Self {
        let credential = if row.api_key_env.is_some() {
            &row.credential
        } else {
            &row.derived_credential
        };
        Self {
            entry_key: &row.entry.declaration.settings_ns,
            provider: &row.entry,
            configured: row.configured,
            key_configured: credential
                .as_ref()
                .is_some_and(|credential| credential.configured),
        }
    }
}

pub struct ModelsFooterOwner;

/// Optional account choice before the credential editor.
pub struct SignInOwner<Complete, UseApiKey> {
    pub complete: Complete,
    pub use_api_key: UseApiKey,
}

pub const INVALIDATIONS: [&str; 5] = [
    "settings/document-updated",
    "credentials/record-updated",
    "credentials/reference-updated",
    "llm/adapters-updated",
    "connection/reset",
];

/// Mount against the owner event stream after the shared settings mirror.
/// The supplied scheduler must run the refresh through publication.
pub fn follow_model_invalidations(
    controller: Arc<ModelsSettingsStore>,
    mut subscribe: impl FnMut(&'static str, Arc<dyn Fn() + Send + Sync>) -> Subscription,
    schedule: impl Fn(BoxFuture<'static, ()>) + Send + Sync + 'static,
) -> Vec<Subscription> {
    let refresh: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
        if let Some(load) = controller.refresh_if_loaded() {
            schedule(load.refresh);
        }
    });
    INVALIDATIONS
        .into_iter()
        .map(|event| subscribe(event, refresh.clone()))
        .collect()
}
