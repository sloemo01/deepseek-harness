//! Narrow cross-lane facade for the provider editor's Host operations.
//!
//! The editor writes through exactly three operations, mirroring
//! `ModelsOperations` in the oracle: credential store/remove and the
//! revision-fenced settings mutation. [`WriteOperationsHost`] adapts any
//! `u155c` [`ModelsWriteHost`](crate::units::u155c::ModelsWriteHost) into this
//! facade, so the integrator only implements the shared host once.

use std::{future::Future, pin::Pin, rc::Rc, sync::Arc};

use crate::units::u155c::{ModelsWriteHost, SettingsPathOp, SettingsWriteOutcome};

/// A platform-local asynchronous reply; adapters can bridge to their own RPC reactor.
pub type EditorReply<T> = Pin<Box<dyn Future<Output = T> + 'static>>;

/// The provider editor's writes, with the outcome language the card renders.
pub trait ProviderEditorHost {
    /// Store one credential literal under its reference.
    /// The reply is the refusal message, or `None` once stored.
    fn store_credential(&self, reference: String, value: String) -> EditorReply<Option<String>>;
    /// Remove one credential reference (idempotent).
    fn remove_credential(&self, reference: String) -> EditorReply<Option<String>>;
    /// Apply path operations to one settings namespace at the opened revision.
    fn write_settings(
        &self,
        ns: String,
        ops: Vec<SettingsPathOp>,
        expected_revision: Option<u64>,
    ) -> EditorReply<SettingsWriteOutcome>;
}

/// Adapt the shared write host into the editor facade exactly as
/// `createModelsOperations` binds the Remote namespaces in the oracle.
pub struct WriteOperationsHost<H>(pub Rc<H>);

impl<H: ModelsWriteHost + 'static> WriteOperationsHost<H> {
    pub fn new(host: Rc<H>) -> Self {
        Self(host)
    }
}

impl<H: ModelsWriteHost + 'static> ProviderEditorHost for WriteOperationsHost<H> {
    fn store_credential(&self, reference: String, value: String) -> EditorReply<Option<String>> {
        let host = self.0.clone();
        Box::pin(async move {
            match host.set_credential(&reference, &value).await {
                Ok(Ok(())) => None,
                Ok(Err(refusal)) => Some(refusal.message),
                Err(error) => Some(format!("{error:#}")),
            }
        })
    }

    fn remove_credential(&self, reference: String) -> EditorReply<Option<String>> {
        let host = self.0.clone();
        Box::pin(async move {
            match host.unset_credential(&reference).await {
                Ok(Ok(())) => None,
                Ok(Err(refusal)) => Some(refusal.message),
                Err(error) => Some(format!("{error:#}")),
            }
        })
    }

    fn write_settings(
        &self,
        ns: String,
        ops: Vec<SettingsPathOp>,
        expected_revision: Option<u64>,
    ) -> EditorReply<SettingsWriteOutcome> {
        let host = self.0.clone();
        Box::pin(async move {
            match host.mutate(&ns, &ops, expected_revision).await {
                Ok(Ok(view)) => SettingsWriteOutcome::Written(Box::new(view)),
                Ok(Err(error)) if error.code == "settings/conflict" => {
                    SettingsWriteOutcome::Conflict(error.message)
                }
                Ok(Err(error)) => SettingsWriteOutcome::Refused(error.message),
                Err(error) => SettingsWriteOutcome::Refused(format!("{error:#}")),
            }
        })
    }
}

/// Convenience: an `Arc` of the shared write host answers the facade directly.
impl<H: ModelsWriteHost + 'static> ProviderEditorHost for Arc<H> {
    fn store_credential(&self, reference: String, value: String) -> EditorReply<Option<String>> {
        let host = self.clone();
        Box::pin(async move {
            match host.set_credential(&reference, &value).await {
                Ok(Ok(())) => None,
                Ok(Err(refusal)) => Some(refusal.message),
                Err(error) => Some(format!("{error:#}")),
            }
        })
    }

    fn remove_credential(&self, reference: String) -> EditorReply<Option<String>> {
        let host = self.clone();
        Box::pin(async move {
            match host.unset_credential(&reference).await {
                Ok(Ok(())) => None,
                Ok(Err(refusal)) => Some(refusal.message),
                Err(error) => Some(format!("{error:#}")),
            }
        })
    }

    fn write_settings(
        &self,
        ns: String,
        ops: Vec<SettingsPathOp>,
        expected_revision: Option<u64>,
    ) -> EditorReply<SettingsWriteOutcome> {
        let host = self.clone();
        Box::pin(async move {
            match host.mutate(&ns, &ops, expected_revision).await {
                Ok(Ok(view)) => SettingsWriteOutcome::Written(Box::new(view)),
                Ok(Err(error)) if error.code == "settings/conflict" => {
                    SettingsWriteOutcome::Conflict(error.message)
                }
                Ok(Err(error)) => SettingsWriteOutcome::Refused(error.message),
                Err(error) => SettingsWriteOutcome::Refused(format!("{error:#}")),
            }
        })
    }
}
