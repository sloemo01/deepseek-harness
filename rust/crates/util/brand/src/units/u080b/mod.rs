//! Duplicate-install-safe nominal primitive helpers.
//!
//! TypeScript brands are compile-time-only intersections. Rust represents the
//! same contract with zero-sized marker parameters: values serialize, compare,
//! hash, and log as their primitive while two marker types remain
//! non-interchangeable at compile time.

use std::borrow::Borrow;
use std::cmp::Ordering;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::marker::PhantomData;
use std::ops::{Add, Deref, Div, Mul, Neg, Rem, Sub};

/// A string carrying a compile-time-only brand `B`.
///
/// `B` is normally a zero-sized type declared by the domain that owns the
/// identifier. The representation is exactly the underlying string; cloning or
/// serializing it introduces no runtime brand metadata.
#[repr(transparent)]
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

impl<B> Clone for Branded<B> {
    fn clone(&self) -> Self {
        Self::new(self.value.clone())
    }
}
impl<B> fmt::Debug for Branded<B> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&self.value, formatter)
    }
}
impl<B> PartialEq for Branded<B> {
    fn eq(&self, other: &Self) -> bool {
        self.value == other.value
    }
}
impl<B> Eq for Branded<B> {}
impl<B> PartialOrd for Branded<B> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl<B> Ord for Branded<B> {
    fn cmp(&self, other: &Self) -> Ordering {
        self.value.cmp(&other.value)
    }
}
impl<B> PartialEq<str> for Branded<B> {
    fn eq(&self, other: &str) -> bool {
        self.as_str() == other
    }
}
impl<B> PartialEq<&str> for Branded<B> {
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == *other
    }
}
impl<B> PartialEq<String> for Branded<B> {
    fn eq(&self, other: &String) -> bool {
        self.value == *other
    }
}
impl<B> PartialEq<Branded<B>> for str {
    fn eq(&self, other: &Branded<B>) -> bool {
        self == other.as_str()
    }
}
impl<B> PartialEq<Branded<B>> for &str {
    fn eq(&self, other: &Branded<B>) -> bool {
        *self == other.as_str()
    }
}
impl<B> PartialEq<Branded<B>> for String {
    fn eq(&self, other: &Branded<B>) -> bool {
        self.as_str() == other.as_str()
    }
}
impl<B> PartialOrd<str> for Branded<B> {
    fn partial_cmp(&self, other: &str) -> Option<Ordering> {
        self.as_str().partial_cmp(other)
    }
}
impl<B> PartialOrd<&str> for Branded<B> {
    fn partial_cmp(&self, other: &&str) -> Option<Ordering> {
        self.as_str().partial_cmp(*other)
    }
}
impl<B> PartialOrd<String> for Branded<B> {
    fn partial_cmp(&self, other: &String) -> Option<Ordering> {
        self.as_str().partial_cmp(other.as_str())
    }
}
impl<B> PartialOrd<Branded<B>> for str {
    fn partial_cmp(&self, other: &Branded<B>) -> Option<Ordering> {
        self.partial_cmp(other.as_str())
    }
}
impl<B> PartialOrd<Branded<B>> for &str {
    fn partial_cmp(&self, other: &Branded<B>) -> Option<Ordering> {
        (*self).partial_cmp(other.as_str())
    }
}
impl<B> PartialOrd<Branded<B>> for String {
    fn partial_cmp(&self, other: &Branded<B>) -> Option<Ordering> {
        self.as_str().partial_cmp(other.as_str())
    }
}
impl<B> Borrow<str> for Branded<B> {
    fn borrow(&self) -> &str {
        self.as_str()
    }
}
impl<B> AsRef<str> for Branded<B> {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}
impl<B> Deref for Branded<B> {
    type Target = str;

