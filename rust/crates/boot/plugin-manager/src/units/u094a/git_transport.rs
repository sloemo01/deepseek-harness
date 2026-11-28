//! Git transport selection for installations of self-hosted repositories.

use super::install_spec::ParsedInstallSpec;
use url::Url;

fn known_hosted_git(spec: &str) -> bool {
    let Ok(url) = Url::parse(&spec.replacen("git+", "", 1)) else {
        return false;
    };
    matches!(
        url.host_str().map(|h| h.to_ascii_lowercase()).as_deref(),
        Some(
            "github.com"
                | "gist.github.com"
                | "gitlab.com"
                | "bitbucket.org"
                | "sourceforge.net"
                | "git.sr.ht"
        )
    )
}

/// The SSH form of an HTTP(S) Git spec on a host pnpm has no transport fallback for.
pub fn ssh_git_spec(spec: &ParsedInstallSpec) -> Option<String> {
    let ParsedInstallSpec::Git { spec: raw, .. } = spec else {
        return None;
    };
    if !raw.to_ascii_lowercase().starts_with("http")
        && !raw.to_ascii_lowercase().starts_with("git+http")
    {
        return None;
    }
    if known_hosted_git(raw) {
        return None;
    }
    let stripped = raw.replacen("git+", "", 1);
    let url = Url::parse(&stripped).ok()?;
    if !url.username().is_empty() || url.password().is_some() || url.query().is_some() {
        return None;
    }
    let hash = raw.find('#').map(|index| &raw[index..]).unwrap_or("");
    Some(format!(
        "git+ssh://git@{}{}{}",
        url.host_str()?,
        url.path(),
        hash
    ))
}

/// Choose the transport with injectable read-only probes. The HTTPS form is
/// probed first; SSH replaces it only when HTTPS cannot read and SSH can.
pub async fn choose_git_transport_with<F, Fut>(spec: &ParsedInstallSpec, mut readable: F) -> String
where
    F: FnMut(String) -> Fut,
    Fut: std::future::Future<Output = bool>,
{
    let Some(ssh) = ssh_git_spec(spec) else {
        return spec.spec().to_owned();
    };
    let strip = |value: &str| {
        value
            .replacen("git+", "", 1)
            .split('#')
            .next()
            .unwrap_or("")
            .to_owned()
    };
    if readable(strip(spec.spec())).await {
        return spec.spec().to_owned();
    }
    if readable(strip(&ssh)).await {
        ssh
    } else {
        spec.spec().to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u094a::install_spec::parse_install_spec;

    #[test]
    fn ssh_form_is_only_for_unknown_uncredentialed_hosts() {
        let parsed = parse_install_spec("https://git.example.com/org/repo.git#abc").unwrap();
        assert_eq!(
            ssh_git_spec(&parsed).as_deref(),
            Some("git+ssh://git@git.example.com/org/repo.git#abc")
        );
        let github = parse_install_spec("https://github.com/org/repo.git#abc").unwrap();
        assert_eq!(ssh_git_spec(&github), None);
        let credentialed = parse_install_spec("https://user@git.example.com/org/repo.git").unwrap();
        assert_eq!(ssh_git_spec(&credentialed), None);
    }
}
