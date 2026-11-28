//! Host owner of the `credentials` Remote namespace: the reference half of
//! the credential seam as a browser configuration page reads and writes it.
//!
//! Ports `packages/api/settings-controller/src/credentials.ts`. The service
//! carries every wire obligation the credential seam itself does not: the
//! batch fan-out bound, the field-by-field view projection, the
//! reference-grammar guard, and the refusal mapping. Full secret values cross
//! in one direction only — no method here returns one.

use super::ports::{CredentialProviderPort, HostServiceLocator};
use super::validation;
use super::wire::{
    CredentialInfo, CredentialInfoMap, RemoteFailure, RemoteResult, credential_rejected_details,
};
use std::sync::Arc;

/// Missing-provider diagnostic, verbatim from the oracle.
pub const CREDENTIALS_ABSENT_MESSAGE: &str = "credentials service is absent: this deployment does not mount a credential provider (e.g. @deepseek-ai/dsh-credentials-local) in its composition";

/// Host service backing the generated `remote.credentials` namespace.
pub struct CredentialsController {
    locator: Arc<dyn HostServiceLocator>,
}

impl CredentialsController {
    /// Register the credentials namespace. The namespace stays registered when
    /// a provider is absent so calls can return the configuration API's
    /// actionable missing-provider diagnostic.
    pub fn new(locator: Arc<dyn HostServiceLocator>) -> Self {
        Self { locator }
    }

