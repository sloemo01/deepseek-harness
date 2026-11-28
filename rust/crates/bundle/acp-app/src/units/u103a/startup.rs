//! ACP profile startup: zero-option command-line acceptance and stdio lifetime.

use dsh_boot_cmdline::units::u100a::{self as cmdline, Parse};
use dsh_cordis::{Context, Plugin, js_bridge::JsServiceValue};
use dsh_prelude::{
    anyhow::Result,
    async_trait,
    serde_json::{Value, json},
    tokio::sync::watch,
};
use dsh_vendor_loader::units::u101b::{NativeFactory, Registry};
use std::{
    future::Future,
    io::{self, Write},
    sync::Arc,
};

/// Stable Cordis plugin name exported by the TypeScript module.
pub const PLUGIN_NAME: &str = "acp-app-startup";
/// Launcher service required before this app parses its invocation.
pub const INJECT: [&str; 1] = ["cmdlineArgs"];
/// Service the ACP bridge row waits for before claiming stdio.
pub const ACP_APP_STARTUP_SERVICE: &str = "acpAppStartup";
/// Native EOF notification used by the stdin-owning ACP transport.
pub const ACP_STDIN_EOF_SERVICE: &str = "acpAppStdinEof";
/// Loader row name used by the shipped ACP profile patch.
pub const ACP_STARTUP_PLUGIN: &str = "@deepseek-ai/dsh-acp-app";

/// Exact help written by the commander definition in the TypeScript module.
pub const ACP_HELP: &str = "Usage: dsh --profile acp [options]\n\nServe automation clients over Agent Client Protocol stdio.\n\nOptions:\n  -h, --help  show this help\n\nExample:\n  dsh --profile acp     serve ACP until the client disconnects\n\n";

/// Result of parsing the ACP profile's zero-option invocation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AcpInvocation {
    /// Run the application and publish startup readiness.
    Accepted,
    /// Help output; startup readiness is not published and stdin is not bound.
    Help(String),
    /// Usage failure; startup readiness is not published and stdin is not bound.
    Error(String),
}

fn negative_number_arg(argument: &str) -> bool {
    let Some(rest) = argument.strip_prefix('-') else {
        return false;
    };
    // Commander's regular expression accepts only a lowercase exponent marker.
    let (mantissa, exponent) = match rest.split_once('e') {
        Some((mantissa, exponent)) => (mantissa, Some(exponent)),
        None => (rest, None),
    };
    let mantissa_valid = if mantissa.bytes().all(|byte| byte.is_ascii_digit()) {
        !mantissa.is_empty()
    } else if let Some((before, after)) = mantissa.split_once('.') {
        before.bytes().all(|byte| byte.is_ascii_digit())
            && !after.is_empty()
            && after.bytes().all(|byte| byte.is_ascii_digit())
    } else {
        false
    };
    let exponent_valid = exponent.is_none_or(|exponent| {
        let digits = exponent
            .strip_prefix('+')
            .or_else(|| exponent.strip_prefix('-'))
            .unwrap_or(exponent);
        !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
    });
    mantissa_valid && exponent_valid
}

fn utf16_units(value: &str) -> Vec<u16> {
    value.encode_utf16().collect()
}

/// Optimal string alignment distance, matching commander's suggestion helper.
fn edit_distance(a: &[u16], b: &[u16]) -> usize {
    const MAX_DISTANCE: usize = 3;
    if a.len().abs_diff(b.len()) > MAX_DISTANCE {
        return a.len().max(b.len());
    }
    let mut distances = vec![vec![0; b.len() + 1]; a.len() + 1];
    for (i, row) in distances.iter_mut().enumerate() {
        row[0] = i;
    }
    for (j, distance) in distances[0].iter_mut().enumerate() {
        *distance = j;
    }
    for j in 1..=b.len() {
        for i in 1..=a.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            distances[i][j] = (distances[i - 1][j] + 1)
                .min(distances[i][j - 1] + 1)
                .min(distances[i - 1][j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                distances[i][j] = distances[i][j].min(distances[i - 2][j - 2] + 1);
            }
        }
    }
    distances[a.len()][b.len()]
}

fn help_suggestion(flag: &str) -> &'static str {
    if !flag.starts_with("--") {
        return "";
    }
    let word = utf16_units(&flag[2..]);
    let candidate = utf16_units("help");
    if candidate.len() <= 1 {
        return "";
    }
    let distance = edit_distance(&word, &candidate);
    let length = word.len().max(candidate.len());
    let similarity = (length - distance) as f64 / length as f64;
    if similarity > 0.4 {
        "\n(Did you mean --help?)"
    } else {
        ""
    }
}

