//! SDK stdio startup command, invocation parser, and Cordis provider.

use super::stdin::stdin_eof;
use dsh_boot_cmdline::units::u100a::{self as cmdline, Parse};
use dsh_cordis::{Context, Plugin, js_bridge::JsServiceValue};
use dsh_prelude::{
    anyhow::{Result, bail},
    async_trait,
    serde::{Deserialize, Serialize},
    serde_json::{self, Value},
};
use dsh_vendor_loader::units::u101b::{NativeFactory, Registry};
use std::{
    io::{self, Write},
    sync::Arc,
};

/// Stable Cordis plugin name exported by the TypeScript plugin.
pub const PLUGIN_NAME: &str = "sdk-app-startup";
/// Launcher service required before this app can parse its invocation.
pub const INJECT: [&str; 1] = ["cmdlineArgs"];
/// Service the JSON-RPC server waits for before claiming stdio.
pub const SDK_APP_STARTUP_SERVICE: &str = "sdkAppStartup";
/// Native loader specifier used by the shipped bundle's patch row.
pub const SDK_APP_STARTUP_PLUGIN: &str = "@deepseek-ai/dsh-sdk-app";

const DEFAULT_PROFILE: &str = "sdk";
const DESCRIPTION: &str = "Serve DeepSeek Harness SDK clients over stdio JSON-RPC.";

fn default_profile() -> String {
    DEFAULT_PROFILE.to_owned()
}

/// SDK stdio startup configuration.
///
/// This is the TypeScript interface shape: callers may omit `profile`. Loader
/// validation normalizes an omitted or null value to `sdk` before activation.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub struct Config {
    /// Profile name rendered in help and diagnostics.
    #[serde(default)]
    pub profile: Option<String>,
}

/// Render scalar and array values with the JavaScript string conversion used
/// in Schemastery validation diagnostics.
fn js_display(value: &Value) -> String {
    match value {
        Value::Null => "null".to_owned(),
        Value::Bool(value) => value.to_string(),
        Value::Number(value) => value.to_string(),
        Value::String(value) => value.clone(),
        Value::Array(values) => values
            .iter()
            .map(|value| match value {
                Value::Null => String::new(),
                Value::Array(_) => js_display(value),
                Value::Object(_) => "[object Object]".to_owned(),
                scalar => js_display(scalar),
            })
            .collect::<Vec<_>>()
            .join(","),
        Value::Object(_) => "[object Object]".to_owned(),
    }
}

/// Validate one interpolated loader config value with the exported
/// Schemastery object's observable normalization behavior.
pub fn config_from_json(value: Value) -> Result<Config> {
    let object = match value {
        Value::Null => {
            return Ok(Config {
                profile: Some(default_profile()),
            });
        }
        Value::Object(object) => object,
        other => bail!("expected object but got {}", js_display(&other)),
    };
    let profile = match object.get("profile") {
        None | Some(Value::Null) => default_profile(),
        Some(Value::String(profile)) => profile.clone(),
        Some(other) => bail!("$.profile expected string but got {}", js_display(other)),
    };
    Ok(Config {
        profile: Some(profile),
    })
}

/// Published startup readiness payload.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub struct SdkStartup {
    pub accepted: bool,
}

/// Exact profile-aware command help emitted by Commander for this zero-option program.
pub fn sdk_help(profile: &str) -> String {
    format!(
        "Usage: dsh --profile {profile} [options]\n\n\
{DESCRIPTION}\n\n\
Options:\n\
  -h, --help  show this help\n\n\
Example:\n\
  dsh --profile {profile}     serve one SDK runtime until its client disconnects\n\n"
    )
}

fn utf16(value: &str) -> Vec<u16> {
    value.encode_utf16().collect()
}

