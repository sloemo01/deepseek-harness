//! Realm-neutral bounded buffering for Host and Client observation sources.
//!
//! Exact port of `shared/bridge/buffer.ts`: retained state, queued events, and
//! source-local sequencing independent of whether frames travel over an in-process
//! channel or a WebSocket.

use dsh_prelude::serde_json::Value;

use crate::units::u046a::cdp::INSPECTOR_PROTOCOL_VERSION;
use crate::units::u046a::ids::{InspectorSourceGeneration, InspectorSourceId};
use crate::units::u046a::json::json_byte_length;
use crate::units::u046a::protocol::{InspectorRecordInput, SourceAppendFrame, SourceReplaceFrame};

const SOURCE_FRAME_OVERHEAD_BYTES: usize = 4_096;
const MAX_TOPIC_CODE_UNITS: usize = 128;
/// Upper bound on the JSON around one replacement state payload: 38 bytes of punctuation
/// and keys, at most 24 for `monotonicMs`, and at most 6 per escaped topic code unit
/// plus quotes (770).
const STATE_RECORD_OVERHEAD_BYTES: usize = 1_024;

/// Compute the payload budget of a source's single retained state topic.
pub fn max_state_payload_bytes(max_frame_bytes: usize) -> usize {
    max_frame_bytes
        .saturating_sub(SOURCE_FRAME_OVERHEAD_BYTES)
        .saturating_sub(STATE_RECORD_OVERHEAD_BYTES)
}

/// Limits and declared topics shared by both source transports.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct InspectorSourceBufferOptions {
    pub topics: Vec<String>,
    pub max_queued_records: usize,
    pub max_queued_bytes: usize,
    pub max_records_per_frame: usize,
    pub max_frame_bytes: usize,
}

#[derive(Debug)]
struct QueuedRecord {
    sequence: u64,
    bytes: usize,
    record: InspectorRecordInput,
}

/// Owns retained state, queued events, and source-local sequencing independently
/// of whether frames travel over an in-process channel or a WebSocket.
pub struct InspectorSourceBuffer {
    options: InspectorSourceBufferOptions,
    queue: Vec<QueuedRecord>,
    state: Vec<(String, InspectorRecordInput)>,
    queued_bytes: usize,
    next_sequence: u64,
    expected_sequence: u64,
}

impl InspectorSourceBuffer {
    pub fn new(options: InspectorSourceBufferOptions) -> Self {
        Self {
            options,
            queue: Vec::new(),
            state: Vec::new(),
            queued_bytes: 0,
            next_sequence: 1,
            expected_sequence: 1,
        }
    }

    /// Whether at least one observation is waiting for transport.
    pub fn has_pending(&self) -> bool {
        !self.queue.is_empty()
    }

    /// Validate and enqueue one observation, dropping the oldest prefix as needed.
    /// A record larger than one transport frame is dropped after consuming its sequence number.
    pub fn publish(
        &mut self,
        topic: &str,
        payload: Value,
        monotonic_ms: f64,
    ) -> Result<(), String> {
        let record = self.record(topic, payload, monotonic_ms)?;
        self.enqueue(record);
        Ok(())
    }

    /// Replace one retained topic and enqueue the same observation for live delivery.
    pub fn set_state(
        &mut self,
        topic: &str,
        payload: Value,
        monotonic_ms: f64,
    ) -> Result<(), String> {
        let record = self.record(topic, payload, monotonic_ms)?;
        // Insertion order is significant: replacement frames iterate retained state in
        // first-insertion order, matching the JavaScript `Map` the protocol mirrors.
        let position = self.state.iter().position(|(key, _)| key == topic);
        let previous = match position {
            Some(index) => Some(std::mem::replace(&mut self.state[index].1, record.clone())),
            None => {
                self.state.push((topic.to_owned(), record.clone()));
                None
            }
        };
        if !self.state_fits() {
            match (position, previous) {
                (Some(index), Some(previous)) => {
                    self.state[index].1 = previous;
                }
                (None, None) => {
                    self.state.retain(|(key, _)| key != topic);
                }
                _ => unreachable!("state entry positions are exclusive"),
            }
            return Err("inspector: source state exceeds the source-frame byte limit".to_owned());
        }
        self.enqueue(record);
        Ok(())
    }

    /// Build a complete state replacement and absorb every preceding queue drop.
    pub fn replacement(
        &mut self,
        source_id: &InspectorSourceId,
        generation: &InspectorSourceGeneration,
    ) -> SourceReplaceFrame {
        let next_sequence = self
            .queue
            .first()
            .map_or(self.next_sequence, |record| record.sequence);
        self.expected_sequence = next_sequence;
        // Retained state is emitted in topic insertion order, matching the TypeScript
        // `Map` iteration order for string keys.
        let records: Vec<InspectorRecordInput> = self
            .state
            .iter()
            .map(|(_, record)| record.clone())
            .collect();
        SourceReplaceFrame {
            v: INSPECTOR_PROTOCOL_VERSION,
            t: "source/replace".to_owned(),
            source_id: source_id.clone(),
            generation: generation.clone(),
            next_sequence,
            records,
        }
    }

