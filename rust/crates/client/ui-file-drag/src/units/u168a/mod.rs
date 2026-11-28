//! File dragging, scoped to one client activation.

mod feedback;
mod transfers;

pub use feedback::{FileDragFailure, FileDragFeedback, failure_copy};
pub use transfers::{
    ByteFile, Cancellation, DragError, DragFileName, DragHandle, DragRequestId, FileDragSource,
    FileTransfers, LocalFileDrag, NativeFileDrag, NativeSource, PreparedFileDrag, SourceContent,
    SourceFiles,
};

/// Original private payload type; native GPUI uses typed `LocalFileDrag` instead.
pub const FILE_DRAG_TOKEN_TYPE: &str = "application/x-dsh-file";

/// Shell overlay registration identity.
pub const FEEDBACK_SLOT: (&str, &str) = ("shell.overlay", "file-drag.feedback");

/// Register the client package without adding Host behavior.
pub fn apply() {}
