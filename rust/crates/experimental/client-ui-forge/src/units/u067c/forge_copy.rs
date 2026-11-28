//! Copy parameters naming one change request's code host and its noun.

use crate::units::u044::types::{ChangeRequestNoun, ForgeDescription};

/// The `forge` and `noun` parameters of copy that names the code host.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HostParams {
    pub forge: String,
    pub noun: String,
}

/// Copy facade of one changes view. `translate` is supplied by the locale owner; this type keeps
/// the exact defaulting and parameter-precedence rule platform-neutral.
pub struct ForgeCopy<F>
where
    F: FnMut(&str, &[(&str, &str)]) -> String,
{
    translate: F,
    host: HostParams,
}

impl<F> ForgeCopy<F>
where
    F: FnMut(&str, &[(&str, &str)]) -> String,
{
    pub fn new(translate: F, host: HostParams) -> Self {
        Self { translate, host }
    }

    pub fn host(&self) -> &HostParams {
        &self.host
    }

    /// Translate `key`; caller parameters override `forge` and `noun`, exactly as object spread does.
    pub fn t(&mut self, key: &str, params: &[(&str, &str)]) -> String {
        let mut merged = vec![
            ("forge", self.host.forge.as_str()),
            ("noun", self.host.noun.as_str()),
        ];
        for (name, value) in params {
            if let Some(existing) = merged.iter_mut().find(|(key, _)| key == name) {
                existing.1 = value;
            } else {
                merged.push((name, value));
            }
        }
        (self.translate)(key, &merged)
    }
}

/// Read the host name of a web URL, or the whole input when it names none.
pub fn host_of(url: &str) -> String {
    let bytes = url.as_bytes();
    let mut scheme_end = None;
    for (index, byte) in bytes.iter().enumerate() {
        let valid = if index == 0 {
            byte.is_ascii_alphabetic()
        } else {
            byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'.' | b'-')
        };
        if !valid {
            break;
        }
        if index + 2 < bytes.len() && bytes[index + 1..].starts_with(b"://") {
            scheme_end = Some(index + 1);
            break;
        }
    }
    if let Some(scheme) = scheme_end {
        let rest = &url[scheme + 3..];
        let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        if end > 0 {
            return rest[..end].to_string();
        }
    }
    url.to_string()
}

/// Host copy parameters. `pull_noun`/`merge_noun` must already be localized by the caller.
pub fn host_params(
    url: Option<&str>,
    forge: Option<&ForgeDescription>,
    pull_noun: &str,
    merge_noun: &str,
) -> HostParams {
    HostParams {
        forge: forge.map_or_else(
            || url.map_or_else(String::new, |url| host_of(url)),
            |description| description.label.clone(),
        ),
        noun: if forge.is_some_and(|description| {
            description.change_request_noun == ChangeRequestNoun::MergeRequest
        }) {
            merge_noun
        } else {
            pull_noun
        }
        .to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_of_follows_url_scheme_regex() {
        assert_eq!(host_of("https://git.example/owner/repo"), "git.example");
        assert_eq!(host_of("git+ssh://host.example/x"), "host.example");
        assert_eq!(host_of("not a url"), "not a url");
        assert_eq!(host_of("1http://host/x"), "1http://host/x");
    }

    #[test]
    fn caller_parameters_override_host_defaults() {
        let host = HostParams {
            forge: "GitHub".into(),
            noun: "PR".into(),
        };
        let mut copy = ForgeCopy::new(
            |key, params| {
                assert_eq!(key, "k");
                params
                    .iter()
                    .map(|(k, v)| format!("{k}={v}"))
                    .collect::<Vec<_>>()
                    .join(",")
            },
            host,
        );
        assert_eq!(copy.t("k", &[("noun", "MR")]), "forge=GitHub,noun=MR");
    }
}
