//! Migration unit `u056a`: Git execution/inspection and filter lenses.

pub mod cancel;
pub mod git;
pub mod lenses;

pub use cancel::Cancellation;
pub use git::{
    DirectExecutionWorld, GitConfig, GitError, GitExecutionRequest, GitExecutionWorld, GitOutput,
    Inspection, NativeGit, SandboxExecutionPolicy, SandboxMode, canonical_process_path,
    current_branch, first_line, git_in, has_branch, head_commit, inspect_checkout, run_git,
};
pub use lenses::{
    ForgeLensBehavior, LensCache, LensDisposer, LensError, LensFiles, LensFollow, LensInput,
    LensLimits, LensProgressReporter, LensRegistrationHandle, LensRegistry, LensSide, LensSubject,
    lens_frames, run_lens,
};