    /// Remove and sequence the next transport-sized observation batch.
    pub fn take_batch(
        &mut self,
        source_id: &InspectorSourceId,
        generation: &InspectorSourceGeneration,
    ) -> Option<SourceAppendFrame> {
        if self.queue.is_empty() {
            return None;
        }
        let first_sequence = self.queue.first()?.sequence;
        let mut batch_bytes = SOURCE_FRAME_OVERHEAD_BYTES;
        let mut count = 0usize;
        while count < self.options.max_records_per_frame && count < self.queue.len() {
            let candidate = &self.queue[count];
            if candidate.sequence != first_sequence + count as u64 {
                break;
            }
            if count > 0 && batch_bytes + candidate.bytes > self.options.max_frame_bytes {
                break;
            }
            batch_bytes += candidate.bytes;
            count += 1;
        }
        let batch: Vec<QueuedRecord> = self.queue.drain(..count).collect();
        self.queued_bytes -= batch.iter().map(|item| item.bytes).sum::<usize>();
        let frame = SourceAppendFrame {
            v: INSPECTOR_PROTOCOL_VERSION,
            t: "source/append".to_owned(),
            source_id: source_id.clone(),
            generation: generation.clone(),
            first_sequence,
            dropped_before: first_sequence - self.expected_sequence,
            records: batch.into_iter().map(|item| item.record).collect(),
        };
        self.expected_sequence = first_sequence + frame.records.len() as u64;
        Some(frame)
    }

    /// Discard observations that have not entered a transport frame.
    pub fn discard_pending(&mut self) {
        self.queue.clear();
        self.queued_bytes = 0;
    }

    fn record(
        &self,
        topic: &str,
        payload: Value,
        monotonic_ms: f64,
    ) -> Result<InspectorRecordInput, String> {
        if topic.is_empty() || topic.chars().count() > MAX_TOPIC_CODE_UNITS {
            return Err(format!(
                "inspector: topic must contain 1 to {MAX_TOPIC_CODE_UNITS} characters"
            ));
        }
        if !self.options.topics.iter().any(|declared| declared == "*")
            && !self.options.topics.iter().any(|declared| declared == topic)
        {
            return Err(format!(
                "inspector: source does not declare topic {}",
                Value::String(topic.to_owned())
            ));
        }
        // serde_json values are lossless JSON data by construction.
        if !monotonic_ms.is_finite() {
            return Err("inspector: monotonicMs must be finite".to_owned());
        }
        Ok(InspectorRecordInput {
            monotonic_ms,
            topic: topic.to_owned(),
            payload,
        })
    }

    fn enqueue(&mut self, record: InspectorRecordInput) {
        let bytes = json_byte_length(
            &dsh_prelude::serde_json::to_value(&record).expect("validated records serialize"),
        );
        let sequence = self.next_sequence;
        self.next_sequence += 1;
        if bytes + SOURCE_FRAME_OVERHEAD_BYTES > self.options.max_frame_bytes {
            return;
        }
        self.queue.push(QueuedRecord {
            sequence,
            bytes,
            record,
        });
        self.queued_bytes += bytes;
        while self.queue.len() > self.options.max_queued_records
            || self.queued_bytes > self.options.max_queued_bytes
        {
            let dropped = self.queue.remove(0);
            self.queued_bytes -= dropped.bytes;
        }
    }