/// Commander's optimal-string-alignment edit distance, including UTF-16 lengths.
fn edit_distance(a: &[u16], b: &[u16]) -> usize {
    const MAX_DISTANCE: usize = 3;
    if a.len().abs_diff(b.len()) > MAX_DISTANCE {
        return a.len().max(b.len());
    }

    let mut distances = vec![vec![0_usize; b.len() + 1]; a.len() + 1];
    for (i, row) in distances.iter_mut().enumerate() {
        row[0] = i;
    }
    for (j, cell) in distances[0].iter_mut().enumerate() {
        *cell = j;
    }
    for j in 1..=b.len() {
        for i in 1..=a.len() {
            let cost = if a[i - 1] == b[j - 1] { 0 } else { 1 };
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
    let word = utf16(&flag[2..]);
    let candidate = utf16("help");
    let distance = edit_distance(&word, &candidate);
    let length = word.len().max(candidate.len());
    if length == 0 {
        return "";
    }
    let similarity = (length - distance) as f64 / length as f64;
    if similarity > 0.4 && distance <= 3 {
        "\n(Did you mean --help?)"
    } else {
        ""
    }
}

/// Commander's negative-number exception: a leaf command treats numeric
/// operands as arguments rather than unknown short options.
fn negative_number_argument(argument: &str) -> bool {
    let Some(rest) = argument.strip_prefix('-') else {
        return false;
    };
    let bytes = rest.as_bytes();
    let mut index = 0;
    let integer_digits = bytes
        .iter()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    index += integer_digits;

    let mut fraction_digits = 0;
    if bytes.get(index) == Some(&b'.') {
        index += 1;
        while bytes
            .get(index + fraction_digits)
            .is_some_and(u8::is_ascii_digit)
        {
            fraction_digits += 1;
        }
        if fraction_digits == 0 {
            return false;
        }
        index += fraction_digits;
    } else if integer_digits == 0 {
        return false;
    }

    if bytes.get(index) == Some(&b'e') {
        index += 1;
        if matches!(bytes.get(index), Some(b'+' | b'-')) {
            index += 1;
        }
        let exponent_start = index;
        while bytes.get(index).is_some_and(u8::is_ascii_digit) {
            index += 1;
        }
        if index == exponent_start {
            return false;
        }
    }
    index == bytes.len()
}

fn maybe_option(argument: &str) -> bool {
    argument.len() > 1 && argument.starts_with('-')
}

/// Parse the zero-option SDK invocation with Commander's observable precedence:
/// help first, then the first unknown option, then excess operands.
pub fn parse_sdk_args(args: &[String], profile: &str) -> Parse<()> {
    let mut positional = Vec::new();
    let mut unknown = None;
    let mut options = true;

    for argument in args {
        if options && argument == "--" {
            // Commander pushes the terminator itself into the unknown list when
            // an earlier unknown option switched parsing destinations. Its
            // late help scan therefore still sees help flags after that `--`.
            if unknown.is_none() {
                options = false;
            }
            continue;
        }
        if options {
            if argument == "-h" || argument == "--help" {
                return Parse::Exit {
                    code: 0,
                    stdout: sdk_help(profile),
                    stderr: String::new(),
                };
            }
            if maybe_option(argument) && !negative_number_argument(argument) {
                unknown.get_or_insert(argument);
            } else {
                positional.push(argument);
            }
        } else {
            positional.push(argument);
        }
    }

    if let Some(flag) = unknown {
        return Parse::Exit {
            code: 1,
            stdout: String::new(),
            stderr: format!("error: unknown option '{flag}'{}\n", help_suggestion(flag)),
        };
    }
    if !positional.is_empty() {
        let received = positional.len();
        let details = positional
            .iter()
            .map(|argument| argument.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        return Parse::Exit {
            code: 1,
            stdout: String::new(),
            stderr: format!(
                "error: too many arguments. Expected 0 arguments but got {received}: {details}.\n"
            ),
        };
    }
    Parse::Run(())
}

fn write_process_streams(stdout: &str, stderr: &str) -> Result<()> {
    let mut out = io::stdout().lock();
    out.write_all(stdout.as_bytes())?;
    out.flush()?;
    let mut err = io::stderr().lock();
    err.write_all(stderr.as_bytes())?;
    err.flush()?;
    Ok(())
}

/// Accept an SDK profile invocation, publish readiness, and bind EOF to the
/// launcher's bounded shutdown. This is the native counterpart of the
/// TypeScript plugin's exported synchronous `apply`.
pub fn apply(ctx: &Context, config: Config) -> Result<()> {
    let profile = config.profile.unwrap_or_else(default_profile);
    let program_name = format!("dsh --profile {profile}");
    if ctx.get::<cmdline::CmdlineArgs>("cmdlineArgs").is_none()
        || ctx.get::<cmdline::AppExit>("appExit").is_none()
    {
        bail!(
            "{program_name}: the launcher must provide ctx.cmdlineArgs and ctx.appExit before the tree mounts"
        );
    }
    let accepted = cmdline::parse(
        ctx,
        &program_name,
        |args| Ok(parse_sdk_args(args, &profile)),
        write_process_streams,
    )?;
    if accepted.is_some() {
        if ctx.get::<cmdline::AppExit>("appExit").is_none()
            || ctx.get::<cmdline::AppReady>("appReady").is_none()
        {
            bail!(
                "stdio app: the launcher must provide ctx.appExit and ctx.appReady before the tree mounts"
            );
        }
        cmdline::exit_on_stdin_end(ctx, stdin_eof())?;
        let startup = JsServiceValue(serde_json::to_value(SdkStartup { accepted: true })?);
        ctx.provide(SDK_APP_STARTUP_SERVICE, Arc::new(startup))?;
    }
    Ok(())
}

struct StartupPlugin {
    config: Config,
}

#[async_trait]
impl Plugin for StartupPlugin {
    fn name(&self) -> &'static str {
        PLUGIN_NAME
    }

    async fn apply(&self, ctx: &Context) -> Result<()> {
        apply(ctx, self.config.clone())
    }
}

struct Factory([String; 1]);

impl NativeFactory for Factory {
    fn required_services(&self) -> &[String] {
        &self.0
    }

    fn create(&self, config: Value) -> Result<Arc<dyn Plugin>> {
        Ok(Arc::new(StartupPlugin {
            config: config_from_json(config)?,
        }))
    }
}

/// Provide the shipped native factory while retaining a launcher-installed override.
pub fn register_sdk_app_startup(registry: &mut Registry) {
    registry.register_default(
        SDK_APP_STARTUP_PLUGIN,
        Arc::new(Factory(["cmdlineArgs".into()])),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_boot_cmdline::units::u100a::{AppExit, Launcher};
    use dsh_cordis::js_bridge::EvalScope;
    use dsh_prelude::{serde_json::json, tokio};
    use dsh_vendor_loader::units::u101b::activate_with;

    fn strings(args: &[&str]) -> Vec<String> {
        args.iter().map(|arg| (*arg).to_owned()).collect()
    }

    fn exit(args: &[&str]) -> (u8, String, String) {
        let Parse::Exit {
            code,
            stdout,
            stderr,
        } = parse_sdk_args(&strings(args), DEFAULT_PROFILE)
        else {
            panic!("expected terminal parse");
        };
        (code, stdout, stderr)
    }

    #[test]
    fn help_matches_the_commander_output_byte_for_byte() {
        let (code, stdout, stderr) = exit(&["--help"]);
        assert_eq!(code, 0);
        assert_eq!(stderr, "");
        assert_eq!(
            stdout,
            "Usage: dsh --profile sdk [options]\n\n\
Serve DeepSeek Harness SDK clients over stdio JSON-RPC.\n\n\
Options:\n\
  -h, --help  show this help\n\n\
Example:\n\
  dsh --profile sdk     serve one SDK runtime until its client disconnects\n\n"
        );
        assert!(sdk_help("sdk-minimal").contains("Usage: dsh --profile sdk-minimal"));
    }

    #[test]
    fn zero_arguments_and_a_terminator_accept_the_invocation() {
        assert!(matches!(
            parse_sdk_args(&strings(&[]), DEFAULT_PROFILE),
            Parse::Run(())
        ));
        assert!(matches!(
            parse_sdk_args(&strings(&["--"]), DEFAULT_PROFILE),
            Parse::Run(())
        ));
    }

    #[test]
    fn help_matches_commander_precedence() {
        for args in [
            &["x", "--help"][..],
            &["--bad", "--help"][..],
            &["--help", "--bad"][..],
            &["--bad", "--", "--help"][..],
        ] {
            let (code, stdout, stderr) = exit(args);
            assert_eq!((code, stderr.as_str()), (0, ""));
            assert_eq!(stdout, sdk_help(DEFAULT_PROFILE));
        }
    }

    #[test]
    fn unknown_options_match_commander_errors_and_suggestions() {
        assert_eq!(exit(&["--bad"]).2, "error: unknown option '--bad'\n");
        assert_eq!(
            exit(&["--help=x"]).2,
            "error: unknown option '--help=x'\n(Did you mean --help?)\n"
        );
        assert_eq!(exit(&["--h"]).2, "error: unknown option '--h'\n");
        assert_eq!(
            exit(&["--he"]).2,
            "error: unknown option '--he'\n(Did you mean --help?)\n"
        );
        assert_eq!(exit(&["-hx"]).2, "error: unknown option '-hx'\n");
        assert_eq!(
            exit(&["--helpful"]).2,
            "error: unknown option '--helpful'\n(Did you mean --help?)\n"
        );
        assert_eq!(
            exit(&["---help"]).2,
            "error: unknown option '---help'\n(Did you mean --help?)\n"
        );
        assert_eq!(exit(&["x", "--bad"]).2, "error: unknown option '--bad'\n");
    }

    #[test]
    fn operands_match_commander_excess_argument_errors() {
        assert_eq!(
            exit(&["x"]).2,
            "error: too many arguments. Expected 0 arguments but got 1: x.\n"
        );
        assert_eq!(
            exit(&["x", "y"]).2,
            "error: too many arguments. Expected 0 arguments but got 2: x, y.\n"
        );
        assert_eq!(
            exit(&["--", "--help"]).2,
            "error: too many arguments. Expected 0 arguments but got 1: --help.\n"
        );
        for numeric in ["-1", "-.5", "-1e-2", "-01"] {
            assert!(exit(&[numeric]).2.contains("too many arguments"));
        }
        assert_eq!(exit(&["-1E3"]).2, "error: unknown option '-1E3'\n");
    }

    #[test]
    fn config_validation_defaults_and_rejects_like_schemastery() {
        assert_eq!(
            config_from_json(json!({})).unwrap().profile.as_deref(),
            Some("sdk")
        );
        assert_eq!(
            config_from_json(Value::Null).unwrap().profile.as_deref(),
            Some("sdk")
        );
        assert_eq!(
            config_from_json(json!({"profile": null}))
                .unwrap()
                .profile
                .as_deref(),
            Some("sdk")
        );
        assert_eq!(
            config_from_json(json!({"profile": "sdk-minimal", "extra": 1}))
                .unwrap()
                .profile
                .as_deref(),
            Some("sdk-minimal")
        );
        assert_eq!(
            config_from_json(json!({"profile": 1}))
                .unwrap_err()
                .to_string(),
            "$.profile expected string but got 1"
        );
        assert_eq!(
            config_from_json(json!([])).unwrap_err().to_string(),
            "expected object but got "
        );
    }

    #[tokio::test]
    async fn profile_row_publishes_startup_payload_after_successful_parse() {
        let launcher = Launcher {
            args: Vec::new(),
            exit: Arc::new(AppExit(Arc::new(|_| {
                panic!("valid arguments requested exit")
            }))),
            ready: Some(Arc::new(dsh_boot_cmdline::units::u100a::AppReady::default())),
        };
        let mut registry = Registry::default();
        register_sdk_app_startup(&mut registry);
        let booted = activate_with(
            vec![json!({
                "id": "sdk-app-startup",
                "name": SDK_APP_STARTUP_PLUGIN,
                "config": {"profile": "sdk"}
            })],
            &registry,
            Arc::new(dsh_cordis::js_bridge::DisabledJsBridge::default()),
            EvalScope::default(),
            &["sdk-app-startup".to_owned()],
            &[&launcher],
        )
        .await
        .unwrap();
        let snapshot = booted
            .runtime
            .get::<JsServiceValue>(SDK_APP_STARTUP_SERVICE)
            .unwrap();
        assert_eq!(snapshot.0, json!({"accepted": true}));
        booted.runtime.shutdown().await;
    }
}
