//! Admission for legacy configurations naming the browser realm.

pub const LEGACY_PROVIDER: &str = "iframe";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Requirement {
    HeadlessExecution,
    BrowserGlobals,
    SharedPageReferences,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unsupported {
    NoCompatibleProvider,
    BrowserGlobals,
    SharedPageReferences,
}

pub fn resolve<'a>(
    requirements: &[Requirement],
    headless_provider: Option<&'a str>,
) -> Result<&'a str, Unsupported> {
    for requirement in requirements {
        match requirement {
            Requirement::BrowserGlobals => return Err(Unsupported::BrowserGlobals),
            Requirement::SharedPageReferences => return Err(Unsupported::SharedPageReferences),
            Requirement::HeadlessExecution => {}
        }
    }
    if !requirements.contains(&Requirement::HeadlessExecution) {
        return Err(Unsupported::NoCompatibleProvider);
    }
    headless_provider
        .filter(|provider| !provider.is_empty() && *provider != LEGACY_PROVIDER)
        .ok_or(Unsupported::NoCompatibleProvider)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsupported_browser_semantics_are_not_silently_mapped_to_headless() {
        assert_eq!(
            resolve(&[Requirement::HeadlessExecution], Some("legacy-node")),
            Ok("legacy-node")
        );
        assert_eq!(
            resolve(&[Requirement::SharedPageReferences], Some("legacy-node")),
            Err(Unsupported::SharedPageReferences)
        );
        assert_eq!(
            resolve(&[Requirement::HeadlessExecution], Some("iframe")),
            Err(Unsupported::NoCompatibleProvider)
        );
        assert_eq!(
            resolve(&[], Some("legacy-node")),
            Err(Unsupported::NoCompatibleProvider)
        );
    }
}
