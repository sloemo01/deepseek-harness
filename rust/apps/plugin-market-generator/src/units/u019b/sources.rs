//! Source-list parsing.

use std::collections::HashSet;

use dsh_prelude::anyhow::{Result, anyhow};
use url::Url;

use super::market::validate_placeholder_plugin;

/// One line of the source list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    Npm { line: String, name: String },
    Git { line: String, url: String },
}

impl Source {
    pub fn line(&self) -> &str {
        match self {
            Self::Npm { line, .. } | Self::Git { line, .. } => line,
        }
    }

    fn key(&self) -> String {
        match self {
            Self::Npm { name, .. } => format!("npm:{name}"),
            Self::Git { url, .. } => format!("git:{url}"),
        }
    }
}

fn validation_reason(error: &anyhow::Error) -> String {
    let message = error.to_string();
    message
        .split_once(' ')
        .map(|(_, reason)| reason.to_owned())
        .unwrap_or(message)
}

/// Parse a source list. Blank lines and comments are ignored, repository URLs
/// are canonicalized without trailing slashes or `.git`, and repeats are dropped.
pub fn parse_sources(text: &str) -> Result<Vec<Source>> {
    let mut sources = Vec::new();
    let mut seen = HashSet::new();
    for (index, raw) in text.split('\n').enumerate() {
        let line = raw.trim_end_matches('\r').trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let parsed = if line.contains("://") {
            let url = Url::parse(line)
                .map(|url| url.to_string())
                .unwrap_or_else(|_| line.to_owned());
            let without_slash = url.trim_end_matches('/');
            let url = without_slash
                .strip_suffix(".git")
                .unwrap_or(without_slash)
                .to_owned();
            validate_placeholder_plugin(
                "placeholder",
                serde_json::json!({"type":"git","url":url,"commit":"0000000000000000000000000000000000000000"}),
            )
            .map(|_| Source::Git {
                line: line.to_owned(),
                url,
            })
        } else {
            validate_placeholder_plugin(line, serde_json::json!({"type":"npm"})).map(|_| {
                Source::Npm {
                    line: line.to_owned(),
                    name: line.to_owned(),
                }
            })
        };
        let source = parsed.map_err(|error| {
            anyhow!(
                "line {}: not an npm package name or an https Git repository URL ({}): {}",
                index + 1,
                validation_reason(&error),
                line
            )
        })?;
        if seen.insert(source.key()) {
            sources.push(source);
        }
    }
    Ok(sources)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_unique_sources() {
        let sources = parse_sources(
            "# market\n\n@scope/dsh-a\ndsh-b\nhttps://github.com/o/r.git\nhttps://github.com/o/r/\ndsh-b\n",
        )
        .unwrap();
        assert_eq!(sources.len(), 3);
        assert_eq!(
            sources[2],
            Source::Git {
                line: "https://github.com/o/r.git".into(),
                url: "https://github.com/o/r".into()
            }
        );
    }

    #[test]
    fn rejects_invalid_lines_with_reason() {
        let error = parse_sources("Not A Name").unwrap_err().to_string();
        assert!(error.contains("line 1: not an npm package name"));
        assert!(error.contains("must be a valid npm package name"));
    }

    #[test]
    fn rejects_oracle_invalid_git_urls() {
        for (line, reason) in [
            ("http://github.com/o/r", "must use https:"),
            ("ssh://git@github.com/o/r", "must use https:"),
            ("https://u:p@github.com/o/r", "must not contain credentials"),
            (
                "https://github.com/o/r#main",
                "must not contain a query or fragment",
            ),
            (
                "https://github.com/o/r?ref=main",
                "must not contain a query or fragment",
            ),
            (
                "https://github.com/r",
                "must name a repository with at least two path segments",
            ),
            (
                "https://example.com/o/r/archive.tar.gz",
                "must name a repository, not a tarball",
            ),
            ("https://", "must be an absolute URL"),
        ] {
            let error = parse_sources(line).unwrap_err().to_string();
            assert!(
                error.contains(reason),
                "{line}: {error} did not contain {reason}"
            );
        }
    }
}
