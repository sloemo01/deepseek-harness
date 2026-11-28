//! Launcher argv, including the boundary between profile options and app argv.

mod launch;
pub use launch::*;

use dsh_prelude::anyhow::{Result, anyhow, bail, ensure};
use std::{iter::Peekable, path::PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dump {
    Config,
    DefaultConfig,
    Schema,
}

#[derive(Debug, PartialEq, Eq)]
pub struct ProfileInvocation {
    pub profile: String,
    pub from_default_profile: Option<String>,
    pub patches: Vec<PathBuf>,
    pub args: Vec<String>,
    pub dump: Option<Dump>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Invocation {
    Help,
    PluginHelp,
    Version,
    Profile(ProfileInvocation),
    Plugin { profile: String, args: Vec<String> },
}

fn option(argument: &str) -> (&str, Option<&str>) {
    match argument.split_once('=') {
        Some((flag, value)) => (flag, Some(value)),
        None => (argument, None),
    }
}

fn value(
    args: &mut impl Iterator<Item = String>,
    inline: Option<&str>,
    flag: &str,
    expected: &str,
) -> Result<String> {
    inline
        .map(str::to_owned)
        .or_else(|| args.next())
        .filter(|value| !value.is_empty())
        .ok_or_else(|| anyhow!("{flag} needs {expected}"))
}

fn select(
    profile: &mut Option<String>,
    args: &mut impl Iterator<Item = String>,
    inline: Option<&str>,
) -> Result<()> {
    ensure!(profile.is_none(), "select a profile only once");
    *profile = Some(value(args, inline, "--profile", "a name")?);
    Ok(())
}

fn validate_profile(profile: &str, desktop_allowed: bool) -> Result<()> {
    if !desktop_allowed {
        ensure!(
            !profile.eq_ignore_ascii_case("desktop"),
            "profile \"desktop\" is managed exclusively by the desktop application"
        );
    }
    Ok(())
}

fn plugin(
    args: &mut Peekable<impl Iterator<Item = String>>,
    manage_desktop: bool,
) -> Result<Invocation> {
    let mut profile = None;
    while let Some(argument) = args.peek() {
        let (flag, inline) = option(argument);
        match flag {
            "-h" | "--help" if inline.is_none() => return Ok(Invocation::PluginHelp),
            "--profile" => {
                let argument = args.next().unwrap();
                select(&mut profile, args, option(&argument).1)?;
            }
            "--" => {
                args.next();
                break;
            }
            _ => break,
        }
    }
    let mut profile = profile.ok_or_else(|| anyhow!("--profile <name> is required"))?;
    validate_profile(&profile, manage_desktop)?;
    if profile.eq_ignore_ascii_case("desktop") {
        profile = "desktop".to_owned();
    }
    let args: Vec<_> = args.collect();
    ensure!(
        !args.is_empty(),
        "plugin needs pnpm arguments to forward (e.g. add <package>)"
    );
    Ok(Invocation::Plugin { profile, args })
}

pub fn parse(
    args: impl IntoIterator<Item = String>,
    manage_desktop_profile: bool,
) -> Result<Invocation> {
    let mut args = args.into_iter().peekable();
    let mut profile = match args.peek().map(String::as_str) {
        Some("plugin") => {
            args.next();
            return plugin(&mut args, manage_desktop_profile);
        }
        Some(first) if !first.starts_with('-') => args.next(),
        _ => None,
    };
    let mut patches = Vec::new();
    let mut from_default_profile = None;
    let mut dump = None;
    while let Some(argument) = args.peek() {
        let (flag, inline) = option(argument);
        match flag {
            "--profile" | "--from-default-profile" | "--patch" => {
                let argument = args.next().unwrap();
                let (flag, inline) = option(&argument);
                match flag {
                    "--profile" => select(&mut profile, &mut args, inline)?,
                    "--from-default-profile" => {
                        from_default_profile = Some(value(&mut args, inline, flag, "a name")?)
                    }
                    _ => patches.push(value(&mut args, inline, flag, "a path")?.into()),
                }
            }
            "--dump-config" | "--dump-default-config" | "--dump-config-schema"
                if inline.is_none() =>
            {
                let next_dump = match flag {
                    "--dump-config" => Dump::Config,
                    "--dump-default-config" => Dump::DefaultConfig,
                    _ => Dump::Schema,
                };
                ensure!(
                    dump.is_none() || dump == Some(next_dump),
                    "--dump-config, --dump-default-config, and --dump-config-schema are mutually exclusive"
                );
                dump = Some(next_dump);
                args.next();
            }
            "-V" | "--version" if inline.is_none() => return Ok(Invocation::Version),
            "--" => {
                args.next();
                break;
            }
            _ => break,
        }
    }
    let args: Vec<_> = args.collect();
    let Some(profile) = profile else {
        if args
            .iter()
            .any(|argument| matches!(argument.as_str(), "-h" | "--help"))
        {
            return Ok(Invocation::Help);
        }
        bail!("--profile <name> is required");
    };
    ensure!(!profile.is_empty(), "--profile needs a name");
    validate_profile(&profile, false)?;
    if dump.is_some() && !args.is_empty() {
        let args = args
            .iter()
            .map(|argument| format!("{argument:?}"))
            .collect::<Vec<_>>();
        bail!("config dumps take no app arguments, got {}", args.join(" "));
    }
    ensure!(
        dump != Some(Dump::DefaultConfig) || patches.is_empty(),
        "--dump-default-config prints the bundle layers and takes no --patch"
    );
    Ok(Invocation::Profile(ProfileInvocation {
        profile,
        from_default_profile,
        patches,
        args,
        dump,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    #[test]
    fn app_and_package_manager_keep_the_remaining_argv() {
        let input = args(&[
            "web",
            "--patch=x.yml",
            "--host",
            "127.0.0.1",
            "--patch",
            "inner",
            "--help",
        ]);
        let Invocation::Profile(invocation) = parse(input, false).unwrap() else {
            panic!("expected profile")
        };
        assert_eq!(invocation.profile, "web");
        assert_eq!(invocation.patches, vec![PathBuf::from("x.yml")]);
        assert_eq!(
            invocation.args,
            args(&["--host", "127.0.0.1", "--patch", "inner", "--help"])
        );
        let input = args(&["plugin", "--profile", "Desktop", "add", "--help"]);
        assert!(parse(input.clone(), false).is_err());
        assert_eq!(
            parse(input, true).unwrap(),
            Invocation::Plugin {
                profile: "desktop".into(),
                args: args(&["add", "--help"])
            }
        );
    }

    #[test]
    fn dumps_reject_app_options_and_default_overlays() {
        assert!(parse(args(&["web", "--dump-config", "--help"]), false).is_err());
        assert!(
            parse(
                args(&["web", "--dump-default-config", "--patch", "x.yml"]),
                false
            )
            .is_err()
        );
        assert!(
            parse(
                args(&["web", "--dump-config-schema", "--dump-config"]),
                false
            )
            .is_err()
        );
        assert_eq!(parse(args(&["--help"]), false).unwrap(), Invocation::Help);
    }
}

pub mod args;
pub mod dump_config;
pub mod plugin;
pub mod process_shutdown;
pub mod profile_boot;
pub mod startup_diagnostics;

pub use args::{ArgsError, DshInvocation, HELP_EXAMPLES, dsh_help, parse_dsh_args};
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
    DiagnosticWriteOutcome, StartupDiagnosticContext, StartupFailureOutput, render_startup_report,
    report_startup_failure, save_startup_report,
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