fn unknown_option_error(flag: &str) -> String {
    format!("error: unknown option '{flag}'{}\n", help_suggestion(flag))
}

fn excess_arguments_error(arguments: &[&str]) -> String {
    format!(
        "error: too many arguments. Expected 0 arguments but got {}: {}.\n",
        arguments.len(),
        arguments.join(", ")
    )
}

fn maybe_option(argument: &str) -> bool {
    argument.len() > 1 && argument.starts_with('-')
}

/// Parse the invocation with commander v15's zero-option grammar behavior.
///
/// Commander checks the help flags in its unknown-option list before reporting
/// the first unknown option, so exact `-h` or `--help` wins over surrounding
/// usage errors. A literal `--` protects following tokens only while parsing is
/// still collecting operands. Negative numbers are operands in this command
/// because it has no numeric short options.
pub fn parse_acp_invocation(argv: &[String]) -> AcpInvocation {
    let mut operands: Vec<&str> = Vec::new();
    let mut unknown: Vec<&str> = Vec::new();
    let mut unknown_mode = false;
    let mut index = 0;
    while index < argv.len() {
        let argument = argv[index].as_str();
        index += 1;
        if argument == "--" {
            if unknown_mode {
                unknown.push(argument);
                unknown.extend(argv[index..].iter().map(String::as_str));
            } else {
                operands.extend(argv[index..].iter().map(String::as_str));
            }
            break;
        }
        if !unknown_mode && maybe_option(argument) && !negative_number_arg(argument) {
            unknown_mode = true;
        }
        if unknown_mode {
            unknown.push(argument);
        } else {
            operands.push(argument);
        }
    }

    if unknown.iter().any(|arg| matches!(*arg, "-h" | "--help")) {
        return AcpInvocation::Help(ACP_HELP.to_owned());
    }
    if let Some(flag) = unknown.first() {
        return AcpInvocation::Error(unknown_option_error(flag));
    }
    if !operands.is_empty() {
        return AcpInvocation::Error(excess_arguments_error(&operands));
    }
    AcpInvocation::Accepted
}

fn cmdline_parse(argv: &[String]) -> Parse<()> {
    match parse_acp_invocation(argv) {
        AcpInvocation::Accepted => Parse::Run(()),
        AcpInvocation::Help(stdout) => Parse::Exit {
            code: 0,
            stdout,
            stderr: String::new(),
        },
        AcpInvocation::Error(stderr) => Parse::Exit {
            code: 1,
            stdout: String::new(),
            stderr,
        },
    }
}

/// Stdin EOF notification owned by the ACP transport.
///
/// Node's stdin object multiplexes EOF observation without consuming bytes.
/// Rust stdin has no equivalent shared notification, so the native transport
/// that owns stdin reports terminal EOF through this value. The startup plugin
/// publishes it only after a successful parse, alongside `acpAppStartup`.
#[derive(Clone)]
pub struct AcpStdinEof {
    sender: watch::Sender<bool>,
}

impl Default for AcpStdinEof {
    fn default() -> Self {
        Self {
            sender: watch::Sender::new(false),
        }
    }
}

impl AcpStdinEof {
    /// Report terminal stdin EOF. Repeated reports are idempotent.
    pub fn notify_eof(&self) {
        self.sender.send_replace(true);
    }

    /// Whether terminal EOF has been reported.
    pub fn eof_reported(&self) -> bool {
        *self.sender.borrow()
    }

    /// Wait until terminal EOF is reported.
    pub fn wait_for_eof(&self) -> impl Future<Output = ()> + Send + 'static {
        let mut receiver = self.sender.subscribe();
        async move {
            let _ = receiver.wait_for(|eof| *eof).await;
        }
    }
}

struct StartupPlugin;

#[async_trait]
impl Plugin for StartupPlugin {
    fn name(&self) -> &'static str {
        PLUGIN_NAME
    }

    async fn apply(&self, ctx: &Context) -> Result<()> {
        let accepted = cmdline::parse(
            ctx,
            "dsh --profile acp",
            |args| Ok(cmdline_parse(args)),
            |stdout, stderr| {
                io::stdout().lock().write_all(stdout.as_bytes())?;
                io::stderr().lock().write_all(stderr.as_bytes())?;
                Ok(())
            },
        )?;
        if accepted.is_some() {
            let stdin_eof = AcpStdinEof::default();
            ctx.provide(ACP_STDIN_EOF_SERVICE, Arc::new(stdin_eof.clone()))?;
            cmdline::exit_on_stdin_end(ctx, stdin_eof.wait_for_eof())?;
            ctx.provide(
                ACP_APP_STARTUP_SERVICE,
                Arc::new(JsServiceValue(json!({ "accepted": true }))),
            )?;
        }
        Ok(())
    }
}

