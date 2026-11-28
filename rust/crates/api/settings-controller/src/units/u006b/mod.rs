//! Migration unit `u006b` for `packages/api/settings-controller`.
//!
//! Host Remote owner for the configuration surfaces over the settings-domain
//! seams: the `settings` namespace (redacted reads, three write operations,
//! native document opening) and the `credentials` namespace (batched reference
//! describes plus one-directional writes), ported from the TypeScript oracle
//! files `src/index.ts`, `src/credentials.ts`, and `src/types.ts`.
//!
//! Cross-lane facades live in [`ports`]: the settings service
//! (`crates/settings/settings`), the credential provider seam
//! (`crates/credentials/credentials`), the Cordis service locator, and the
//! native text-file opener (`crates/util/native-command`) are owned by other
//! migration units and are consumed here through narrow traits documented at
//! each definition.

pub mod credentials;
pub mod opener;
pub mod ports;
pub mod settings;
pub mod validation;
pub mod wire;

pub use credentials::{CREDENTIALS_ABSENT_MESSAGE, CredentialsController};
pub use opener::NativeTextFileOpener;
pub use ports::{
    CancelToken, CredentialProviderPort, HostServiceLocator, OpenTextFile, SettingsConflictFacts,
    SettingsDescriptor, SettingsFormsPort, SettingsWriteError, StaticServiceLocator,
};
pub use settings::{SETTINGS_ABSENT_MESSAGE, SettingsController, SettingsWriteInput};
pub use validation::{CREDENTIAL_REF_PATTERN, MAX_DESCRIBE_REFS, is_valid_credential_ref};
pub use wire::{
    CredentialInfo, CredentialInfoMap, JsonValue, RemoteFailure, RemoteResult, SettingsApplies,
    SettingsDescribeValue, SettingsDocumentOpenValue, SettingsNamespaceView, SettingsPathOpView,
    SettingsSecretView,
};
