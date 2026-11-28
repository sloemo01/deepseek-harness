//! Browser-zone facts from committed or proposed user messages and
//! model-facing policy text.
//!
//! Rust port of `packages/context/time-context/src/request-zone.ts`.

use super::timestamp::canonicalize_time_zone;

/// Browser-zone facts for the messages selected while preparing a request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BrowserTimeZoneContext {
    Resolved { time_zone: String },
    Mixed { time_zones: Vec<String> },
    Missing,
}

/// Validate a reported zone at request preparation, preserving the platform
/// refusal. Writers canonicalize the zone before commit, and request
/// preparation still refuses a noncanonical value.
pub fn browser_time_zone(value: &str) -> Result<String, String> {
    match canonicalize_time_zone(value) {
        Ok(canonical) => {
            if canonical != value {
                return Err(format!(
                    "browser time zone must be canonical: {}",
                    dsh_prelude::serde_json::to_string(&value).expect("serialization is total")
                ));
            }
            Ok(value.to_string())
        }
        Err(TimeZoneRejection::Unsupported) => Err(format!(
            "browser time zone is unsupported: {}",
            dsh_prelude::serde_json::to_string(&value).expect("serialization is total")
        )),
        Err(_) => Err(format!(
            "browser time zone must be canonical UTC or IANA Area/Location: {}",
            dsh_prelude::serde_json::to_string(&value).expect("serialization is total")
        )),
    }
}

/// Why a zone name fails canonicalization.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimeZoneRejection {
    Unsupported,
    Blank,
    Padded,
    NotAreaLocation,
    NotCanonicalShape,
}

/// Derive the unique, mixed, or missing browser zone for the selected
/// request messages.
///
/// * `reported` — zones reported by proposed user messages, in order.
/// * `entered_time_zones` — reported zones from committed messages.
///
/// Returns sorted, duplicate-free browser-zone facts. Fails when a user
/// source carries an invalid or noncanonical zone.
pub fn derive_browser_time_zone_context(
    reported: &[Option<&str>],
    entered_time_zones: &[String],
) -> Result<BrowserTimeZoneContext, String> {
    let mut all: Vec<String> = entered_time_zones.to_vec();
    for zone in reported.iter().flatten() {
        all.push((*zone).to_string());
    }
    let mut unique: Vec<String> = Vec::new();
    for zone in all {
        let canonical = browser_time_zone(&zone)?;
        if !unique.contains(&canonical) {
            unique.push(canonical);
        }
    }
    unique.sort();
    match unique.len() {
        0 => Ok(BrowserTimeZoneContext::Missing),
        1 => Ok(BrowserTimeZoneContext::Resolved {
            time_zone: unique.into_iter().next().expect("len checked"),
        }),
        _ => Ok(BrowserTimeZoneContext::Mixed { time_zones: unique }),
    }
}

/// Render the model instruction for one browser-zone context.
pub fn render_browser_time_zone_context(context: &BrowserTimeZoneContext) -> String {
    match context {
        BrowserTimeZoneContext::Resolved { time_zone } => format!(
            "Browser time zone for this request: {time_zone}. Interpret otherwise-unqualified dates and times in this zone."
        ),
        BrowserTimeZoneContext::Mixed { time_zones } => format!(
            "Browser time zone for this request: mixed {}. Ask the user to clarify otherwise-unqualified dates and times.",
            dsh_prelude::serde_json::to_string(time_zones).expect("serialization is total")
        ),
        BrowserTimeZoneContext::Missing => {
            "Browser time zone for this request: unavailable. Ask the user to clarify otherwise-unqualified dates and times.".to_string()
        }
    }
}

/// Read the raw zone reported by a user source; validation belongs to
/// request preparation. Only user sources with a string `clientTimeZone`
/// contribute.
pub fn reported_browser_time_zone<'a>(
    source_kind: &str,
    client_time_zone: Option<&'a str>,
) -> Option<&'a str> {
    if source_kind == "user" {
        client_time_zone
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn derive_missing_resolved_mixed() {
        assert_eq!(
            derive_browser_time_zone_context(&[], &[]).expect("ok"),
            BrowserTimeZoneContext::Missing
        );
        assert_eq!(
            derive_browser_time_zone_context(&[Some("UTC")], &[]).expect("ok"),
            BrowserTimeZoneContext::Resolved {
                time_zone: "UTC".to_string()
            }
        );
        let mixed = derive_browser_time_zone_context(&[Some("Europe/Berlin"), Some("UTC")], &[])
            .expect("ok");
        assert_eq!(
            mixed,
            BrowserTimeZoneContext::Mixed {
                time_zones: vec!["Europe/Berlin".to_string(), "UTC".to_string()]
            }
        );
    }

    #[test]
    fn render_policy_lines() {
        assert_eq!(
            render_browser_time_zone_context(&BrowserTimeZoneContext::Resolved {
                time_zone: "UTC".to_string()
            }),
            "Browser time zone for this request: UTC. Interpret otherwise-unqualified dates and times in this zone."
        );
        assert!(
            render_browser_time_zone_context(&BrowserTimeZoneContext::Missing)
                .contains("unavailable")
        );
        assert!(
            render_browser_time_zone_context(&BrowserTimeZoneContext::Mixed {
                time_zones: vec!["UTC".to_string()]
            })
            .contains("mixed [\"UTC\"]")
        );
    }
}