    fn deref(&self) -> &Self::Target {
        self.as_str()
    }
}
impl<B> fmt::Display for Branded<B> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.value, formatter)
    }
}
impl<B> Hash for Branded<B> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.value.hash(state);
    }
}
impl<B> From<Branded<B>> for String {
    fn from(value: Branded<B>) -> Self {
        value.into_inner()
    }
}
impl<'a, B> From<&'a Branded<B>> for &'a str {
    fn from(value: &'a Branded<B>) -> Self {
        value.as_str()
    }
}
impl<B> serde::Serialize for Branded<B> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.value)
    }
}
impl<'de, B> serde::Deserialize<'de> for Branded<B> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        <String as serde::Deserialize>::deserialize(deserializer).map(Self::new)
    }
}

/// A number carrying a compile-time-only brand `B`.
///
/// The primitive is an IEEE-754 double, matching the TypeScript `number`
/// representation including fractional values, infinities, and NaN.
#[repr(transparent)]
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

    /// Consume the brand and return the primitive value.
    pub fn into_inner(self) -> f64 {
        self.value
    }
}

impl<B> Clone for BrandedNumber<B> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<B> Copy for BrandedNumber<B> {}
impl<B> fmt::Debug for BrandedNumber<B> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&self.value, formatter)
    }
}
impl<B> PartialEq for BrandedNumber<B> {
    fn eq(&self, other: &Self) -> bool {
        self.value == other.value
    }
}
impl<B> PartialOrd for BrandedNumber<B> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        self.value.partial_cmp(&other.value)
    }
}
impl<B> PartialEq<f64> for BrandedNumber<B> {
    fn eq(&self, other: &f64) -> bool {
        self.value == *other
    }
}
impl<B> PartialEq<BrandedNumber<B>> for f64 {
    fn eq(&self, other: &BrandedNumber<B>) -> bool {
        *self == other.value
    }
}
impl<B> PartialOrd<f64> for BrandedNumber<B> {
    fn partial_cmp(&self, other: &f64) -> Option<Ordering> {
        self.value.partial_cmp(other)
    }
}
impl<B> PartialOrd<BrandedNumber<B>> for f64 {
    fn partial_cmp(&self, other: &BrandedNumber<B>) -> Option<Ordering> {
        self.partial_cmp(&other.value)
    }
}
impl<B> Deref for BrandedNumber<B> {
    type Target = f64;

    fn deref(&self) -> &Self::Target {
        &self.value
    }
}
impl<B> fmt::Display for BrandedNumber<B> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.value, formatter)
    }
}
impl<B> Hash for BrandedNumber<B> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        if self.value.is_nan() {
            f64::NAN.to_bits().hash(state);
        } else if self.value == 0.0 {
            0.0_f64.to_bits().hash(state);
        } else {
            self.value.to_bits().hash(state);
        }
    }
}
impl<B> From<BrandedNumber<B>> for f64 {
    fn from(value: BrandedNumber<B>) -> Self {
        value.into_inner()
    }
}
impl<B> serde::Serialize for BrandedNumber<B> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_f64(self.value)
    }
}
impl<'de, B> serde::Deserialize<'de> for BrandedNumber<B> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        <f64 as serde::Deserialize>::deserialize(deserializer).map(Self::new)
    }
}

macro_rules! implement_number_operator {
    ($operator:ident, $method:ident) => {
        impl<B, C> $operator<BrandedNumber<C>> for BrandedNumber<B> {
            type Output = f64;

            fn $method(self, rhs: BrandedNumber<C>) -> Self::Output {
                self.value.$method(rhs.value)
            }
        }
        impl<B> $operator<f64> for BrandedNumber<B> {
            type Output = f64;

            fn $method(self, rhs: f64) -> Self::Output {
                self.value.$method(rhs)
            }
        }
        impl<B> $operator<BrandedNumber<B>> for f64 {
            type Output = f64;

            fn $method(self, rhs: BrandedNumber<B>) -> Self::Output {
                self.$method(rhs.value)
            }
        }
    };
}

implement_number_operator!(Add, add);
implement_number_operator!(Sub, sub);
implement_number_operator!(Mul, mul);
implement_number_operator!(Div, div);
implement_number_operator!(Rem, rem);

