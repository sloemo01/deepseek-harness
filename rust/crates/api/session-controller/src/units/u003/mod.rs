//! Migration unit `u003` for `packages/api/session-controller`.
//!
//! This unit owns the wire vocabulary plus the client Session object layer,
//! list manager, reference allocator facade, and host endpoint facade ported
//! from the TypeScript oracle files named in the migration manifest.

pub mod assistant_stream;
pub mod events;
pub mod host;
pub mod locale;
pub mod manager;
pub mod projections;
pub mod remote;
pub mod service;
pub mod session;
pub mod wire;

pub use events::{
    AssistantLiveChunkEvent, MutableSessionEventSource, SessionEventChange, SessionEventLikeEntry,
    SessionEventWindow,
};
pub use host::{
    HostFileManager, HostSessionController, HostSessionPorts, NativeDesktopPort, PromptSource,
    PromptSourceKind, RemoteAccessPort, SessionCommandPort, SessionFilesystemPort,
    SessionHistoryPort, SessionListPort, SessionMigrationPort, SessionModelPort, SessionStatePort,
    StreamEndpointIntegration, WorkspaceDesktopValue, canonical_client_time_zone,
    filter_control_frames, has_prompt_content,
};
pub use locale::{SessionControllerLocale, get as session_controller_locale};
pub use manager::{
    ListPullState, ProjectionLoadState, SessionListEntry, SessionListPhase, SessionListSnapshot,
    SessionManager, SessionProjectionSnapshot, SessionTarget,
};
pub use projections::ProjectionValueStore;
pub use remote::{
    CancelToken, CommandsNamespace, SessionEventStream, SessionEventStreamFactory,
    SessionJournalChange, SessionNamespace, SessionRemotes, SubagentsNamespace,
};
pub use service::{
    AgentContext, ClientSessionSummary, ClientSessions, SessionBinding, SessionCreateError,
    SessionForkError, SessionListState, SessionReference, SessionRetainInfo,
};
pub use session::{
    BeginSubmissionInput, HistoryLoadStatus, OpenState, PendingSubmission,
    PendingSubmissionAttachment, PendingSubmissionPlacement, PendingSubmissionRetirement,
    PromptError, PromptOperation, Session, SessionOptions, SessionSnapshot, SubmissionHandle,
};
pub use wire::*;
