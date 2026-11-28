//! `dsh` launcher command-line grammar.
//!
//! Launcher flags come first. The first token the launcher does not own starts
//! the booted app's immutable argument tail, so app `-h` belongs to the app.

/// Resolved invocation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DshInvocation {
    Profile {
        profile: String,
        from_default_profile: Option<String>,
        patches: Vec<String>,
        args: Vec<String>,
    },
    DumpConfig {
        profile: String,
        from_default_profile: Option<String>,
        default_only: bool,
        patches: Vec<String>,
    },
    DumpConfigSchema {
        profile: String,
        from_default_profile: Option<String>,
        patches: Vec<String>,
    },
    Plugin {
        profile: String,
        args: Vec<String>,
    },
    Version(String),
    Help(String),
}

/// Launcher parse failure. `exit_code` is zero only for help/version output.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArgsError {
    pub message: String,
    pub exit_code: i32,
}

impl ArgsError {
    fn usage(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            exit_code: 1,
        }
    }
}

impl std::fmt::Display for ArgsError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}
impl std::error::Error for ArgsError {}

/// Launcher help examples copied byte-for-byte from the TypeScript CLI.
pub const HELP_EXAMPLES: &str = "Examples:\n  dsh web                                   boot the web profile (same as: dsh --profile web)\n  dsh rescue --from-default-profile web\n                                            recreate rescue from the shipped web template, then boot it\n  dsh headless \"run the tests\"              answer one task, print the result, and exit\n  dsh tui --patch ./extra.yml               boot a custom profile with one extra overlay\n  dsh tui --resume <session>                arguments after the launcher flags reach the app\n  dsh web --help                            the web app's own flags and help\n  dsh plugin --profile tui add <package>    install a plugin into the tui profile\n";

/// Complete launcher help.
pub fn dsh_help(version: &str) -> String {
    format!(
        "Usage: dsh [--profile] <name> [options] [app-args...]\n       dsh plugin --profile <name> <pnpm-args...>\n\ndsh: boot a DeepSeek Harness profile — an ordered stack of plugin-bundle patch layers under your own overrides.\n\nOptions:\n  -V, --version                    output the version number\n  --profile <name>                 the profile under $DSH_HOME/profiles to boot\n  --from-default-profile <name>    replace a custom profile with a fresh copy of a shipped profile template\n  --patch <path>                   extra patch-list overlay applied after the profile layer (repeatable)\n  --dump-config                    print the composed profile tree and exit\n  --dump-config-schema             print JSON Schema for profile entries and patches without mounting\n  --dump-default-config            print the profile tree without its user layer or --patch overlays and exit\n\n{HELP_EXAMPLES}\nVersion: {version}\n"
    )
}

fn reject_desktop_profile(profile: &str, manage_desktop_profile: bool) -> Result<(), ArgsError> {
    if !manage_desktop_profile && profile.eq_ignore_ascii_case("desktop") {
        Err(ArgsError::usage(
            "profile \"desktop\" is managed exclusively by the Electron application",
        ))
    } else {
        Ok(())
    }
}

fn take_value(argv: &[String], index: &mut usize, spelling: &str) -> Result<String, ArgsError> {
    *index += 1;
    if *index >= argv.len() {
        return Err(ArgsError::usage(format!(
            "option '{spelling}' argument missing"
        )));
    }
    Ok(argv[*index].clone())
}