struct Factory([String; 1]);

impl NativeFactory for Factory {
    fn required_services(&self) -> &[String] {
        &self.0
    }

    fn create(&self, _: Value) -> Result<Arc<dyn Plugin>> {
        Ok(Arc::new(StartupPlugin))
    }
}

/// Install the shipped native factory without replacing a launcher override.
pub fn register_acp_startup(registry: &mut Registry) {
    registry.register_default(
        ACP_STARTUP_PLUGIN,
        Arc::new(Factory(["cmdlineArgs".into()])),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use cmdline::{AppExit, AppReady, Launcher};
    use dsh_cordis::js_bridge::{DisabledJsBridge, EvalScope};
    use dsh_prelude::tokio::{self, time::timeout};
    use dsh_vendor_loader::units::u101b::activate_with;
    use std::time::Duration;

    fn args(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    #[test]
    fn parse_help_matches_commander_output_byte_for_byte() {
        assert_eq!(
            parse_acp_invocation(&args(&["--help"])),
            AcpInvocation::Help(ACP_HELP.to_owned())
        );
        assert!(ACP_HELP.ends_with("disconnects\n\n"));
    }

    #[test]
    fn help_wins_over_errors_until_literal_double_dash() {
        for argv in [
            vec!["--bogus", "--help"],
            vec!["operand", "-h"],
            vec!["--bogus", "--", "--help"],
        ] {
            assert!(matches!(
                parse_acp_invocation(&args(&argv)),
                AcpInvocation::Help(_)
            ));
        }
        assert_eq!(
            parse_acp_invocation(&args(&["--", "--help"])),
            AcpInvocation::Error(
                "error: too many arguments. Expected 0 arguments but got 1: --help.\n".into()
            )
        );
    }

    #[test]
    fn usage_errors_match_commander_copy() {
        assert_eq!(
            parse_acp_invocation(&args(&["--bogus"])),
            AcpInvocation::Error("error: unknown option '--bogus'\n".into())
        );
        assert_eq!(
            parse_acp_invocation(&args(&["--help=x"])),
            AcpInvocation::Error(
                "error: unknown option '--help=x'\n(Did you mean --help?)\n".into()
            )
        );
        assert_eq!(
            parse_acp_invocation(&args(&["foo", "bar"])),
            AcpInvocation::Error(
                "error: too many arguments. Expected 0 arguments but got 2: foo, bar.\n".into()
            )
        );
    }

    #[test]
    fn commander_negative_numbers_are_operands() {
        assert_eq!(
            parse_acp_invocation(&args(&["-1.5e+2"])),
            AcpInvocation::Error(
                "error: too many arguments. Expected 0 arguments but got 1: -1.5e+2.\n".into()
            )
        );
        assert_eq!(
            parse_acp_invocation(&args(&["-1E2"])),
            AcpInvocation::Error("error: unknown option '-1E2'\n".into())
        );
    }

    #[tokio::test]
    async fn successful_row_publishes_readiness_and_eof_exits_after_ready() {
        let (exits, mut exit_events) = watch::channel(None);
        let ready = Arc::new(AppReady::default());
        let launcher = Launcher {
            args: Vec::new(),
            exit: Arc::new(AppExit(Arc::new(move |code| {
                exits.send_replace(Some(code));
            }))),
            ready: Some(ready.clone()),
        };
        let mut registry = Registry::default();
        register_acp_startup(&mut registry);
        let booted = activate_with(
            vec![json!({ "id": "acp-app-startup", "name": ACP_STARTUP_PLUGIN })],
            &registry,
            Arc::new(DisabledJsBridge::default()),
            EvalScope::default(),
            &["acp-app-startup".to_owned()],
            &[&launcher],
        )
        .await
        .unwrap();

        let startup = booted
            .runtime
            .get::<JsServiceValue>(ACP_APP_STARTUP_SERVICE)
            .unwrap();
        assert_eq!(startup.0, json!({ "accepted": true }));
        let stdin_eof = booted
            .runtime
            .get::<AcpStdinEof>(ACP_STDIN_EOF_SERVICE)
            .unwrap();
        stdin_eof.notify_eof();
        assert!(stdin_eof.eof_reported());
        assert_eq!(*exit_events.borrow(), None);

        ready.settle(true);
        assert_eq!(
            *timeout(
                Duration::from_secs(5),
                exit_events.wait_for(Option::is_some)
            )
            .await
            .unwrap()
            .unwrap(),
            Some(0)
        );
        booted.runtime.shutdown().await;
    }
}