    fn state_fits(&self) -> bool {
        let records: Vec<&InspectorRecordInput> =
            self.state.iter().map(|(_, record)| record).collect();
        let bytes = json_byte_length(
            &dsh_prelude::serde_json::to_value(&records).expect("validated records serialize"),
        );
        bytes + SOURCE_FRAME_OVERHEAD_BYTES <= self.options.max_frame_bytes
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    fn options() -> InspectorSourceBufferOptions {
        InspectorSourceBufferOptions {
            topics: vec!["state".to_owned(), "events".to_owned()],
            max_queued_records: 4,
            max_queued_bytes: 16_384,
            max_records_per_frame: 2,
            max_frame_bytes: 8_192,
        }
    }

    fn identity() -> (InspectorSourceId, InspectorSourceGeneration) {
        (
            InspectorSourceId::new("source-1").unwrap(),
            InspectorSourceGeneration::new("generation-1").unwrap(),
        )
    }

    #[test]
    fn rejects_undeclared_and_empty_topics() {
        let mut buffer = InspectorSourceBuffer::new(options());
        let error = buffer.publish("other", json!(null), 1.0).unwrap_err();
        assert_eq!(error, "inspector: source does not declare topic \"other\"");
        assert_eq!(
            buffer.publish("", json!(null), 1.0).unwrap_err(),
            "inspector: topic must contain 1 to 128 characters"
        );
        assert_eq!(
            buffer.publish("events", json!(null), f64::NAN).unwrap_err(),
            "inspector: monotonicMs must be finite"
        );
    }

    #[test]
    fn wildcard_topic_accepts_any_topic() {
        let mut options = options();
        options.topics = vec!["*".to_owned()];
        let mut buffer = InspectorSourceBuffer::new(options);
        buffer.publish("anything", json!(null), 1.0).unwrap();
    }

    #[test]
    fn sequences_batches_within_record_limits() {
        let mut buffer = InspectorSourceBuffer::new(options());
        for index in 0..3 {
            buffer.publish("events", json!(index), 1.0).unwrap();
        }
        let (source_id, generation) = identity();
        let first = buffer.take_batch(&source_id, &generation).unwrap();
        assert_eq!(first.first_sequence, 1);
        assert_eq!(first.dropped_before, 0);
        assert_eq!(first.records.len(), 2);
        let second = buffer.take_batch(&source_id, &generation).unwrap();
        assert_eq!(second.first_sequence, 3);
        assert_eq!(second.dropped_before, 0);
        assert_eq!(second.records.len(), 1);
        assert!(buffer.take_batch(&source_id, &generation).is_none());
    }

    #[test]
    fn drops_oldest_prefix_when_queue_bounds_are_exceeded() {
        let mut buffer = InspectorSourceBuffer::new(options());
        for index in 0..6 {
            buffer.publish("events", json!(index), 1.0).unwrap();
        }
        let (source_id, generation) = identity();
        let frame = buffer.take_batch(&source_id, &generation).unwrap();
        // Records 1 and 2 were dropped while queueing; the first retained record is 3.
        assert_eq!(frame.first_sequence, 3);
        assert_eq!(frame.dropped_before, 2);
    }

    #[test]
    fn replacement_reports_dropped_prefix_once() {
        let mut buffer = InspectorSourceBuffer::new(options());
        for index in 0..6 {
            buffer.publish("events", json!(index), 1.0).unwrap();
        }
        let (source_id, generation) = identity();
        let replacement = buffer.replacement(&source_id, &generation);
        assert_eq!(replacement.next_sequence, 3);
        let frame = buffer.take_batch(&source_id, &generation).unwrap();
        assert_eq!(frame.dropped_before, 0);
    }

    #[test]
    fn oversized_record_consumes_its_sequence() {
        let mut buffer = InspectorSourceBuffer::new(options());
        buffer
            .publish("events", json!("x".repeat(8_192)), 1.0)
            .unwrap();
        buffer.publish("events", json!(1), 2.0).unwrap();
        let (source_id, generation) = identity();
        let frame = buffer.take_batch(&source_id, &generation).unwrap();
        assert_eq!(frame.first_sequence, 2);
        assert_eq!(frame.dropped_before, 1);
        assert_eq!(frame.records.len(), 1);
    }

    #[test]
    fn set_state_rejects_replacement_exceeding_frame_budget() {
        let mut options = options();
        options.max_frame_bytes = 4_200;
        let mut buffer = InspectorSourceBuffer::new(options);
        buffer.set_state("state", json!("small"), 1.0).unwrap();
        let error = buffer
            .set_state("state", json!("x".repeat(4_096)), 2.0)
            .unwrap_err();
        assert_eq!(
            error,
            "inspector: source state exceeds the source-frame byte limit"
        );
        // The previous retained state is restored after rejection.
        let (source_id, generation) = identity();
        let replacement = buffer.replacement(&source_id, &generation);
        assert_eq!(replacement.records.len(), 1);
        assert_eq!(replacement.records[0].payload, json!("small"));
    }

    #[test]
    fn replacement_contains_retained_state() {
        let mut buffer = InspectorSourceBuffer::new(options());
        buffer.set_state("state", json!({"a": 1}), 1.0).unwrap();
        let (source_id, generation) = identity();
        let replacement = buffer.replacement(&source_id, &generation);
        assert_eq!(replacement.t, "source/replace");
        assert_eq!(replacement.v, INSPECTOR_PROTOCOL_VERSION);
        assert_eq!(replacement.records.len(), 1);
        assert_eq!(replacement.records[0].topic, "state");
    }

    #[test]
    fn discard_pending_clears_queue_but_keeps_state() {
        let mut buffer = InspectorSourceBuffer::new(options());
        buffer.set_state("state", json!(1), 1.0).unwrap();
        buffer.publish("events", json!(2), 2.0).unwrap();
        buffer.discard_pending();
        assert!(!buffer.has_pending());
        let (source_id, generation) = identity();
        let replacement = buffer.replacement(&source_id, &generation);
        assert_eq!(replacement.records.len(), 1);
    }

    #[test]
    fn max_state_payload_bytes_subtracts_both_overheads() {
        assert_eq!(max_state_payload_bytes(8_192), 8_192 - 4_096 - 1_024);
    }
}
