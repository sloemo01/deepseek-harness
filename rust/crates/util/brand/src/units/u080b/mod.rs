//! Duplicate-install-safe nominal primitive helpers.
//!
//! Rust represents the TypeScript compile-time brand as a zero-sized type
//! parameter. The wrapper carries no runtime state beyond the primitive, so
//! comparison, cloning, serialization through `Deref`, and independently
//! compiled copies of this crate remain behaviorally interchangeable.

use std::fmt;
use std::hash::{Hash, Hasher};
use std::marker::PhantomData;
use std::ops::Deref;

/// A primitive value carrying a compile-time-only brand `B`.
#[derive(Debug)]
pub struct Branded<B, T = String> {
    value: T,
    marker: PhantomData<fn(B) -> B>,
}

impl<B, T> Branded<B, T> {
    /// Apply a compile-time brand without changing the value.
    pub fn new(value: T) -> Self {
        Self {
            value,
            marker: PhantomData,
        }
    }

    /// Consume the wrapper and return the primitive.
    pub fn into_inner(self) -> T {
        self.value
    }

    /// Borrow the primitive.
    pub fn as_inner(&self) -> &T {
        &self.value
    }
}

impl<B, T: Clone> Clone for Branded<B, T> {
    fn clone(&self) -> Self {
        Self::new(self.value.clone())
    }
}

impl<B, T: Copy> Copy for Branded<B, T> {}

impl<B, T: PartialEq> PartialEq for Branded<B, T> {
    fn eq(&self, other: &Self) -> bool {
        self.value == other.value
    }
}

impl<B, T: Eq> Eq for Branded<B, T> {}

impl<B, T: PartialOrd> PartialOrd for Branded<B, T> {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        self.value.partial_cmp(&other.value)
    }
}

impl<B, T: Ord> Ord for Branded<B, T> {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.value.cmp(&other.value)
    }
}

impl<B, T: Hash> Hash for Branded<B, T> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.value.hash(state);
    }
}

impl<B, T: fmt::Display> fmt::Display for Branded<B, T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.value.fmt(f)
    }
}

impl<B, T> Deref for Branded<B, T> {
    type Target = T;

    fn deref(&self) -> &Self::Target {
        &self.value
    }
}

impl<B, T> From<T> for Branded<B, T> {
    fn from(value: T) -> Self {
        Self::new(value)
    }
}

/// Apply a compile-time string brand without changing the value.
pub fn brand_string<B, T>(value: T) -> Branded<B, T> {
    Branded::new(value)
}

/// Apply a compile-time number brand without changing the value.
pub fn brand_number<B, T>(value: T) -> Branded<B, T> {
    Branded::new(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    enum SessionIdBrand {}

    #[test]
    fn branding_preserves_primitive_behavior() {
        let value = brand_string::<SessionIdBrand, _>("session-1".to_string());
        assert_eq!(value.as_str(), "session-1");
        assert_eq!(value.to_string(), "session-1");
        assert_eq!(
            value,
            Branded::<SessionIdBrand, _>::new("session-1".to_string())
        );
    }

    #[test]
    fn number_brands_copy_and_order_like_numbers() {
        let one = brand_number::<SessionIdBrand, _>(1u64);
        let two = brand_number::<SessionIdBrand, _>(2u64);
        assert!(one < two);
        assert_eq!(one.into_inner(), 1);
    }
}