fn json_array_arguments(args: &[String]) -> String {
    args.iter()
        .map(|argument| {
            dsh_prelude::serde_json::to_string(argument)
                .unwrap_or_else(|_| format!("\"{argument}\""))
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn resolve_boot(
    profile: String,
    patches: Vec<String>,
    from_default_profile: Option<String>,
    dump_config: bool,
    dump_default_config: bool,
    dump_config_schema: bool,
    args: Vec<String>,
    manage_desktop_profile: bool,
) -> Result<DshInvocation, ArgsError> {
    if profile.is_empty() {
        return Err(ArgsError::usage("--profile needs a name"));
    }
    reject_desktop_profile(&profile, manage_desktop_profile)?;
    if patches.iter().any(String::is_empty) {
        return Err(ArgsError::usage("--patch needs a path"));
    }
    if from_default_profile.as_deref() == Some("") {
        return Err(ArgsError::usage("--from-default-profile needs a name"));
    }
    let dumps = usize::from(dump_config)
        + usize::from(dump_default_config)
        + usize::from(dump_config_schema);
    if dumps == 0 {
        return Ok(DshInvocation::Profile {
            profile,
            from_default_profile,
            patches,
            args,
        });
    }
    if dumps > 1 {
        return Err(ArgsError::usage(
            "--dump-config, --dump-default-config, and --dump-config-schema are mutually exclusive",
        ));
    }
    if !args.is_empty() {
        return Err(ArgsError::usage(format!(
            "config dumps take no app arguments, got {}",
            json_array_arguments(&args)
        )));
    }
    if dump_config_schema {
        return Ok(DshInvocation::DumpConfigSchema {
            profile,
            from_default_profile,
            patches,
        });
    }
    if dump_default_config && !patches.is_empty() {
        return Err(ArgsError::usage(
            "--dump-default-config prints the bundle layers and takes no --patch",
        ));
    }
    Ok(DshInvocation::DumpConfig {
        profile,
        from_default_profile,
        default_only: dump_default_config,
        patches,
    })
}

fn parse_plugin(argv: &[String], manage_desktop_profile: bool) -> Result<DshInvocation, ArgsError> {
    let mut profile: Option<String> = None;
    let mut forwarded: Vec<String> = Vec::new();
    let mut index = 1;
    while index < argv.len() {
        match argv[index].as_str() {
            "-h" | "--help" if forwarded.is_empty() => {
                return Ok(DshInvocation::Help(
                    "Usage: dsh plugin --profile <name> <pnpm-args...>\n\nmanage a profile's plugins by forwarding the remaining arguments to pnpm in the profile directory\n".to_owned(),
                ));
            }
            "--profile" if forwarded.is_empty() => {
                if profile.is_some() {
                    return Err(ArgsError::usage("select a profile only once"));
                }
                profile = Some(take_value(argv, &mut index, "--profile <name>")?);
            }
            _ => {
                forwarded.extend_from_slice(&argv[index..]);
                break;
            }
        }
        index += 1;
    }
    let Some(profile) = profile else {
        return Err(ArgsError::usage("--profile <name> is required"));
    };
    if profile.is_empty() {
        return Err(ArgsError::usage("--profile needs a name"));
    }
    reject_desktop_profile(&profile, manage_desktop_profile)?;
    if forwarded.is_empty() {
        return Err(ArgsError::usage(
            "plugin needs pnpm arguments to forward (e.g. add <package>)",
        ));
    }
    Ok(DshInvocation::Plugin {
        profile: if profile.eq_ignore_ascii_case("desktop") {
            "desktop".to_owned()
        } else {
            profile
        },
        args: forwarded,
    })
}

/// Parse arguments after the executable name.
pub fn parse_dsh_args(
    argv: &[String],
    version: &str,
    manage_desktop_profile: bool,
) -> Result<DshInvocation, ArgsError> {
    if argv.is_empty() {
        return Err(ArgsError::usage("--profile <name> is required"));
    }
    if argv.len() == 1 && matches!(argv[0].as_str(), "-V" | "--version") {
        return Ok(DshInvocation::Version(version.to_owned()));
    }
    if argv.len() == 1 && matches!(argv[0].as_str(), "-h" | "--help") {
        return Ok(DshInvocation::Help(dsh_help(version)));
    }
    if argv[0] == "plugin" {
        return parse_plugin(argv, manage_desktop_profile);
    }

    let mut profile: Option<String> = None;
    let mut patches = Vec::new();
    let mut from_default_profile = None;
    let mut dump_config = false;
    let mut dump_default_config = false;
    let mut dump_config_schema = false;
    let mut inner = Vec::new();
    let mut index = 0;

    // Profile shorthand expansion: `dsh web ...` is exactly `--profile web`.
    if !argv[index].starts_with('-') {
        profile = Some(argv[index].clone());
        index += 1;
    }

    while index < argv.len() {
        match argv[index].as_str() {
            "--profile" => {
                if profile.is_some() {
                    return Err(ArgsError::usage("select a profile only once"));
                }
                profile = Some(take_value(argv, &mut index, "--profile <name>")?);
            }
            "--from-default-profile" => {
                from_default_profile = Some(take_value(
                    argv,
                    &mut index,
                    "--from-default-profile <name>",
                )?);
            }
            "--patch" => patches.push(take_value(argv, &mut index, "--patch <path>")?),
            "--dump-config" => dump_config = true,
            "--dump-config-schema" => dump_config_schema = true,
            "--dump-default-config" => dump_default_config = true,
            "-V" | "--version" => return Ok(DshInvocation::Version(version.to_owned())),
            _ => {
                inner.extend_from_slice(&argv[index..]);
                break;
            }
        }
        index += 1;
    }

    let Some(profile) = profile else {
        if inner
            .iter()
            .any(|argument| argument == "-h" || argument == "--help")
        {
            return Ok(DshInvocation::Help(dsh_help(version)));
        }
        return Err(ArgsError::usage("--profile <name> is required"));
    };
    resolve_boot(
        profile,
        patches,
        from_default_profile,
        dump_config,
        dump_default_config,
        dump_config_schema,
        inner,
        manage_desktop_profile,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    #[test]
    fn shorthand_boots_profile_and_passes_app_args() {
        let parsed = parse_dsh_args(&strings(&["web", "--help"]), "1", false).unwrap();
        assert_eq!(
            parsed,
            DshInvocation::Profile {
                profile: "web".into(),
                from_default_profile: None,
                patches: vec![],
                args: vec!["--help".into()],
            }
        );
    }

    #[test]
    fn patch_is_repeatable_not_variadic() {
        let parsed = parse_dsh_args(
            &strings(&[
                "--profile",
                "tui",
                "--patch",
                "a.yml",
                "--patch",
                "b.yml",
                "run",
            ]),
            "1",
            false,
        )
        .unwrap();
        match parsed {
            DshInvocation::Profile { patches, args, .. } => {
                assert_eq!(patches, ["a.yml", "b.yml"]);
                assert_eq!(args, ["run"]);
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn dump_modes_are_exclusive() {
        let error = parse_dsh_args(
            &strings(&["web", "--dump-config", "--dump-config-schema"]),
            "1",
            false,
        )
        .unwrap_err();
        assert!(error.message.contains("mutually exclusive"));
    }

    #[test]
    fn desktop_is_reserved() {
        assert!(parse_dsh_args(&strings(&["desktop"]), "1", false).is_err());
        assert!(parse_dsh_args(&strings(&["desktop"]), "1", true).is_ok());
    }
}
