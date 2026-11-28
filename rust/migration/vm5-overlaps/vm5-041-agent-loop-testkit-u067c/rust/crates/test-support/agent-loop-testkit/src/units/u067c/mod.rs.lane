//! Migration unit `u067c`: shared test stubs and fixtures for agent-loop tests.
//!
//! Ported from `packages/test-support/agent-loop-testkit/src/{inbox,model,working-directory-fixture,index}.ts`.
//!
//! The oracle's `mountAgentLoopTestDependencies` and
//! `mountAgentLoopTestHarness` compose the production service plugins
//! (LlmRuntime, SessionStore, SessionProjectionRegistry, SystemPrompt,
//! WorkingDirectory, ToolRuntime, the tool executors, AgentRegistry, and the
//! AgentLoop plugin itself) through `ctx.plugin`. Those services do not yet
//! exist as mountable Rust `Plugin` implementations, so the harness driver
//! cannot be ported inside this unit; the structural stubs and fixtures are
//! complete.

pub mod inbox;
pub mod model;
pub mod working_directory;

pub use inbox::{
    Inbox, InboxStub, InboxTarget, UNSUPPORTED_INBOX_MUTATION_ERROR, UnsupportedInbox,
    create_inbox_stub, unsupported_inbox,
};
pub use model::{Model, UNSUPPORTED_MODEL_ERROR, UnsupportedModel, unsupported_model};
pub use working_directory::{
    WORKING_DIRECTORY_SERVICE_KEY, WorkingDirectoryFixture, provide_working_directory_fixture,
};
