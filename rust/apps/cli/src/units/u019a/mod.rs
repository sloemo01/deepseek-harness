//! Migration unit `u019a`: native `dsh` CLI launcher behavior.
//!
//! This unit owns the externally visible launcher grammar, profile shorthand,
//! boot/dump/plugin dispatch decisions, atomic profile-template replacement,
//! root-config rewriting, User-Agent identity, bounded shutdown, compatibility
//! command parsing, and private startup diagnostics. Process spawning, Cordis
//! mounting, proxy installation, and package-manager execution remain behind
//! their owning integration crates through narrow inputs/outputs.

pub mod args;
pub mod dump_config;
pub mod plugin;
pub mod process_shutdown;
pub mod profile_boot;
pub mod startup_diagnostics;

pub use args::{
    ArgsError, DshInvocation, HELP_EXAMPLES, dsh_help, parse_dsh_args,
};
pub use dump_config::{
    ConfigDumpLayer, collect_config_dump_layers, render_config_dump, schema_diagnostic_line,
    schema_exit_code,
};
pub use plugin::{
    PLUGIN_LOCK_WAIT_MS, PLUGIN_LOOKUP_TIMEOUT_MS, PLUGIN_OUTPUT_BYTES, VersionCommand,
    allow_version_warning, is_git_hosted_plugin_spec, package_result_diagnostics,
    parse_version_command, require_desktop_profile, version_command_success,
};
pub use process_shutdown::{
    BoxedUnitFuture, DisposeFn, ExitFn, PROCESS_SHUTDOWN_TIMEOUT_MS, ProcessShutdown,
    create_process_shutdown, exit_code_for_signal,
};
pub use profile_boot::{
    ComposedProfile, DSH_USER_AGENT_SUFFIX, NativeProfileContext, PROFILE_PATCH_FILENAME,
    PROFILE_ROOT_CONFIG, PROFILE_ROOT_FILENAME, Profile, ProfileLayer, ReplaceProfileError,
    RuntimeResolution, compose_overlay_paths, dump_layer_order, home_patch_path, init_profile,
    initialize_profile_from_default, native_profile_context, resolve_profile_dir,
    rewrite_profile_root, user_agent_profile, user_agent_suffix_assignment,
};
pub use startup_diagnostics::{
    DiagnosticWriteOutcome, StartupDiagnosticContext, StartupFailureOutput,
    render_startup_report, report_startup_failure, save_startup_report,
};

/// Top-level command selected by `bin.ts` after argument parsing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CliCommand {
    Boot,
    DumpConfig,
    DumpConfigSchema,
    Plugin,
    PrintHelp,
    PrintVersion,
}

/// Dispatch table equivalent to `bin.ts`; actual side effects stay in the
/// shell/integration layer.
pub fn command_for_invocation(invocation: &DshInvocation) -> CliCommand {
    match invocation {
        DshInvocation::Profile { .. } => CliCommand::Boot,
        DshInvocation::DumpConfig { .. } => CliCommand::DumpConfig,
        DshInvocation::DumpConfigSchema { .. } => CliCommand::DumpConfigSchema,
        DshInvocation::Plugin { .. } => CliCommand::Plugin,
        DshInvocation::Help(_) => CliCommand::PrintHelp,
        DshInvocation::Version(_) => CliCommand::PrintVersion,
    }
}
