use dsh_host::HostOptions;
use std::{net::IpAddr, path::PathBuf};

pub const USAGE: &str = "Usage: dsh [--profile] web [--host <ip>] [--port <port>] [--no-open]\n       dsh desktop-host [<runtime-dir> <project-dir>]";

#[derive(Debug)]
pub enum Command {
    Help,
    Serve(HostOptions),
    /// Host child of the native desktop shell. Packaged launches pass the
    /// immutable runtime directory and the mutable project profile directory.
    DesktopHost {
        runtime_dir: Option<PathBuf>,
        project_dir: Option<PathBuf>,
    },
}

/// Resolve the Rust Host's supported listener options before acquiring resources.
/// Defaults and wildcard behavior follow `packages/bundle/web-app/src/startup.ts`
/// and its bundle patch. No browser is launched by this binary.
pub fn parse(args: impl IntoIterator<Item = String>) -> anyhow::Result<Command> {
    let mut options = HostOptions::default();
    let mut args = args.into_iter().peekable();
    if args.peek().map(String::as_str) == Some("desktop-host") {
        args.next();
        let positional: Vec<String> = args.collect();
        anyhow::ensure!(
            positional.len() == 0 || positional.len() == 2,
            "desktop-host takes either no arguments or <runtime-dir> <project-dir>"
        );
        let mut positional = positional.into_iter();
        return Ok(Command::DesktopHost {
            runtime_dir: positional.next().map(PathBuf::from),
            project_dir: positional.next().map(PathBuf::from),
        });
    }
    let mut profile = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => return Ok(Command::Help),
            "web" if profile.is_none() => profile = Some(arg),
            "--profile" if profile.is_none() => {
                profile = Some(
                    args.next()
                        .ok_or_else(|| anyhow::anyhow!("--profile needs a name"))?,
                );
            }
            "--host" => {
                let value = args
                    .next()
                    .ok_or_else(|| anyhow::anyhow!("--host needs an IP address"))?;
                let ip = value.parse::<IpAddr>().map_err(|_| {
                    anyhow::anyhow!("--host needs a concrete IPv4 or IPv6 address, got {value:?}")
                })?;
                let wildcard = ip.is_unspecified()
                    || matches!(ip, IpAddr::V6(ip) if ip.to_ipv4_mapped().is_some_and(|mapped| mapped.is_unspecified()));
                anyhow::ensure!(
                    !wildcard,
                    "--host {value} is an unspecified (wildcard) address"
                );
                options.bind.set_ip(ip);
            }
            "--port" => {
                let value = args
                    .next()
                    .ok_or_else(|| anyhow::anyhow!("--port needs a number"))?;
                anyhow::ensure!(
                    !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit()),
                    "--port must be a number, got {value:?}"
                );
                let port = value.parse::<u16>().map_err(|_| {
                    anyhow::anyhow!("--port must be between 0 and 65535, got {value:?}")
                })?;
                options.bind.set_port(port);
            }
            "--no-open" => {}
            _ => anyhow::bail!("unknown argument {arg:?}\n{USAGE}"),
        }
    }
    match profile.as_deref() {
        Some("web") => Ok(Command::Serve(options)),
        Some(name) => anyhow::bail!("profile {name:?} is not supported by the Rust Host"),
        None => anyhow::bail!("--profile <name> is required\n{USAGE}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(input: &[&str]) -> anyhow::Result<Command> {
        parse(input.iter().map(|part| (*part).to_owned()))
    }

    #[test]
    fn web_listener_defaults_and_explicit_ephemeral_port() {
        let Command::Serve(defaults) = args(&["web"]).unwrap() else {
            panic!("expected web profile")
        };
        assert_eq!(defaults.bind.to_string(), "127.0.0.1:3080");
        let Command::Serve(options) =
            args(&["--profile", "web", "--host", "::1", "--port", "0"]).unwrap()
        else {
            panic!("expected web profile")
        };
        assert_eq!(options.bind.to_string(), "[::1]:0");
    }

    #[test]
    fn invalid_invocations_do_not_produce_boot_options() {
        for input in [
            &["web", "--port"][..],
            &["web", "--port", "65536"],
            &["web", "--host", "0.0.0.0"],
            &["web", "--host", "::ffff:0.0.0.0"],
            &["--profile", "headless"],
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
        assert!(args(&["desktop-host", "--port", "1"]).is_err());
    }
}
