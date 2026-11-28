//! Migration unit `u007c`: the human-command registry of
//! `packages/interaction/commands` — parse, validation, scoped registration,
//! lifecycle-logged execution, and attachment admission.

mod brand;
mod builtin;
mod runtime;
mod types;

pub use brand::{CommandDefinitionId, CommandId};
pub use builtin::{BuiltinCommandName, builtin_command_name, builtin_token_alias, resolve_command};
pub use runtime::{
    AbortController, AbortSignal, AttachmentError, AttachmentErrorCode, CommandAgent,
    CommandAttachmentStore, CommandDefinition, CommandDefinitionError, CommandExecuteError,
    CommandFileReceiptResolver, CommandHandler, CommandInvocation, CommandLogError,
    CommandRegistration, CommandRuntime, CommandSessionLog, FileReceiptResolverRegistration,
    SaveImageAttachment, ScopeKey, admit_encoded_images, normalize_result, parse_command,
};
pub use runtime::{ChangeListenerRegistration, MAX_SAFE_INTEGER};
pub use types::{
    CommandAttachmentBlock, CommandDescriptor, CommandDoneEvent, CommandDoneKind, CommandExecution,
    CommandInputDescriptor, CommandResult, CommandRunEvent, CommandSource, CommandSubmitAttachment,
    EncodedImageAttachment, FileAttachmentRef, ImageAttachmentRef, ImageMediaType,
    OriginalDimensions, ParsedCommand, SessionSeq,
};

#[cfg(test)]
mod tests;
