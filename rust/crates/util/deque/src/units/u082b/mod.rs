//! Zero-dependency circular deque for queues that retain entries across
//! asynchronous work.
//!
//! Rust's `VecDeque` supplies the same circular-buffer behavior as the
//! TypeScript implementation: amortized constant-time insertion/removal and no
//! retained references after removal.

use std::collections::VecDeque;

/// A circular deque with amortized constant-time insertion and removal.
#[derive(Debug, Clone)]
pub struct Deque<T> {
    buffer: VecDeque<T>,
}

impl<T> Default for Deque<T> {
    fn default() -> Self {
        Self {
            buffer: VecDeque::new(),
        }
    }
}

impl<T> Deque<T> {
    /// Create an empty deque.
    pub fn new() -> Self {
        Self::default()
    }

    /// Number of entries available to remove.
    pub fn size(&self) -> usize {
        self.buffer.len()
    }

    /// Whether the deque has no entries.
    pub fn is_empty(&self) -> bool {
        self.buffer.is_empty()
    }

    /// Append one entry after the current tail.
    pub fn push_back(&mut self, value: T) {
        self.buffer.push_back(value);
    }

    /// Insert one entry before the current head.
    pub fn push_front(&mut self, value: T) {
        self.buffer.push_front(value);
    }

    /// Remove the current head entry and clear its retained reference.
    pub fn pop_front(&mut self) -> Option<T> {
        self.buffer.pop_front()
    }

    /// Remove the current tail entry and clear its retained reference.
    pub fn pop_back(&mut self) -> Option<T> {
        self.buffer.pop_back()
    }

    /// Borrow the current head entry.
    pub fn front(&self) -> Option<&T> {
        self.buffer.front()
    }

    /// Borrow the current tail entry.
    pub fn back(&self) -> Option<&T> {
        self.buffer.back()
    }

    /// Drop every entry and release spare backing storage.
    pub fn clear(&mut self) {
        self.buffer.clear();
        self.buffer.shrink_to_fit();
    }

    /// Iterate from head to tail.
    pub fn iter(&self) -> impl Iterator<Item = &T> {
        self.buffer.iter()
    }
}

impl<T> FromIterator<T> for Deque<T> {
    fn from_iter<I: IntoIterator<Item = T>>(iter: I) -> Self {
        Self {
            buffer: iter.into_iter().collect(),
        }
    }
}

impl<T> IntoIterator for Deque<T> {
    type Item = T;
    type IntoIter = std::collections::vec_deque::IntoIter<T>;

    fn into_iter(self) -> Self::IntoIter {
        self.buffer.into_iter()
    }
}

impl<'a, T> IntoIterator for &'a Deque<T> {
    type Item = &'a T;
    type IntoIter = std::collections::vec_deque::Iter<'a, T>;

    fn into_iter(self) -> Self::IntoIter {
        self.buffer.iter()
    }
}

#[cfg(test)]
mod tests {
    use super::Deque;

    #[test]
    fn preserves_queue_order() {
        let mut deque = Deque::new();
        for value in 0..1000 {
            deque.push_back(value);
        }
        assert_eq!(deque.size(), 1000);
        for value in 0..1000 {
            assert_eq!(deque.pop_front(), Some(value));
        }
        assert_eq!(deque.pop_front(), None);
    }

    #[test]
    fn supports_front_insertion() {
        let mut deque = (2..5).collect::<Deque<_>>();
        deque.push_front(1);
        deque.push_back(5);
        assert_eq!(
            deque.iter().copied().collect::<Vec<_>>(),
            vec![1, 2, 3, 4, 5]
        );
    }
}
