//! Host and change-request noun interpolation shared by one changes view.

use crate::units::u044::types::ForgeDescription;

pub struct HostParams {
    pub forge: String,
    pub noun: String,
}

/// Host name of a web URL, or the whole input when it has no scheme.
pub fn host_of(url: &str) -> String {
    if let Some(pos) = url.find("://") {
        if pos > 0
            && url[..pos]
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic())
        {
            let rest = &url[pos + 3..];
            let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
            if end > 0 {
                return rest[..end].to_string();
            }
        }
    }
    url.to_string()
}

/// Parameters of copy naming a provider; fallback is the URL host and pull-request noun key.
pub fn host_params(
    url: Option<&str>,
    forge: Option<&ForgeDescription>,
    pull_noun: &str,
    merge_noun: &str,
) -> HostParams {
    let label = forge
        .map(|f| f.label.clone())
        .unwrap_or_else(|| url.map(host_of).unwrap_or_default());
    let noun = if forge.is_some_and(|f| {
        matches!(
            f.change_request_noun,
            crate::units::u044::types::ChangeRequestNoun::MergeRequest
        )
    }) {
        merge_noun
    } else {
        pull_noun
    }
    .to_string();
    HostParams { forge: label, noun }
}