impl<B> Neg for BrandedNumber<B> {
    type Output = f64;

    fn neg(self) -> Self::Output {
        -self.value
    }
}

/// Apply a compile-time string brand without changing the value.
pub fn brand_string<B>(value: impl Into<String>) -> Branded<B> {
    Branded::new(value)
}

/// Apply a compile-time number brand without changing the value.
pub fn brand_number<B>(value: impl Into<f64>) -> BrandedNumber<B> {
    BrandedNumber::new(value.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::hash_map::DefaultHasher;

    struct SessionId;
    struct ToolCallId;
    struct Seq;
    struct LogOffset;

    fn hash_value<T: Hash>(value: T) -> u64 {
        let mut hasher = DefaultHasher::new();
        value.hash(&mut hasher);
        hasher.finish()
    }

    #[test]
    fn string_brands_preserve_primitive_behavior() {
        let id = brand_string::<SessionId>("session");
        let cloned = id.clone();

        assert_eq!(id, cloned);
        assert_eq!(id, "session");
        assert_eq!("session", id);
        assert!(id < "session-suffix");
        assert!("se" < id);
        assert_eq!(id.as_str(), "session");
        assert_eq!(id.len(), "session".len());
        assert_eq!(format!("{id}"), "session");
        assert_eq!(format!("{id:?}"), "\"session\"");
        assert_eq!(serde_json::to_string(&id).unwrap(), "\"session\"");

        let decoded: Branded<SessionId> = serde_json::from_str("\"session\"").unwrap();
        assert_eq!(decoded, id);
        let rebranded = brand_string::<SessionId>(cloned);
        assert_eq!(rebranded, id);
        assert_eq!(String::from(id), "session");
    }

    #[test]
    fn string_brand_types_stay_nominal() {
        assert_ne!(
            std::any::type_name::<Branded<SessionId>>(),
            std::any::type_name::<Branded<ToolCallId>>()
        );
    }

    #[test]
    fn number_brands_preserve_primitive_behavior() {
        let seq = brand_number::<Seq>(7);
        let copied = seq;

        assert_eq!(seq.get(), 7.0);
        assert_eq!(copied.into_inner(), 7.0);
        assert_eq!(seq, 7.0);
        assert_eq!(7.0, seq);
        assert!(seq > 6.0);
        assert!(8.0 > seq);
        assert_eq!(format!("{seq}"), "7");
        assert_eq!(format!("{seq:?}"), "7.0");
        assert_eq!(serde_json::to_string(&seq).unwrap(), "7.0");

        let decoded: BrandedNumber<Seq> = serde_json::from_str("7.0").unwrap();
        assert_eq!(decoded, seq);
        let rebranded = brand_number::<Seq>(seq);
        assert_eq!(rebranded, seq);
        assert_eq!(f64::from(seq), 7.0);
    }

    #[test]
    fn number_arithmetic_returns_unbranded_numbers() {
        let seq = brand_number::<Seq>(7.0);
        let offset = brand_number::<LogOffset>(2.0);

        let sum: f64 = seq + offset;
        assert_eq!(sum, 9.0);
        assert_eq!(seq - 1.0, 6.0);
        assert_eq!(20.0 / offset, 10.0);
        assert_eq!(seq * offset, 14.0);
        assert_eq!(seq % offset, 1.0);
        assert_eq!(-seq, -7.0);
    }

    #[test]
    fn brands_apply_no_validation() {
        let empty = brand_string::<SessionId>("");
        assert!(empty.is_empty());

        let nan = brand_number::<Seq>(f64::NAN);
        assert!(nan.is_nan());
        assert_ne!(nan, nan);
        let infinite = brand_number::<Seq>(f64::INFINITY);
        assert!(infinite.is_infinite());
    }

    #[test]
    fn numeric_hash_is_consistent_with_primitive_equality() {
        assert_eq!(
            hash_value(brand_number::<Seq>(0.0)),
            hash_value(brand_number::<Seq>(-0.0))
        );
    }
}
