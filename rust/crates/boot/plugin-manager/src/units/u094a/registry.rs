//! Registry selection and failure attribution.

use super::install_spec::ParsedInstallSpec;
use super::types::PluginInstallFailureKind;
use regex::Regex;
use url::Url;

pub const OFFICIAL_NPM_REGISTRY: &str = "https://registry.npmjs.org/";
pub const NPMMIRROR_REGISTRY: &str = "https://registry.npmmirror.com/";
/// `None` is the registry pnpm's own configuration names.
pub type Registry = Option<String>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginRegistries {
    pub registry: Registry,
    pub fallback_registries: Vec<String>,
    pub resolved: Option<String>,
}

pub fn normalize_registry(url: &str) -> Result<String, String> {
    let mut parsed =
        Url::parse(url).map_err(|_| format!("a registry must be an http(s) URL: {url}"))?;
    if parsed.scheme() != "http" && parsed.scheme() != "https" {
        return Err(format!("a registry must be an http(s) URL: {url}"));
    }
    if !parsed.path().ends_with('/') {
        let path = format!("{}/", parsed.path());
        parsed.set_path(&path);
    }
    Ok(parsed.to_string())
}

/// The registries one operation asks, first to last; never empty.
pub fn registry_plan(
    requested: Option<&Registry>,
    configured: &PluginRegistries,
) -> Result<Vec<Registry>, String> {
    let own = configured
        .resolved
        .as_deref()
        .map(normalize_registry)
        .transpose()?;
    let fallbacks: Vec<String> = configured
        .fallback_registries
        .iter()
        .map(|registry| normalize_registry(registry))
        .collect::<Result<_, _>>()?;
    let own_is_public = own
        .as_deref()
        .is_some_and(|own| own == OFFICIAL_NPM_REGISTRY || fallbacks.iter().any(|f| f == own));
    let key_of = |registry: &Registry| -> Result<Option<String>, String> {
        match registry {
            None => Ok(own.clone()),
            Some(url) => normalize_registry(url).map(Some),
        }
    };
    let mut known = Vec::new();
    let mut keys = Vec::new();
    let candidates: Vec<Registry> = std::iter::once(configured.registry.clone())
        .chain(configured.fallback_registries.iter().cloned().map(Some))
        .collect();
    for registry in &candidates {
        if registry.is_none() && !own_is_public {
            continue;
        }
        let key = key_of(registry)?;
        if keys.contains(&key) {
            continue;
        }
        known.push(
            registry
                .clone()
                .map(|url| normalize_registry(&url))
                .transpose()?,
        );
        keys.push(key);
    }
    let first: Registry = requested
        .cloned()
        .flatten()
        .or_else(|| configured.registry.clone());
    let first_key = key_of(&first)?;
    let normalized_first = first
        .clone()
        .map(|url| normalize_registry(&url))
        .transpose()?;
    if (first.is_none() || first_key == own) && !own_is_public {
        return Ok(vec![normalized_first]);
    }
    if !keys.contains(&first_key) {
        return Ok(vec![normalized_first]);
    }
    let mut plan = vec![normalized_first];
    for (index, registry) in known.into_iter().enumerate() {
        if keys[index] != first_key {
            plan.push(registry);
        }
    }
    Ok(plan)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegistryFailureAttribution {
    Registry,
    SpecHost,
    Other,
}

fn next_registry_kind(kind: PluginInstallFailureKind) -> bool {
    matches!(
        kind,
        PluginInstallFailureKind::Network
            | PluginInstallFailureKind::Timeout
            | PluginInstallFailureKind::NotFound
            | PluginInstallFailureKind::NoMatchingVersion
    )
}

/// What a failed attempt could not reach or get an answer from.
pub fn attribute_failure(
    kind: PluginInstallFailureKind,
    log: &str,
    spec: &ParsedInstallSpec,
) -> RegistryFailureAttribution {
    if !next_registry_kind(kind) {
        return RegistryFailureAttribution::Other;
    }
    let Some(host) = spec.host().map(str::to_ascii_lowercase) else {
        return RegistryFailureAttribution::Registry;
    };
    let error_line = Regex::new(
        r"ERR_|ERROR|\berror\b|fatal:|Could not resolve|unable to access|ssh:|\bE[A-Z]{4,}\b",
    )
    .unwrap();
    let named = log
        .lines()
        .any(|line| error_line.is_match(line) && line.to_ascii_lowercase().contains(&host));
    if named {
        RegistryFailureAttribution::SpecHost
    } else {
        RegistryFailureAttribution::Registry
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn configured() -> PluginRegistries {
        PluginRegistries {
            registry: Some("https://registry.npmjs.org".into()),
            fallback_registries: vec!["https://registry.npmmirror.com".into()],
            resolved: Some("https://registry.npmjs.org/".into()),
        }
    }

    #[test]
    fn normalizes_trailing_slash_and_rejects_scheme() {
        assert_eq!(
            normalize_registry("https://example.com/x").unwrap(),
            "https://example.com/x/"
        );
        assert!(normalize_registry("file:///x").is_err());
    }

    #[test]
    fn requested_private_registry_is_asked_alone() {
        let private = Some("https://private.example/".to_owned());
        assert_eq!(
            registry_plan(Some(&private), &configured()).unwrap(),
            vec![private]
        );
    }

    #[test]
    fn configured_public_plan_keeps_fallback_order() {
        let plan = registry_plan(None, &configured()).unwrap();
        assert_eq!(
            plan,
            vec![
                Some(OFFICIAL_NPM_REGISTRY.into()),
                Some(NPMMIRROR_REGISTRY.into())
            ]
        );
    }
}
