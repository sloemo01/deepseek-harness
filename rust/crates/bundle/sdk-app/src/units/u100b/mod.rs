//! Migration unit `u100b`: SDK stdio profile startup.
//!
//! The important external behavior is ordering: `--help` and parse failures
//! publish nothing, while a successful zero-option invocation publishes
//! `sdkAppStartup` before the JSON-RPC server claims stdio.

/// Stable Cordis plugin name.
pub const PLUGIN_NAME: &str = "sdk-app-startup";
/// Launcher service required before invocation parsing.
pub const INJECT: [&str; 1] = ["cmdlineArgs"];
/// Service the JSON-RPC server waits for before claiming stdio.
pub const SDK_APP_STARTUP_SERVICE: &str = "sdkAppStartup";

/// SDK stdio startup configuration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SdkAppConfig {
    /// Profile name rendered in help and diagnostics.
    pub profile: String,
}

impl Default for SdkAppConfig {
    fn default() -> Self {
        Self {
            profile: "sdk".to_owned(),
        }
    }
}

/// Published startup readiness payload.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SdkAppStartup {
    pub accepted: bool,
}

/// Parse outcome for one invocation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SdkInvocation {
    Accepted(SdkAppStartup),
    Help(String),
    Error(String),
}

/// Exact profile-aware command help.
pub fn sdk_help(profile: &str) -> String {
    format!(
        "Usage: dsh --profile {profile} [options]\n\n\
Serve DeepSeek Harness SDK clients over stdio JSON-RPC.\n\n\
Options:\n\
  -h, --help  show this help\n\n\
Example:\n\
  dsh --profile {profile}     serve one SDK runtime until its client disconnects\n"
    )
}

/// Parse the zero-option SDK invocation.
pub fn parse_sdk_invocation(argv: &[String], config: &SdkAppConfig) -> SdkInvocation {
    if argv.is_empty() {
        return SdkInvocation::Accepted(SdkAppStartup { accepted: true });
    }
    if argv.len() == 1 && matches!(argv[0].as_str(), "-h" | "--help") {
        return SdkInvocation::Help(sdk_help(&config.profile));
    }
    let first = &argv[0];
    if first.starts_with('-') {
        SdkInvocation::Error(format!("unknown option '{first}'"))
    } else {
        SdkInvocation::Error(format!(
            "too many arguments. Expected 0 arguments but got '{first}'"
        ))
    }
}

/// Startup payload published only after a successful parse.
pub fn startup_payload_after_successful_parse(
    argv: &[String],
    config: &SdkAppConfig,
) -> Option<SdkAppStartup> {
    match parse_sdk_invocation(argv, config) {
        SdkInvocation::Accepted(startup) => Some(startup),
        SdkInvocation::Help(_) | SdkInvocation::Error(_) => None,
    }
}

/// One-shot stdin EOF lifetime state shared with the launcher's bounded exit.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StdinLifetime {
    shutdown_requested: bool,
}

impl StdinLifetime {
    /// Record EOF and return true only for the first shutdown request.
    pub fn on_eof(&mut self) -> bool {
        if self.shutdown_requested {
            false
        } else {
            self.shutdown_requested = true;
            true
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_name_is_rendered() {
        let help = sdk_help("sdk-minimal");
        assert!(help.contains("dsh --profile sdk-minimal"));
    }

    #[test]
    fn rejected_invocation_publishes_nothing() {
        let config = SdkAppConfig::default();
        assert_eq!(
            startup_payload_after_successful_parse(&["operand".to_owned()], &config),
            None
        );
    }
}

pub const NAME: &str = "@deepseek-ai/dsh-sdk-app";

pub const PATCHES: &[(&str, &str)] = &[(
    "cordis.patch.yml",
    include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../../packages/bundle/sdk-app/cordis.patch.yml"
    )),
)];