    /// The Cordis service key this controller mounts under.
    pub fn service_key() -> &'static str {
        "credentialsController"
    }

    /// The Remote namespace this controller serves.
    pub fn namespace() -> &'static str {
        "credentials"
    }

    /// The namespace's published methods in declaration order, mirroring the
    /// oracle's `remoteMethods` answer. Every invocation is direct.
    pub fn remote_methods() -> &'static [&'static str] {
        &["describe", "set", "unset"]
    }

    /// Resolve the optional provider or report how to supply it.
    fn provider(&self) -> RemoteResult<Arc<dyn CredentialProviderPort>> {
        self.locator
            .credentials()
            .ok_or_else(|| RemoteFailure::internal(CREDENTIALS_ABSENT_MESSAGE))
    }

    /// Describe several references for one configuration surface. Batched
    /// because a settings page describes every reference its rows name at
    /// once, and one round trip keeps those rows from settling separately.
    ///
    /// `refs` is at most [`validation::MAX_DESCRIBE_REFS`] entries; a name
    /// outside the grammar rejects the whole call as `gateway/bad-request`.
    pub async fn describe(&self, refs: Vec<String>) -> RemoteResult<CredentialInfoMap> {
        if let Err(issues) = validation::validate_describe_refs(&refs) {
            return Err(RemoteFailure::bad_request(
                "invalid payload for credentials.describe",
                issues,
            ));
        }
        let credentials = self.provider()?;
        // One batch settles together: every reference is described
        // concurrently, as the oracle's `Promise.all` does.
        let answers = futures::future::join_all(
            refs.iter()
                .map(|reference| {
                    let credentials = Arc::clone(&credentials);
                    let reference = reference.clone();
                    async move { credentials.describe(&reference).await }
                })
                .collect::<Vec<_>>(),
        )
        .await;
        let mut entries = CredentialInfoMap::new();
        for (reference, answer) in refs.iter().zip(answers) {
            let info: CredentialInfo = answer.map_err(RemoteFailure::internal)?;
            // The projection the oracle writes field by field is structural
            // in Rust: `CredentialInfo` is a closed type, so nothing beyond
            // the declared view can cross.
            entries.insert(reference.clone(), info);
        }
        Ok(entries)
    }

    /// Store one value from a configuration surface. The value crosses the
    /// wire in this direction only: no read path returns it.
    pub async fn set(&self, reference: String, value: String) -> RemoteResult<()> {
        if let Err(issues) = validation::validate_set_request(&reference, &value) {
            return Err(RemoteFailure::bad_request(
                "invalid payload for credentials.set",
                issues,
            ));
        }
        let credentials = self.provider()?;
        self.write(&reference, || credentials.set(&reference, &value))
            .await
    }

    /// Remove one reference from a configuration surface.
    pub async fn unset(&self, reference: String) -> RemoteResult<()> {
        if let Err(issues) = validation::validate_write_ref(&reference) {
            return Err(RemoteFailure::bad_request(
                "invalid payload for credentials.unset",
                issues,
            ));
        }
        let credentials = self.provider()?;
        self.write(&reference, || credentials.unset(&reference))
            .await
    }

    /// Run one remote write and report every refusal as `credential/rejected`
    /// carrying the seam's own message: a provider refusal, such as a stored
    /// document that no longer parses, is what a settings page must show
    /// verbatim. The details name only the reference, so no failure path can
    /// carry the value back out.
    async fn write<F, Fut>(&self, reference: &str, write: F) -> RemoteResult<()>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = Result<(), String>>,
    {
        write().await.map_err(|message| {
            RemoteFailure::new(
                "credential/rejected",
                message,
                credential_rejected_details(reference),
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u006b::ports::StaticServiceLocator;
    use async_trait::async_trait;
    use std::collections::HashMap;
    use std::sync::Mutex;

    /// In-memory provider mirroring the oracle tests' `MemoryCredentials`.
    struct MemoryCredentials {
        values: Mutex<HashMap<String, String>>,
    }

    impl MemoryCredentials {
        fn seeded(seed: &[(&str, &str)]) -> Self {
            Self {
                values: Mutex::new(
                    seed.iter()
                        .map(|(key, value)| (key.to_string(), value.to_string()))
                        .collect(),
                ),
            }
        }
    }

    #[async_trait]
    impl CredentialProviderPort for MemoryCredentials {
        async fn describe(&self, reference: &str) -> Result<CredentialInfo, String> {
            let configured = self.values.lock().unwrap().contains_key(reference);
            Ok(CredentialInfo {
                configured,
                source: configured.then(|| "memory".to_owned()),
                writable: true,
                masked: None,
            })
        }

        async fn set(&self, reference: &str, value: &str) -> Result<(), String> {
            self.values
                .lock()
                .unwrap()
                .insert(reference.to_owned(), value.to_owned());
            Ok(())
        }

        async fn unset(&self, reference: &str) -> Result<(), String> {
            self.values.lock().unwrap().remove(reference);
            Ok(())
        }
    }

    fn controller_with(provider: Option<Arc<dyn CredentialProviderPort>>) -> CredentialsController {
        CredentialsController::new(Arc::new(StaticServiceLocator {
            settings: None,
            credentials: provider,
        }))
    }

    #[tokio::test]
    async fn missing_provider_reports_actionable_internal_error() {
        let controller = controller_with(None);
        for result in [
            controller
                .describe(vec!["DEEPSEEK_API_KEY".to_owned()])
                .await
                .err(),
            controller
                .set("DEEPSEEK_API_KEY".to_owned(), "sk-live".to_owned())
                .await
                .err(),
            controller.unset("DEEPSEEK_API_KEY".to_owned()).await.err(),
        ] {
            let failure = result.expect("must fail");
            assert_eq!(failure.code, "gateway/internal");
            assert_eq!(failure.message, CREDENTIALS_ABSENT_MESSAGE);
            assert_eq!(failure.details, serde_json::json!({}));
        }
    }

    #[tokio::test]
    async fn invalid_reference_is_bad_request_on_every_method() {
        let controller = controller_with(Some(Arc::new(MemoryCredentials::seeded(&[]))));
        let batch = controller
            .describe(vec!["DEEPSEEK_API_KEY".to_owned(), "not a var".to_owned()])
            .await
            .unwrap_err();
        assert_eq!(batch.code, "gateway/bad-request");
        let set = controller
            .set("not a var".to_owned(), "sk-live".to_owned())
            .await
            .unwrap_err();
        assert_eq!(set.code, "gateway/bad-request");
        let unset = controller.unset("not a var".to_owned()).await.unwrap_err();
        assert_eq!(unset.code, "gateway/bad-request");
    }

    #[tokio::test]
    async fn batch_bound_accepts_sixty_four_and_rejects_sixty_five() {
        let controller = controller_with(Some(Arc::new(MemoryCredentials::seeded(&[]))));
        let accepted: Vec<String> = (0..64).map(|i| format!("REF_{i}")).collect();
        assert_eq!(
            controller.describe(accepted.clone()).await.unwrap().len(),
            64
        );
        let mut over = accepted;
        over.push("REF_64".to_owned());
        assert_eq!(
            controller.describe(over).await.unwrap_err().code,
            "gateway/bad-request"
        );
    }

    #[tokio::test]
    async fn describe_answers_one_map_values_excluded() {
        let controller = controller_with(Some(Arc::new(MemoryCredentials::seeded(&[(
            "DEEPSEEK_API_KEY",
            "sk-seeded",
        )]))));
        let described = controller
            .describe(vec![
                "DEEPSEEK_API_KEY".to_owned(),
                "OPENAI_API_KEY".to_owned(),
            ])
            .await
            .unwrap();
        assert_eq!(
            described["DEEPSEEK_API_KEY"],
            CredentialInfo {
                configured: true,
                source: Some("memory".to_owned()),
                writable: true,
                masked: None,
            }
        );
        assert_eq!(
            described["OPENAI_API_KEY"],
            CredentialInfo {
                configured: false,
                source: None,
                writable: true,
                masked: None,
            }
        );
        assert!(
            !serde_json::to_string(&described)
                .unwrap()
                .contains("sk-seeded")
        );
    }

    #[tokio::test]
    async fn set_and_unset_round_trip_through_the_same_references() {
        let controller = controller_with(Some(Arc::new(MemoryCredentials::seeded(&[]))));
        controller
            .set("DEEPSEEK_API_KEY".to_owned(), "sk-live".to_owned())
            .await
            .unwrap();
        assert!(
            controller
                .describe(vec!["DEEPSEEK_API_KEY".to_owned()])
                .await
                .unwrap()["DEEPSEEK_API_KEY"]
                .configured
        );
        controller
            .unset("DEEPSEEK_API_KEY".to_owned())
            .await
            .unwrap();
        assert!(
            !controller
                .describe(vec!["DEEPSEEK_API_KEY".to_owned()])
                .await
                .unwrap()["DEEPSEEK_API_KEY"]
                .configured
        );
    }

    #[tokio::test]
    async fn refused_write_names_only_the_reference() {
        struct Rejecting;
        #[async_trait]
        impl CredentialProviderPort for Rejecting {
            async fn describe(&self, _reference: &str) -> Result<CredentialInfo, String> {
                unreachable!()
            }
            async fn set(&self, _reference: &str, _value: &str) -> Result<(), String> {
                Err("the stored document no longer parses".to_owned())
            }
            async fn unset(&self, _reference: &str) -> Result<(), String> {
                unreachable!()
            }
        }
        let controller = controller_with(Some(Arc::new(Rejecting)));
        let failure = controller
            .set("DEEPSEEK_API_KEY".to_owned(), "sk-live".to_owned())
            .await
            .unwrap_err();
        assert_eq!(failure.code, "credential/rejected");
        assert!(failure.message.contains("no longer parses"));
        assert_eq!(
            failure.details,
            serde_json::json!({ "ref": "DEEPSEEK_API_KEY" })
        );
    }

    #[tokio::test]
    async fn empty_value_is_bad_request() {
        let controller = controller_with(Some(Arc::new(MemoryCredentials::seeded(&[]))));
        let failure = controller
            .set("DEEPSEEK_API_KEY".to_owned(), String::new())
            .await
            .unwrap_err();
        assert_eq!(failure.code, "gateway/bad-request");
    }
}
