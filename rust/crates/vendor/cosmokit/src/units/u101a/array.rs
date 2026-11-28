//! Array set and normalization helpers ported from `vendor/cosmokit/src/array.ts`.

/// Return true when every item in `array2` is present in `array1`.
pub fn contain<T: PartialEq>(array1: &[T], array2: &[T]) -> bool {
    array2.iter().all(|item| array1.contains(item))
}

/// Return items that appear in both arrays, preserving `array1` order and duplicates.
pub fn intersection<T: PartialEq + Clone>(array1: &[T], array2: &[T]) -> Vec<T> {
    array1
        .iter()
        .filter(|item| array2.contains(item))
        .cloned()
        .collect()
}

/// Return items from `array1` that do not appear in `array2`.
pub fn difference<S: PartialEq + Clone>(array1: &[S], array2: &[S]) -> Vec<S> {
    array1
        .iter()
        .filter(|item| !array2.contains(item))
        .cloned()
        .collect()
}

/// Return the set-union of two arrays while preserving first occurrence order.
pub fn union<T: PartialEq + Clone>(array1: &[T], array2: &[T]) -> Vec<T> {
    deduplicate(
        &array1
            .iter()
            .chain(array2.iter())
            .cloned()
            .collect::<Vec<_>>(),
    )
}

/// Remove duplicate values while preserving first occurrence order.
pub fn deduplicate<T: PartialEq + Clone>(array: &[T]) -> Vec<T> {
    let mut result = Vec::with_capacity(array.len());
    for item in array {
        if !result.contains(item) {
            result.push(item.clone());
        }
    }
    result
}

/// Remove one item from an array and report whether it was found.
pub fn remove<T: PartialEq>(list: &mut Vec<T>, item: &T) -> bool {
    if let Some(index) = list.iter().position(|entry| entry == item) {
        list.remove(index);
        true
    } else {
        false
    }
}

/// Normalize optional scalar input to an array.
pub fn make_array<T>(source: Option<T>) -> Vec<T> {
    source.into_iter().collect()
}

/// Normalize an either scalar-or-vector input to a vector.
pub fn make_array_from<T: Clone>(source: Option<&[T]>) -> Vec<T> {
    source.unwrap_or_default().to_vec()
}
