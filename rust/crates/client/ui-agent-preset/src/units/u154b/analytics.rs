//! Fixed analytics categories for the picker (`analytics.ts`, owned by `u154a`;
//! mirrored here because the plugin body classifies picks before reporting).
//! Custom preset ids never leave this package.

/// Category reported for a known selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnalyticsMode {
    Creator,
    Ptc,
    Minimal,
    Standard,
    Other,
}

impl AnalyticsMode {
    /// Wire value of the `switch_from`/`switch_to` property.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Creator => "creator",
            Self::Ptc => "ptc",
            Self::Minimal => "minimal",
            Self::Standard => "standard",
            Self::Other => "other",
        }
    }
}

/// Resolve a selection by preset id; an empty id means "not known yet".
pub fn analytics_mode(id: &str) -> Option<AnalyticsMode> {
    match id {
        "" => None,
        "cordis" => Some(AnalyticsMode::Creator),
        "ptc" => Some(AnalyticsMode::Ptc),
        "minimal" => Some(AnalyticsMode::Minimal),
        "standard" => Some(AnalyticsMode::Standard),
        _ => Some(AnalyticsMode::Other),
    }
}
