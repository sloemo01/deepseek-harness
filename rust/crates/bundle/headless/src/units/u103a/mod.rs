//! Migration unit `u103a`: the native Rust implementation of the one-shot
//! headless bundle.
//!
//! The unit contains the externally visible command grammar, bounded NDJSON
//! run projection, durable-session adoption checks, reasoning stream behavior,
//! and terminal output/exit policy. Cordis and Agent integrations consume these
//! narrow facades without this leaf unit depending on unfinished peer crates.

pub mod json_stream;
pub mod runner;
pub mod startup;

pub use json_stream::{
    JsonRunProjection, MAX_EVENT_BYTES, MAX_STRING_BYTES, UsageTotals, bound_json_event,
    bound_json_line, bound_json_line_with_event_limit, parse_tool_arguments, summarize_events,
    truncate_utf8,
};
pub use runner::{
    ADOPTABLE_HEADER_FIELDS_ARE_STRUCTURAL, HeadlessConfig, RUNNER_INJECT, RUNNER_PLUGIN_NAME,
    ReasoningRenderer, RunExit, assert_adoptable, current_preset, failure_output, resolve_task,
    terminal_exit, validate_config,
};
pub use startup::{
    APPROVAL_POLICIES, HEADLESS_STARTUP_SERVICE, HeadlessStartupValues, PLUGIN_NAME, StartupError,
    headless_help, json_requested, parse_headless_args,
};

pub const NAME: &str = "@deepseek-ai/dsh-headless";

pub const PATCHES: &[(&str, &str)] = &[(
    "cordis.patch.yml",
    include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../../packages/bundle/headless/cordis.patch.yml"
    )),
)];
