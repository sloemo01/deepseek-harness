//! Byte-stream helpers used at the upload intake and transport boundaries.

use std::pin::Pin;

use bytes::Bytes;
use futures::{Stream, stream};

use crate::units::u167a::error::ByteStreamError;

/// Ordered upload bytes.  Producers own their backing state and are `Send` so
/// intake can cross Tokio task boundaries without buffering the complete body.
pub type ByteStream = Pin<Box<dyn Stream<Item = Result<Bytes, ByteStreamError>> + Send>>;

pub fn empty_byte_stream() -> ByteStream {
    Box::pin(stream::empty())
}

pub fn byte_stream_from_bytes(bytes: Bytes) -> ByteStream {
    Box::pin(stream::once(async move { Ok(bytes) }))
}

pub fn byte_stream_from_chunks(chunks: Vec<Bytes>) -> ByteStream {
    Box::pin(stream::iter(chunks.into_iter().map(Ok)))
}

pub fn failing_byte_stream(error: impl std::fmt::Display) -> ByteStream {
    let error = ByteStreamError::new(error);
    Box::pin(stream::once(async move { Err(error) }))
}
