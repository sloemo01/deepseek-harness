//! Zero-dependency circular deque for queues that retain entries across
//! asynchronous work.

const MIN_CAPACITY: usize = 16;

/// A circular deque with amortized constant-time insertion and removal.
/// Removed entries are dropped immediately, and sparse storage shrinks after
/// the live entry count reaches one quarter of its capacity.
pub struct Deque<T> {
    buffer: Vec<Option<T>>,
    head: usize,
    count: usize,
}

impl<T> Default for Deque<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> Deque<T> {
    /// Create an empty deque with the TypeScript implementation's minimum capacity.
    pub fn new() -> Self {
        Self {
            buffer: std::iter::repeat_with(|| None).take(MIN_CAPACITY).collect(),
            head: 0,
            count: 0,
        }
    }

    /// Number of entries available to remove.
    pub fn size(&self) -> usize {
        self.count
    }

    /// Whether the deque contains no entries.
    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    /// Append one entry after the current tail.
    pub fn push_back(&mut self, value: T) {
        self.ensure_capacity();
        let tail = self.head + self.count;
        let index = if tail < self.buffer.len() {
            tail
        } else {
            tail - self.buffer.len()
        };
        self.buffer[index] = Some(value);
        self.count += 1;
    }

    /// Insert one entry before the current head.
    pub fn push_front(&mut self, value: T) {
        self.ensure_capacity();
        self.head = if self.head == 0 {
            self.buffer.len() - 1
        } else {
            self.head - 1
        };
        self.buffer[self.head] = Some(value);
        self.count += 1;
    }

    /// Remove the current head entry and drop its retained reference.
    pub fn pop_front(&mut self) -> Option<T> {
        if self.count == 0 {
            return None;
        }
        let value = self.buffer[self.head].take();
        self.head += 1;
        if self.head == self.buffer.len() {
            self.head = 0;
        }
        self.count -= 1;
        self.compact();
        value
    }

    /// Drop every entry and release the current backing storage.
    pub fn clear(&mut self) {
        self.buffer = std::iter::repeat_with(|| None).take(MIN_CAPACITY).collect();
        self.head = 0;
        self.count = 0;
    }

    fn ensure_capacity(&mut self) {
        if self.count < self.buffer.len() {
            return;
        }
        self.resize(self.buffer.len() * 2);
    }

    fn compact(&mut self) {
        if self.count == 0 {
            self.head = 0;
            return;
        }
        if self.buffer.len() > MIN_CAPACITY && self.count <= self.buffer.len() / 4 {
            self.resize((self.buffer.len() / 2).max(MIN_CAPACITY));
        }
    }

    fn resize(&mut self, capacity: usize) {
        let mut next = Vec::with_capacity(capacity);
        next.resize_with(capacity, || None);
        let mut source = self.head;
        for index in 0..self.count {
            next[index] = self.buffer[source].take();
            source += 1;
            if source == self.buffer.len() {
                source = 0;
            }
        }
        self.buffer = next;
        self.head = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_order_across_wrap_and_growth() {
        let mut deque = Deque::new();
        for value in 0..40 {
            deque.push_back(value);
        }
        for value in -20..0 {
            deque.push_front(value);
        }
        for expected in -20..40 {
            assert_eq!(deque.pop_front(), Some(expected));
        }
        assert_eq!(deque.pop_front(), None);
    }

    #[test]
    fn repeated_shrinking_keeps_live_entries() {
        let mut deque = Deque::new();
        for value in 0..100 {
            deque.push_back(value);
        }
        for _ in 0..96 {
            deque.pop_front();
        }
        deque.push_back(100);
        assert_eq!(deque.size(), 5);
        assert_eq!(deque.pop_front(), Some(96));
    }
}
