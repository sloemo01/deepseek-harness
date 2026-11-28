//! Duplicate-install-safe nominal primitive helpers.
//!
//! TypeScript brands are compile-time-only intersections. Rust represents the
//! same contract with zero-sized marker parameters: values serialize, compare,
//! hash, and log as their primitive while two marker types remain
//! non-interchangeable at compile time.

use std::fmt;
use std::hash::{Hash, Hasher};
use std::marker::PhantomData;

/// A string carrying a compile-time-only brand `B`.
///
/// `B` is normally a zero-sized type declared by the domain that owns the
/// identifier. The representation is exactly the underlying string; cloning or
/// serializing it introduces no runtime brand metadata.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Branded<B> {
    value: String,
    marker: PhantomData<fn() -> B>,
}

impl<B> Branded<B> {
    /// Apply a compile-time string brand without changing the value.
    pub fn new(value: impl Into<String>) -> Self {
        Self {
            value: value.into(),
            marker: PhantomData,
        }
    }

    /// Borrow the primitive value.
    pub fn as_str(&self) -> &str {
        &self.value
    }

    /// Consume the brand and return the primitive value.
    pub fn into_inner(self) -> String {
        self.value
    }
}

impl<B> std::borrow::Borrow<str> for Branded<B> {
    fn borrow(&self) -> &str {
        self.as_str()
    }
}
impl<B> AsRef<str> for Branded<B> {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}
impl<B> fmt::Display for Branded<B> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.value)
    }
}
impl<B> Hash for Branded<B> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.value.hash(state);
    }
}
impl<B> serde::Serialize for Branded<B> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serde::Serialize::serialize(&self.value, serializer)
    }
}
impl<'de, B> serde::Deserialize<'de> for Branded<B> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        <String as serde::Deserialize>::deserialize(deserializer).map(Self::new)
    }
}

/// A number carrying a compile-time-only brand `B`.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub struct BrandedNumber<B> {
    value: f64,
    marker: PhantomData<fn() -> B>,
}

impl<B> BrandedNumber<B> {
    /// Apply a compile-time number brand without changing the value.
    pub fn new(value: f64) -> Self {
        Self {
            value,
            marker: PhantomData,
        }
    }

    /// Return the primitive value.
    pub fn get(self) -> f64 {
        self.value
    }
}

impl<B> fmt::Display for BrandedNumber<B> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.value.fmt(formatter)
    }
}
impl<B> Hash for BrandedNumber<B> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.value.to_bits().hash(state);
    }
}
impl<B> serde::Serialize for BrandedNumber<B> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serde::Serialize::serialize(&self.value, serializer)
    }
}
impl<'de, B> serde::Deserialize<'de> for BrandedNumber<B> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        <f64 as serde::Deserialize>::deserialize(deserializer).map(Self::new)
    }
}

/// Apply a compile-time string brand without changing the value.
pub fn brand_string<B>(value: impl Into<String>) -> Branded<B> {
    Branded::new(value)
}

/// Apply a compile-time number brand without changing the value.
pub fn brand_number<B>(value: f64) -> BrandedNumber<B> {
    BrandedNumber::new(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct SessionId;
    struct Seq;

    #[test]
    fn brands_preserve_primitive_behavior() {
        let id = brand_string::<SessionId>("session");
        assert_eq!(id.as_str(), "session");
        assert_eq!(serde_json::to_string(&id).unwrap(), "\"session\"");
        let seq = brand_number::<Seq>(4.0);
        assert_eq!(seq.get(), 4.0);
        assert_eq!(serde_json::to_string(&seq).unwrap(), "4.0");
    }
}
