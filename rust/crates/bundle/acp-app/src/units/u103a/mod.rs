//! Migration unit `u103a`: ACP stdio profile startup.
//!
//! The TypeScript package is intentionally small but its ordering contract is
//! important: command-line help must not claim stdio, while a successful parse
//! publishes `acpAppStartup` before the ACP bridge waits on it. This native
//! unit keeps that state machine explicit for the Cordis integration layer.

/// Stable Cordis plugin name.
pub const PLUGIN_NAME: &str = "acp-app-startup";
/// Launcher service required before this app parses its invocation.
pub const INJECT: [&str; 1] = ["cmdlineArgs"];
/// Service the ACP bridge row waits for before claiming stdio.
pub const ACP_APP_STARTUP_SERVICE: &str = "acpAppStartup";

/// Published startup readiness payload.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AcpAppStartup {
    pub accepted: bool,
}

/// Result of parsing the zero-option ACP invocation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AcpInvocation {
    /// Run the ACP server until the client disconnects.
    Accepted(AcpAppStartup),
    /// Help output; no startup service is published and no transport starts.
    Help(String),
    /// Usage failure; no startup service is published.
    Error(String),
}

/// Exact command description/help copy.
pub fn acp_help() -> String {
    "Usage: dsh --profile acp [options]\n\n\
Serve automation clients over Agent Client Protocol stdio.\n\n\
Options:\n\
  -h, --help  show this help\n\n\
Example:\n\
  dsh --profile acp     serve ACP until the client disconnects\n"
        .to_owned()
}

/// Parse `dsh --profile acp`'s deliberately zero-option grammar.
pub fn parse_acp_invocation(argv: &[String]) -> AcpInvocation {
    if argv.is_empty() {
        return AcpInvocation::Accepted(AcpAppStartup { accepted: true });
    }
    if argv.len() == 1 && matches!(argv[0].as_str(), "-h" | "--help") {
        return AcpInvocation::Help(acp_help());
    }
    let first = &argv[0];
    if first.starts_with('-') {
        AcpInvocation::Error(format!("unknown option '{first}'"))
    } else {
        AcpInvocation::Error(format!(
            "too many arguments. Expected 0 arguments but got '{first}'"
        ))
    }
}

/// Stdin lifetime state. EOF requests the launcher's bounded shutdown exactly
/// once; data or a not-yet-observed EOF never starts shutdown by itself.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StdinLifetime {
    shutdown_requested: bool,
}

impl StdinLifetime {
    pub fn on_eof(&mut self) -> bool {
        if self.shutdown_requested {
            false
        } else {
            self.shutdown_requested = true;
            true
        }
    }

    pub fn shutdown_requested(&self) -> bool {
        self.shutdown_requested
    }
}

/// Apply-order facade for integration: parse first, then publish readiness,
/// then bind stdin EOF. Returning the payload makes the order testable without
/// a mocked Cordis context type in this leaf unit.
pub fn startup_payload_after_successful_parse(argv: &[String]) -> Option<AcpAppStartup> {
    match parse_acp_invocation(argv) {
        AcpInvocation::Accepted(startup) => Some(startup),
        AcpInvocation::Help(_) | AcpInvocation::Error(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn help_publishes_no_transport() {
        assert!(matches!(
            parse_acp_invocation(&["--help".to_owned()]),
            AcpInvocation::Help(_)
        ));
        assert_eq!(
            startup_payload_after_successful_parse(&["--help".to_owned()]),
            None
        );
    }

    #[test]
    fn eof_shutdown_is_once() {
        let mut lifetime = StdinLifetime::default();
        assert!(lifetime.on_eof());
        assert!(!lifetime.on_eof());
    }
}

pub const NAME: &str = "@deepseek-ai/dsh-acp-app";

pub const PATCHES: &[(&str, &str)] = &[(
    "cordis.patch.yml",
    include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../../packages/bundle/acp-app/cordis.patch.yml"
    )),
)];
