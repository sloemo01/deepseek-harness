//! Host-half activation lifecycle helpers.
//!
//! The TypeScript implementation hangs a guarded JavaScript plugin under Cordis's
//! `cordis-dynamic` fiber. Native integration uses this narrow activation interface: the
//! JavaScript compatibility process, or a future fully native adapter, reports its declared
//! injects and owns disposal/invocation while Rust keeps lifecycle state and diagnostics.

use dsh_prelude::async_trait;
use serde_json::Value;

use crate::units::u095c::types::CordisErrorDetails;

/// One mounted host-half fiber/activation.
#[async_trait]
pub trait HostActivation: Send + Sync {
    /// Services declared in `inject`, in declaration order.
    fn inject(&self) -> Vec<String>;
    /// Whether an invoke handler is currently registered.
    fn has_method(&self, method: &str) -> bool;
    /// Currently registered method names. Native adapters that cannot enumerate methods keep
    /// the empty default; JavaScript activations provide exact live registration state.
    fn methods(&self) -> Vec<String> {
        Vec::new()
    }
    /// Invoke one active Host handler.
    async fn invoke(&self, method: &str, args: Value) -> Result<Value, CordisErrorDetails>;
    /// Dispose all plugin-owned effects. Disposal must be idempotent.
    async fn dispose(&self);
}

/// Host service existence read used while computing a parked fiber's missing injects.
pub trait ServiceDirectory: Send + Sync {
    fn has_service(&self, name: &str) -> bool;
    /// Service names currently resolvable by the Host composition. Integrations backed by a
    /// real Cordis registry override this; minimal embedding directories may know membership
    /// only and keep the empty default.
    fn service_names(&self) -> Vec<String> {
        Vec::new()
    }
}

impl<F> ServiceDirectory for F
where
    F: Fn(&str) -> bool + Send + Sync,
{
    fn has_service(&self, name: &str) -> bool {
        self(name)
    }
}

/// The services a settled fiber declared in `inject` that do not exist yet, in declaration order.
pub fn missing_services(
    directory: &dyn ServiceDirectory,
    activation: &dyn HostActivation,
) -> Vec<String> {
    activation
        .inject()
        .into_iter()
        .filter(|service| !directory.has_service(service))
        .collect()
}

/// Translate a startup collision into the user-actionable replacement diagnostic, exactly as
/// the TypeScript lifecycle helper does before rethrowing.
pub fn host_startup_error(message: &str) -> String {
    if message.contains("already registered") {
        format!(
            "{message} — to REPLACE something an earlier dynamic package registered, first stop that package through its runner or the Cordis panel before running the new version."
        )
    } else {
        message.to_owned()
    }
}

/// Apply the lifecycle helper's exact startup-error transformation to a failure raised while
/// mounting a host half. Disposal is performed by the caller before this conversion, matching
/// `startHostHalf`'s no-failed-fiber-lingers guarantee.
pub fn startup_failure_details(mut details: CordisErrorDetails) -> CordisErrorDetails {
    details.message = host_startup_error(&details.message);
    details
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Activation;
    #[async_trait]
    impl HostActivation for Activation {
        fn inject(&self) -> Vec<String> {
            vec!["tools".into(), "timer".into()]
        }
        fn has_method(&self, _method: &str) -> bool {
            false
        }
        async fn invoke(&self, _method: &str, _args: Value) -> Result<Value, CordisErrorDetails> {
            Ok(Value::Null)
        }
        async fn dispose(&self) {}
    }

    #[test]
    fn missing_services_preserves_declaration_order() {
        let activation = Activation;
        let directory = |name: &str| name == "timer";
        assert_eq!(missing_services(&directory, &activation), ["tools"]);
    }

    #[test]
    fn collision_errors_teach_replacement() {
        assert!(
            host_startup_error("service x already registered").contains("first stop that package")
        );
        assert_eq!(host_startup_error("other"), "other");
    }
}
