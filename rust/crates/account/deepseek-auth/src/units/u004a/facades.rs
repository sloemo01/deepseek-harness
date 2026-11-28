//! Narrow integration facades for contracts owned by other migration units.
//!
//! Each trait here is the narrowest local seam this unit needs; the integration pass binds them to the real
//! implementations. See `README.md` in this unit directory for the precise mapping.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use dsh_prelude::anyhow;
use tokio_util::sync::CancellationToken;

use super::types::{BoxedVoidFuture, CredentialRef};

/// A boxed future with a typed output, used by the object-safe facades.
pub type BoxedResultFuture<T> = Pin<Box<dyn Future<Output = anyhow::Result<T>> + Send + 'static>>;

/// How `resolveCredentialRef` and `credentialRefConfigured` read a reference in the TypeScript oracle: the mounted
/// credentials service when present, otherwise the launch environment, with an empty value counting as absent.
///
/// INTEGRATION POINT (`dsh-credentials`, unit `u007`): the integration pass implements this facade over the real
/// credentials service and launch-environment snapshot. The facade contract, mirroring the TypeScript helpers:
///
/// - `resolve`: credentials service mounted → `(await credentials.resolve(ref))?.value`; otherwise the launch
///   environment entry's value, or `None` when the entry is absent or empty. Store failures propagate as `Err`.
/// - `configured`: credentials service mounted → `(await credentials.describe(ref)).configured`; otherwise whether
///   the launch environment entry's value has nonzero length. Store failures propagate.
pub trait CredentialRefResolver: Send + Sync {
    /// Resolve the secret behind a reference, or `None` when absent or empty.
    fn resolve<'a>(&'a self, reference: &'a CredentialRef) -> BoxedResultFuture<Option<String>>;
    /// Whether the authoritative source holds a value for the reference, without reading the value.
    fn configured<'a>(&'a self, reference: &'a CredentialRef) -> BoxedResultFuture<bool>;
}

/// The frozen environment of one launch, narrowed to the single lookup this unit performs.
///
/// INTEGRATION POINT (`dsh-launch-environment`): the integration pass implements this over the real
/// `LaunchEnvironmentSnapshot`, returning the winning entry's value (`snapshot.get(name)?.value`). Only
/// `DEEPSEEK_BASE_URL` is read here.
pub trait LaunchEnvironment: Send + Sync {
    /// The value of one variable, or `None` when no layer supplies it.
    fn get(&self, name: &str) -> Option<String>;
}

/// The credential the account service releases for one request, mirroring `AccountRequestCredential` in
/// `@deepseek-ai/dsh-deepseek-account`: headers carrying the sign-in token, a revocation signal aborting at
/// sign-out, and a rejection callback invalidating exactly this token after an HTTP 401.
pub struct AccountRequestCredential {
    /// Request headers carrying the credential (`authorization` in the account protocol).
    pub headers: Vec<(String, String)>,
    /// Aborts when the account signs out while requests may carry this credential.
    pub revoked: CancellationToken,
    /// Invalidate this exact token. Storage failures are contained by the owner.
    pub reject: Arc<dyn Fn() -> BoxedVoidFuture + Send + Sync + 'static>,
}

/// The account service narrowed to the one operation this unit calls.
///
/// INTEGRATION POINT (`dsh-account-deepseek-account`): the integration pass implements this facade over the real
/// `DeepSeekAccount` service's `resolveRequestCredential(endpoint)`; the account service is *optional* in the
/// TypeScript oracle (`ctx.get('deepseekAccount')`), so the service itself injects `Option` of this facade.
pub trait AccountCredentialProvider: Send + Sync {
    /// Release the sign-in credential for one endpoint, or `None` when no account is signed in for it.
    fn resolve_request_credential<'a>(
        &'a self,
        endpoint: &'a str,
    ) -> BoxedResultFuture<Option<AccountRequestCredential>>;
}
