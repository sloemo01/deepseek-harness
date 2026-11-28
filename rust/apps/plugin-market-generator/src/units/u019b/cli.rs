//! Command-line interface compatible with the TypeScript reference generator.

use std::{
    fs,
    io::Write as _,
    path::{Path, PathBuf},
};

use dsh_prelude::anyhow::{Result, anyhow};
use url::Url;

use super::{
    fetchers::PUBLIC_NPM_REGISTRY,
    files::write_if_changed,
    generate::{GenerateOptions, generate},
    market::MAX_INLINE_ICON_BYTES,
    metadata::generated_icon,
    sources::parse_sources,
};

/// Parsed command-line options.
#[derive(Clone, Debug)]
pub struct Options {
    pub input: String,
    pub output: String,
    pub title: String,
    pub description: Option<String>,
    pub cache: Option<String>,
    pub registry: String,
    pub inline_icon_bytes: usize,
    pub concurrency: usize,
    pub timeout_ms: u64,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            input: String::new(),
            output: String::new(),
            title: String::new(),
            description: None,
            cache: None,
            registry: PUBLIC_NPM_REGISTRY.into(),
            inline_icon_bytes: 16384,
            concurrency: 4,
            timeout_ms: 60000,
        }
    }
}

fn positive_integer(value: &str, max: Option<usize>) -> std::result::Result<usize, String> {
    let parsed = value.trim().parse::<f64>().unwrap_or(f64::NAN);
    let valid = parsed.fract() == 0.0
        && parsed >= 1.0
        && parsed.is_finite()
        && max.is_none_or(|max| parsed <= max as f64);
    if valid {
        Ok(parsed as usize)
    } else {
        Err(format!(
            "must be a positive integer{}",
            max.map_or_else(String::new, |max| format!(" up to {max}"))
        ))
    }
}

fn help_text() -> String {
    format!(
        "Usage: plugin-market-generator [options]\n\
\n\
Write a plugin market index from a list of npm packages and Git repositories.\n\
\n\
Options:\n\
  --input <file>          source list: one npm package name or https Git URL per line; lines starting with # are comments\n\
  --output <file>         index file to write; large icons go to icons/ beside it, and stale generated icons there are removed\n\
  --title <text>          market title\n\
  --description <text>    market description\n\
  --cache <dir>           cache directory (default: .plugin-market-cache beside the input list)\n\
  --registry <url>        npm registry (default: \"{PUBLIC_NPM_REGISTRY}\")\n\
  --inline-icon-bytes <n> largest icon embedded as a data URL, at most {MAX_INLINE_ICON_BYTES} (default: 16384)\n\
  --concurrency <n>       sources read at once (default: 4)\n\
  --timeout-ms <n>        deadline for one request or git command (default: 60000)\n\
  -h, --help              show this help\n\
\n\
Exit status: 0 when every source was read, 1 when some source fell back to its cached result or was omitted,\n\
2 for invalid arguments or input.\n"
    )
}

#[derive(Debug)]
enum ParseOutcome {
    Run(Options),
    Help,
}

fn parse_arguments(argv: &[String]) -> std::result::Result<ParseOutcome, (String, bool)> {
    let mut options = Options::default();
    let mut input = None;
    let mut output = None;
    let mut title = None;
    let mut index = 0usize;
    while index < argv.len() {
        let raw = &argv[index];
        if raw == "-h" || raw == "--help" {
            return Ok(ParseOutcome::Help);
        }
        let (argument, inline_value) = raw
            .strip_prefix("--")
            .and_then(|rest| rest.split_once('='))
            .map(|(name, value)| (format!("--{name}"), Some(value.to_owned())))
            .unwrap_or_else(|| (raw.clone(), None));
        let takes_value = matches!(
            argument.as_str(),
            "--input"
                | "--output"
                | "--title"
                | "--description"
                | "--cache"
                | "--registry"
                | "--inline-icon-bytes"
                | "--concurrency"
                | "--timeout-ms"
        );
        if !takes_value {
            if argument.starts_with('-') {
                return Err((format!("unknown option '{argument}'"), true));
            }
            return Err((
                "too many arguments. Expected 0 arguments but got 1.".to_owned(),
                true,
            ));
        }
        let value = if let Some(value) = inline_value {
            index += 1;
            value
        } else {
            if index + 1 >= argv.len() {
                return Err((
                    format!("option '{argument} <value>' argument missing"),
                    true,
                ));
            }
            let value = argv[index + 1].clone();
            index += 2;
            value
        };
        match argument.as_str() {
            "--input" => input = Some(value),
            "--output" => output = Some(value),
            "--title" => title = Some(value),
            "--description" => options.description = Some(value),
            "--cache" => options.cache = Some(value),
            "--registry" => options.registry = value,
            "--inline-icon-bytes" => {
                options.inline_icon_bytes = positive_integer(&value, Some(MAX_INLINE_ICON_BYTES)).map_err(|reason| {
                    (format!("option '--inline-icon-bytes <n>' argument '{value}' is invalid. {reason}"), true)
                })?;
            }
            "--concurrency" => {
                options.concurrency = positive_integer(&value, None).map_err(|reason| {
                    (
                        format!(
                            "option '--concurrency <n>' argument '{value}' is invalid. {reason}"
                        ),
                        true,
                    )
                })?;
            }
            "--timeout-ms" => {
                options.timeout_ms =
                    u64::try_from(positive_integer(&value, None).map_err(|reason| {
                        (
                            format!(
                                "option '--timeout-ms <n>' argument '{value}' is invalid. {reason}"
                            ),
                            true,
                        )
                    })?)
                    .unwrap_or(u64::MAX);
            }
            _ => unreachable!(),
        }
    }
    for (option, missing) in [
        ("--input <file>", input.is_none()),
        ("--output <file>", output.is_none()),
        ("--title <text>", title.is_none()),
    ] {
        if missing {
            return Err((format!("required option '{option}' not specified"), true));
        }
    }
    options.input = input.unwrap_or_default();
    options.output = output.unwrap_or_default();
    options.title = title.unwrap_or_default();
    Ok(ParseOutcome::Run(options))
}

