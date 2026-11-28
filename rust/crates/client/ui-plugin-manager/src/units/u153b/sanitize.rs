fn ascii_fold(c: char) -> char {
    match c {
        'ſ' => 's',
        'K' => 'k',
        _ => c.to_ascii_lowercase(),
    }
}

fn alpha(c: char) -> bool {
    ascii_fold(c).is_ascii_lowercase()
}
fn alnum(c: char) -> bool {
    alpha(c) || c.is_ascii_digit()
}
fn name_char(c: char) -> bool {
    alnum(c) || matches!(c, '.' | '_' | '-')
}

/// Keep registry identifiers and simple version ranges, never URLs, credentials or paths.
pub fn sanitize_install_input(spec: &str) -> &str {
    let remaining = if let Some(scoped) = spec.strip_prefix('@') {
        scoped
            .split_once('/')
            .filter(|(scope, _)| !scope.is_empty() && scope.chars().all(name_char))
            .map(|(_, name)| name)
    } else {
        Some(spec)
    };
    if let Some(remaining) = remaining {
        let (name, version) = remaining
            .split_once('@')
            .map_or((remaining, None), |(n, v)| (n, Some(v)));
        if name.chars().next().is_some_and(alnum)
            && name.chars().all(name_char)
            && version.is_none_or(|v| {
                !v.is_empty() && v.chars().all(|c| alnum(c) || ".*^~+<>=| -".contains(c))
            })
        {
            return spec;
        }
    }
    let folded: String = spec.chars().take(10).map(ascii_fold).collect();
    if ["git+", "git:", "git@", "github:", "gitlab:", "bitbucket:"]
        .iter()
        .any(|prefix| folded.starts_with(prefix))
    {
        return "[git]";
    }
    if spec.split_once("://").is_some_and(|(scheme, _)| {
        scheme.chars().next().is_some_and(alpha)
            && scheme.chars().all(|c| alnum(c) || "+.-".contains(c))
    }) {
        return "[url]";
    }
    "[path-or-other]"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retains_only_registry_identifiers_and_ranges() {
        for input in [
            "dsh-example",
            "@scope/plugin",
            "@scope/plugin@1.2.3",
            "plugin@latest",
            "Plugin@>=1.0 || ~2",
            "K-ſ",
        ] {
            assert_eq!(sanitize_install_input(input), input);
        }
        for (input, expected) in [
            (
                "git+https://user:secret@example.invalid/repo.git?token=secret",
                "[git]",
            ),
            ("https://user:secret@example.invalid/archive.tgz", "[url]"),
            ("git@example.invalid:private/repo", "[git]"),
            ("/Users/private-name/plugin", "[path-or-other]"),
            ("C:\\Users\\private-name\\plugin", "[path-or-other]"),
            (
                "plugin@https://user:secret@example.invalid/archive.tgz",
                "[path-or-other]",
            ),
        ] {
            assert_eq!(sanitize_install_input(input), expected);
        }
    }
}
