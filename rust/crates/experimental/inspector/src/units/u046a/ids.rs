//! Opaque, role-branded identifiers used at Inspector process and wire boundaries.

use dsh_prelude::serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;

/// Validate the opaque identifier shape shared by every Inspector identity role.
pub fn validate_inspector_id(value: &str, label: &str) -> Result<(), String> {
    if value.is_empty() || value.len() > 256 {
        return Err(format!(
            "inspector protocol: {label} must contain 1 to 256 characters"
        ));
    }
    Ok(())
}

macro_rules! inspector_id_type {
    ($name:ident, $label:literal, $doc:literal) => {
        #[doc = $doc]
        #[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
        pub struct $name(String);

        impl $name {
            /// Validate and construct this opaque identifier.
            pub fn new(value: impl Into<String>) -> Result<Self, String> {
                let value = value.into();
                validate_inspector_id(&value, $label)?;
                Ok(Self(value))
            }

            /// Borrow the opaque wire text without exposing ownership rules.
            pub fn as_str(&self) -> &str {
                &self.0
            }

            /// Consume this identifier as its wire representation.
            pub fn into_string(self) -> String {
                self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str(&self.0)
            }
        }

        impl AsRef<str> for $name {
            fn as_ref(&self) -> &str {
                self.as_str()
            }
        }

        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.serialize_str(&self.0)
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                let value = String::deserialize(deserializer)?;
                Self::new(value).map_err(dsh_prelude::serde::de::Error::custom)
            }
        }
    };
}

inspector_id_type!(
    InspectorSourceId,
    "sourceId",
    "Stable identity of one logical observation source."
);
inspector_id_type!(
    InspectorSourceGeneration,
    "generation",
    "Identity of one source connection generation."
);
inspector_id_type!(
    ClientRuntimeSessionId,
    "sessionId",
    "Identity of one DevTools connection's Client Runtime state."
);
inspector_id_type!(
    ClientRuntimeRequestId,
    "requestId",
    "Identity of one in-flight Worker-to-Client Runtime operation."
);
inspector_id_type!(
    ClientSourceSessionId,
    "sessionId",
    "Identity of one DevTools connection's Client source catalog session."
);
inspector_id_type!(
    ClientSourceRequestId,
    "requestId",
    "Identity of one in-flight Worker-to-Client source operation."
);
inspector_id_type!(
    ClientRemoteObjectHandle,
    "handle",
    "Opaque reference to an object retained inside one Client Runtime session."
);
inspector_id_type!(
    InspectorQueryRequestId,
    "requestId",
    "Identity of one in-flight Inspector query."
);
inspector_id_type!(
    InspectorRealmId,
    "realmId",
    "Worker identity of one active Host or Client realm incarnation."
);
inspector_id_type!(
    RuntimeBackendObjectHandle,
    "handle",
    "Backend-owned object handle interpreted only by its realm session."
);
inspector_id_type!(
    RuntimeScriptKey,
    "scriptKey",
    "Backend-independent identity of one script in a realm catalog."
);
inspector_id_type!(
    InspectorObjectRegistryId,
    "registryId",
    "Identity of one source-local object registry."
);
inspector_id_type!(
    InspectorObjectHandle,
    "objectHandle",
    "Opaque source-local object handle."
);
inspector_id_type!(
    CordisRuntimeSourceId,
    "sourceId",
    "Consumer-visible identity of one inspected Cordis runtime."
);
