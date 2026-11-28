//! Shared subprocess harness for keyless Loader example smokes.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Output;

pub const DEFAULT_PROCESS_TIMEOUT_MS: u64 = 30_000;
pub const LOADER_SMOKE_TEST_TIMEOUT_MS: u64 = DEFAULT_PROCESS_TIMEOUT_MS + 15_000;
pub const EXAMPLE_MODE_ENV: &str = "DSH_EXAMPLE_MODE";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExampleMode {
    Src,
    Lib,
}

pub fn resolve_example_mode(raw: Option<&str>) -> Result<ExampleMode, String> {
    match raw {
        None | Some("") | Some("src") => Ok(ExampleMode::Src),
        Some("lib") => Ok(ExampleMode::Lib),
        Some(other) => Err(format!(
            "{EXAMPLE_MODE_ENV} must be 'src' or 'lib', got {other:?}."
        )),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExampleLaunchOptions {
    pub src_bin: PathBuf,
    pub lib_bin: Option<PathBuf>,
    pub config_args: Vec<String>,
    pub mode: Option<ExampleMode>,
    pub tsconfig_path: Option<PathBuf>,
    pub source_import: Option<String>,
    pub env: HashMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExampleLaunch {
    pub command: String,
    pub args: Vec<String>,
    pub env: HashMap<String, String>,
}

fn to_lib_bin(src_bin: &Path) -> Result<PathBuf, String> {
    let text = src_bin.to_string_lossy();
    let marker = if text.contains("\\src\\") {
        "\\src\\"
    } else {
        "/src/"
    };
    let Some(index) = text.rfind(marker) else {
        return Err(format!(
            "resolve_example_launch: expected a /src/ segment in bin path {text:?}."
        ));
    };
    let tail = text[index + marker.len()..]
        .strip_suffix(".ts")
        .unwrap_or(&text[index + marker.len()..])
        .to_string()
        + ".js";
    Ok(PathBuf::from(format!(
        "{}lib{}{}",
        &text[..index],
        std::path::MAIN_SEPARATOR,
        tail
    )))
}

/// Resolve a source (`--import tsx/esm`) or built artifact launch exactly; the
/// executable is always the current Node-compatible process executable supplied by integration.
pub fn resolve_example_launch(
    options: &ExampleLaunchOptions,
    node_command: &str,
) -> Result<ExampleLaunch, String> {
    let mode = options.mode.map_or_else(
        || resolve_example_mode(std::env::var(EXAMPLE_MODE_ENV).ok().as_deref()),
        Ok,
    )?;
    let mut env = options.env.clone();
    let mut args = Vec::new();
    let bin = match mode {
        ExampleMode::Src => {
            args.extend([
                "--import".into(),
                options
                    .source_import
                    .clone()
                    .unwrap_or_else(|| "tsx/esm".into()),
            ]);
            if let Some(tsconfig) = &options.tsconfig_path {
                env.insert(
                    "TSX_TSCONFIG_PATH".into(),
                    tsconfig.to_string_lossy().into_owned(),
                );
            }
            options.src_bin.clone()
        }
        ExampleMode::Lib => options
            .lib_bin
            .clone()
            .unwrap_or(to_lib_bin(&options.src_bin)?),
    };
    args.push(bin.to_string_lossy().into_owned());
    args.extend(options.config_args.iter().cloned());
    Ok(ExampleLaunch {
        command: node_command.to_string(),
        args,
        env,
    })
}

/// Run one resolved launch and return complete output. Callers own timeouts and process teardown.
pub fn run_example_launch(launch: &ExampleLaunch) -> std::io::Result<Output> {
    let mut command = std::process::Command::new(&launch.command);
    command.args(&launch.args).envs(&launch.env);
    command.output()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mode_parsing_fails_loud() {
        assert_eq!(resolve_example_mode(None).unwrap(), ExampleMode::Src);
        assert_eq!(resolve_example_mode(Some("lib")).unwrap(), ExampleMode::Lib);
        assert!(resolve_example_mode(Some("dev")).is_err());
    }
    #[test]
    fn source_launch_includes_import_and_tsconfig() {
        let launch = resolve_example_launch(
            &ExampleLaunchOptions {
                src_bin: "/x/pkg/src/bin.ts".into(),
                lib_bin: None,
                config_args: vec!["cfg".into()],
                mode: Some(ExampleMode::Src),
                tsconfig_path: Some("/x/tsconfig.json".into()),
                source_import: None,
                env: HashMap::new(),
            },
            "node",
        )
        .unwrap();
        assert_eq!(launch.args[..2], ["--import", "tsx/esm"]);
        assert_eq!(launch.env["TSX_TSCONFIG_PATH"], "/x/tsconfig.json");
    }
}