fn normalize_lexical(path: PathBuf) -> PathBuf {
    use std::path::Component;
    let absolute = path.is_absolute();
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::RootDir => normalized.push(Path::new("/")),
            Component::CurDir => {}
            Component::ParentDir => {
                if !normalized.pop() && !absolute {
                    normalized.push("..");
                }
            }
            Component::Normal(part) => normalized.push(part),
            Component::Prefix(prefix) => normalized.push(prefix.as_os_str()),
        }
    }
    normalized
}

fn resolve(base: &Path, path: &str) -> PathBuf {
    let path = PathBuf::from(path);
    normalize_lexical(if path.is_absolute() {
        path
    } else {
        base.join(path)
    })
}

async fn run(options: Options) -> Result<u8> {
    // `pnpm --filter … start` runs in the package directory; paths are relative
    // to where the user ran pnpm, exposed as INIT_CWD.
    let base = std::env::var_os("INIT_CWD")
        .map(PathBuf::from)
        .unwrap_or(std::env::current_dir()?);
    let input = resolve(&base, &options.input);
    let output = resolve(&base, &options.output);
    let registry_url = Url::parse(&options.registry).map_err(|_| anyhow!("Invalid URL"))?;
    let registry = if registry_url.as_str().ends_with('/') {
        registry_url.to_string()
    } else {
        format!("{}/", registry_url)
    };
    let github_token = std::env::var("GITHUB_TOKEN")
        .ok()
        .map(|token| token.trim().to_owned())
        .filter(|token| !token.is_empty());
    let input_text = fs::read_to_string(&input).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            anyhow!(
                "ENOENT: no such file or directory, open '{}'",
                input.display()
            )
        } else {
            anyhow!(error)
        }
    })?;
    let cache_dir = options
        .cache
        .as_ref()
        .map(|cache| resolve(&base, cache))
        .unwrap_or_else(|| {
            input
                .parent()
                .unwrap_or_else(|| Path::new("."))
                .join(".plugin-market-cache")
        });
    let warnings = std::sync::Arc::new(|message: String| {
        eprintln!("warning: {message}");
    });
    let result = generate(GenerateOptions {
        sources: parse_sources(&input_text)?,
        cache_dir,
        registry: registry.clone(),
        record_registry: registry != PUBLIC_NPM_REGISTRY,
        github_token,
        title: options.title,
        description: options.description,
        inline_icon_bytes: options.inline_icon_bytes,
        limits: super::fetchers::FetchLimits {
            timeout_ms: options.timeout_ms,
            max_tarball_bytes: 64 * 1024 * 1024,
        },
        concurrency: options.concurrency,
        warn: warnings,
        git_transports: None,
    })
    .await?;
    let output_dir = output.parent().unwrap_or_else(|| Path::new("."));
    for (path, cached) in &result.icons {
        write_if_changed(output_dir.join(path), fs::read(cached)?)?;
    }
    let icon_dir = output_dir.join("icons");
    if icon_dir.is_dir() {
        for entry in fs::read_dir(&icon_dir)? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().to_string();
            if generated_icon(&name)
                && !result.icons.contains_key(&format!("icons/{name}"))
                && entry.file_type().is_ok_and(|kind| kind.is_file())
            {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
    let changed = write_if_changed(
        &output,
        format!("{}\n", serde_json::to_string_pretty(&result.index)?),
    )?;
    let plugins = result
        .index
        .get("plugins")
        .and_then(serde_json::Value::as_array)
        .map_or(0, Vec::len);
    println!(
        "{} {}: {} plugin(s), {} failed source(s)",
        if changed { "wrote" } else { "unchanged" },
        output.display(),
        plugins,
        result.failures.len()
    );
    Ok(if result.failures.is_empty() { 0 } else { 1 })
}

/// Process-entry behavior of `bin.ts`: forward the process arguments and
/// return the status an embedding executable should use as its exit code.
pub async fn bin_main() -> u8 {
    main(&std::env::args().skip(1).collect::<Vec<_>>()).await
}

/// Run the generator. `argv` contains command-line arguments after the program name.
pub async fn main(argv: &[String]) -> u8 {
    let options = match parse_arguments(argv) {
        Ok(ParseOutcome::Help) => {
            print!("{}", help_text());
            let _ = std::io::stdout().flush();
            return 0;
        }
        Ok(ParseOutcome::Run(options)) => options,
        Err((message, _)) => {
            eprintln!("error: {message}");
            eprintln!("(run with --help for usage)");
            return 2;
        }
    };
    match run(options).await {
        Ok(status) => status,
        Err(error) => {
            eprintln!("{error}");
            2
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integer_validation() {
        assert_eq!(positive_integer("1", None), Ok(1));
        assert!(positive_integer("0", None).is_err());
        assert!(positive_integer("1.5", None).is_err());
        assert_eq!(positive_integer("32768", Some(32768)), Ok(32768));
        assert!(positive_integer("32769", Some(32768)).is_err());
    }

    #[test]
    fn required_options() {
        let error = parse_arguments(&["--input".into(), "x".into()]).unwrap_err();
        assert_eq!(error.0, "required option '--output <file>' not specified");
    }

    #[test]
    fn help_mentions_contract() {
        assert!(help_text().contains("at most 32768"));
        assert!(help_text().contains("Exit status: 0 when every source was read"));
    }
}
