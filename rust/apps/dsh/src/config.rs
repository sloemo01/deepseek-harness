use std::path::PathBuf;

pub const USAGE: &str = "Usage: dsh [--profile] <name> [--patch <file>] [app-args...]\n       dsh desktop-host [<runtime-dir> <project-dir>]";

#[derive(Debug)]
pub enum Command {
    Help,
    Serve {
        profile: String,
        args: Vec<String>,
        overlays: Vec<PathBuf>,
    },
    /// Host child of the native desktop shell. Packaged launches pass the
    /// immutable runtime directory and the mutable project profile directory.
    DesktopHost {
        runtime_dir: Option<PathBuf>,
        project_dir: Option<PathBuf>,
    },
}

/// Parse only launcher-owned flags. The first token the launcher does not own
/// starts the booted application's arguments, which are forwarded verbatim.
/// Oracle: `apps/cli/src/args.ts`.
pub fn parse(args: impl IntoIterator<Item = String>) -> anyhow::Result<Command> {
    let args: Vec<String> = args.into_iter().collect();
    if args.first().map(String::as_str) == Some("desktop-host") {
        let positional = &args[1..];
        anyhow::ensure!(
            positional.len() == 0 || positional.len() == 2,
            "desktop-host takes either no arguments or <runtime-dir> <project-dir>"
        );
        return Ok(Command::DesktopHost {
            runtime_dir: positional.first().map(PathBuf::from),
            project_dir: positional.get(1).map(PathBuf::from),
        });
    }

    let mut profile = None;
    let mut overlays = Vec::new();
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--profile" if profile.is_none() => {
                index += 1;
                let name = args
                    .get(index)
                    .ok_or_else(|| anyhow::anyhow!("--profile needs a name"))?;
                anyhow::ensure!(!name.is_empty(), "--profile needs a name");
                profile = Some(name.clone());
            }
            "--patch" => {
                index += 1;
                let path = args
                    .get(index)
                    .ok_or_else(|| anyhow::anyhow!("--patch needs a path"))?;
                anyhow::ensure!(!path.is_empty(), "--patch needs a path");
                overlays.push(PathBuf::from(path));
            }
            "-h" | "--help" if profile.is_none() && args.len() == 1 => {
                return Ok(Command::Help);
            }
            token if profile.is_none() && !token.starts_with('-') => {
                profile = Some(token.to_owned());
            }
            _ => break,
        }
        index += 1;
    }
    let profile =
        profile.ok_or_else(|| anyhow::anyhow!("--profile <name> is required\n{USAGE}"))?;
    anyhow::ensure!(
        !profile.eq_ignore_ascii_case("desktop"),
        "profile \"desktop\" is managed exclusively by the native desktop application"
    );
    anyhow::ensure!(
        profile == "web",
        "profile {profile:?} is not supported by the Rust Host yet"
    );
    Ok(Command::Serve {
        profile,
        args: args[index..].to_vec(),
        overlays,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(input: &[&str]) -> anyhow::Result<Command> {
        parse(input.iter().map(|part| (*part).to_owned()))
    }

    #[test]
    fn web_invocation_forwards_inner_arguments_verbatim() {
        let Command::Serve {
            profile,
            args: inner_args,
            overlays,
        } = args(&[
            "--patch",
            "one.yml",
            "web",
            "--host",
            "::1",
            "--port",
            "0",
            "--patch",
            "inner.yml",
        ])
        .unwrap()
        else {
            panic!("expected web profile")
        };
        assert_eq!(profile, "web");
        assert_eq!(overlays, vec![PathBuf::from("one.yml")]);
        assert_eq!(
            inner_args,
            ["--host", "::1", "--port", "0", "--patch", "inner.yml"]
        );
        let Command::Serve { args: inner, .. } = args(&["--profile", "web", "--help"]).unwrap()
        else {
            panic!("expected web profile")
        };
        assert_eq!(inner, ["--help"]);
    }

    #[test]
    fn invalid_invocations_do_not_produce_boot_options() {
        for input in [
            &["--profile"][..],
            &["--patch"],
            &["--profile", "headless"],
            &["desktop"],
            &[],
        ] {
            assert!(args(input).is_err(), "{input:?}");
        }
        assert!(matches!(args(&["--help"]).unwrap(), Command::Help));
        assert!(matches!(
            args(&["desktop-host"]).unwrap(),
            Command::DesktopHost {
                runtime_dir: None,
                project_dir: None
            }
        ));
        assert!(matches!(
            args(&["desktop-host", "/runtime", "/project"]).unwrap(),
            Command::DesktopHost {
                runtime_dir: Some(_),
                project_dir: Some(_)
            }
        ));
        assert!(args(&["desktop-host", "/runtime"]).is_err());
    }
}
