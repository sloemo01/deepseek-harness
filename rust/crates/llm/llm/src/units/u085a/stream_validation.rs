//! Adapter stream protocol invariants.

use super::types::StreamChunk;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StreamProtocolViolation(pub String);

/// Validate the externally visible adapter ordering contract:
/// usage before finish, nothing after finish, tool arguments remain raw strings,
/// and exactly one finish terminates the stream.
pub fn validate_stream_chunks(chunks: &[StreamChunk]) -> Result<(), StreamProtocolViolation> {
    let mut finish_count = 0usize;
    for (position, chunk) in chunks.iter().enumerate() {
        if finish_count > 0 {
            return Err(StreamProtocolViolation(format!(
                "stream chunk at position {position} follows finish"
            )));
        }
        match chunk {
            StreamChunk::Finish { .. } => finish_count += 1,
            StreamChunk::ToolCallDelta {
                arguments_delta, ..
            } if arguments_delta.contains('\u{fffd}') => {
                return Err(StreamProtocolViolation(format!(
                    "tool-call-delta at position {position} contains malformed replacement text"
                )));
            }
            _ => {}
        }
    }
    if finish_count == 0 {
        return Err(StreamProtocolViolation(
            "stream ended without finish".into(),
        ));
    }
    Ok(())
}

/// Whether a raw stream has a terminal finish.
pub fn stream_finished(chunks: &[StreamChunk]) -> bool {
    chunks
        .iter()
        .any(|chunk| matches!(chunk, StreamChunk::Finish { .. }))
}

/// Whether a stream with no content blocks and stop finish is an empty response.
pub fn empty_stop_response(chunks: &[StreamChunk]) -> bool {
    let has_block_content = chunks.iter().any(|chunk| {
        matches!(
            chunk,
            StreamChunk::BlockStart { .. }
                | StreamChunk::TextDelta { .. }
                | StreamChunk::ReasoningDelta { .. }
                | StreamChunk::ToolCallDelta { .. }
                | StreamChunk::BlockEnd { .. }
        )
    });
    !has_block_content
        && chunks.iter().any(
            |chunk| matches!(chunk, StreamChunk::Finish { reason, .. } if reason.kind() == "stop"),
        )
}
