//! Browser-language pinning for localized-copy specifications.

use std::sync::{Arc, Mutex, OnceLock};

/// Process-local browser language environment used by native tests. GPUI has
/// no `navigator`; this seam carries the same observable language facts while
/// a host adapter can bridge platform locale discovery.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BrowserLanguages {
    pub languages: Vec<String>,
    pub language: String,
}

impl Default for BrowserLanguages {
    fn default() -> Self {
        Self {
            languages: vec!["en-US".to_string()],
            language: "en-US".to_string(),
        }
    }
}

fn environment() -> &'static Mutex<BrowserLanguages> {
    static ENVIRONMENT: OnceLock<Mutex<BrowserLanguages>> = OnceLock::new();
    ENVIRONMENT.get_or_init(|| Mutex::new(BrowserLanguages::default()))
}

/// Read the current pinned or host-provided browser language state.
pub fn browser_languages() -> BrowserLanguages {
    environment()
        .lock()
        .expect("browser language environment poisoned")
        .clone()
}

/// Guard restoring the prior language values on drop, matching the oracle's
/// afterEach restoration of the environment-owned Navigator accessors.
pub struct BrowserLanguagePin {
    previous: Option<BrowserLanguages>,
}

impl Drop for BrowserLanguagePin {
    fn drop(&mut self) {
        if let Some(previous) = self.previous.take()
            && let Ok(mut environment) = environment().lock()
        {
            *environment = previous;
        }
    }
}

/// Pin `navigator.languages`/`navigator.language` equivalents. `primary` is
/// both the most preferred tag and the singular language.
pub fn pin_browser_languages(primary: impl Into<String>, rest: Vec<String>) -> BrowserLanguagePin {
    let primary = primary.into();
    let previous = environment()
        .lock()
        .expect("browser language environment poisoned")
        .clone();
    {
        let mut environment = environment()
            .lock()
            .expect("browser language environment poisoned");
        environment.languages = std::iter::once(primary.clone()).chain(rest).collect();
        environment.language = primary;
    }
    BrowserLanguagePin {
        previous: Some(previous),
    }
}

/// Suite-level helper mirroring the oracle's `usePinnedBrowserLanguages`.
/// Native test harnesses keep the returned guard for the suite or test scope.
pub fn use_pinned_browser_languages(
    primary: impl Into<String>,
    rest: Vec<String>,
) -> BrowserLanguagePin {
    pin_browser_languages(primary, rest)
}

/// Shared pin handle for harnesses that install one suite-wide pin and need
/// cloneable ownership without changing restoration semantics.
pub fn shared_pin(pin: BrowserLanguagePin) -> Arc<Mutex<Option<BrowserLanguagePin>>> {
    Arc::new(Mutex::new(Some(pin)))
}
