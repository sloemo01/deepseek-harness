//! Source locators and converter-owned identities for shared PDF reuse.

use std::fmt::{Display, Formatter};

use dsh_prelude::serde::{Deserialize, Serialize};

macro_rules! branded_string {
    ($name:ident, $doc:literal) => {
        #[doc = $doc]
        #[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
        #[serde(crate = "dsh_prelude::serde", transparent)]
        pub struct $name(String);

        impl $name {
            /// Label a value with this branded identity type.
            pub fn new(value: impl Into<String>) -> Self {
                Self(value.into())
            }

            /// Borrow the opaque identity text. Consumers must not parse it.
            pub fn as_str(&self) -> &str {
                &self.0
            }

            /// Consume the wrapper and return the opaque identity text.
            pub fn into_string(self) -> String {
                self.0
            }
        }

        impl Display for $name {
            fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
                f.write_str(&self.0)
            }
        }

        impl From<String> for $name {
            fn from(value: String) -> Self {
                Self(value)
            }
        }

        impl From<&str> for $name {
            fn from(value: &str) -> Self {
                Self(value.to_owned())
            }
        }
    };
}

branded_string!(
    OfficeSourceKey,
    "Authorized execution scope and canonical source path, encoded by the consumer."
);
branded_string!(
    OfficeKitGeneration,
    "One provider lifetime, including its engine, rendering settings, and font configuration."
);
branded_string!(
    OfficeKitKey,
    "Provider generation and source-content digest; consumers must not parse it."
);

/// Label an authorized source locator for pre-read deduplication.
pub fn office_source_key(key: impl Into<String>) -> OfficeSourceKey {
    OfficeSourceKey::new(key)
}

/// Label a provider lifetime.
pub fn office_kit_generation(value: impl Into<String>) -> OfficeKitGeneration {
    OfficeKitGeneration::new(value)
}

/// Label a converter-owned content identity.
pub fn office_kit_key(value: impl Into<String>) -> OfficeKitKey {
    OfficeKitKey::new(value)
}

#[cfg(test)]
mod tests {
    use super::{OfficeKitKey, office_kit_key};

    #[test]
    fn identities_are_opaque_strings() {
        let key: OfficeKitKey = office_kit_key("generation:digest");
        assert_eq!(key.as_str(), "generation:digest");
        assert_eq!(OfficeKitKey::from("x").into_string(), "x");
    }
}
