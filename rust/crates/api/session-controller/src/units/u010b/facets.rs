//! Per-generation reference counts: sources, owner-declared facets, and the
//! event connection.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Consumer identity labels are owner-declared open strings.
pub type SessionReferenceSource = String;
/// Retained facet labels are owner-declared open strings.
pub type SessionRetainFacet = String;

/// Local ownership counts, independent of catalog membership and never persisted.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionRetainInfo {
    pub reference_count: u32,
    /// Positive source counts only; a source without references is absent.
    #[serde(default)]
    pub retained_by: BTreeMap<SessionReferenceSource, u32>,
    /// Positive counts of references retaining each facet; absent while none exists.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retained_facets: Option<BTreeMap<SessionRetainFacet, u32>>,
    /// Positive count of references keeping the event connection; absent while zero.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection_count: Option<u32>,
}

/// Retain info of a generation that no reference holds.
pub const EMPTY_RETAIN_INFO: SessionRetainInfo = SessionRetainInfo {
    reference_count: 0,
    retained_by: BTreeMap::new(),
    retained_facets: None,
    connection_count: None,
};

/// The facet keys a retain request sets to `true`.
pub fn held_facets(facets: Option<&BTreeMap<SessionRetainFacet, bool>>) -> Vec<SessionRetainFacet> {
    facets
        .into_iter()
        .flat_map(|facets| facets.iter())
        .filter_map(|(facet, held)| (*held).then(|| facet.clone()))
        .collect()
}

/// What one reference counts while it lives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RetainedUse {
    pub source: SessionReferenceSource,
    pub facets: Vec<SessionRetainFacet>,
    pub connected: bool,
}

fn shift_facet_counts(
    counts: Option<&BTreeMap<SessionRetainFacet, u32>>,
    facets: &[SessionRetainFacet],
    delta: i32,
) -> Option<BTreeMap<SessionRetainFacet, u32>> {
    if facets.is_empty() {
        return counts.cloned();
    }
    let mut next = counts.cloned().unwrap_or_default();
    for facet in facets {
        let value = next.get(facet).copied().unwrap_or(0) as i32 + delta;
        if value > 0 {
            next.insert(facet.clone(), value as u32);
        } else {
            next.remove(facet);
        }
    }
    (!next.is_empty()).then_some(next)
}

/// Count one reference in or out of a generation's retain info.
///
/// `delta` must be `1` when the reference is retained or `-1` when it is
/// released, exactly as the TypeScript operation contract requires.
pub fn shift_retention(
    info: &SessionRetainInfo,
    use_: &RetainedUse,
    delta: i32,
) -> SessionRetainInfo {
    debug_assert!(delta == 1 || delta == -1);
    let reference_count = info.reference_count as i32 + delta;
    if reference_count == 0 {
        return EMPTY_RETAIN_INFO;
    }

    let mut retained_by = info.retained_by.clone();
    let source_next = retained_by.get(&use_.source).copied().unwrap_or(0) as i32 + delta;
    if source_next > 0 {
        retained_by.insert(use_.source.clone(), source_next as u32);
    } else {
        retained_by.remove(&use_.source);
    }

    let retained_facets = shift_facet_counts(info.retained_facets.as_ref(), &use_.facets, delta);
    let connection_count = if use_.connected {
        info.connection_count.unwrap_or(0) as i32 + delta
    } else {
        info.connection_count.unwrap_or(0) as i32
    };

    SessionRetainInfo {
        reference_count: reference_count as u32,
        retained_by,
        retained_facets,
        connection_count: (connection_count != 0).then_some(connection_count as u32),
    }
}

#[cfg(test)]
mod tests {
    use super::{EMPTY_RETAIN_INFO, RetainedUse, shift_retention};
    use std::collections::BTreeMap;

    #[test]
    fn counts_sources_facets_and_connections_to_zero() {
        let use_ = RetainedUse {
            source: "conversation".into(),
            facets: vec!["conversation".into()],
            connected: true,
        };
        let one = shift_retention(&EMPTY_RETAIN_INFO, &use_, 1);
        assert_eq!(one.reference_count, 1);
        assert_eq!(one.retained_by.get("conversation"), Some(&1));
        assert_eq!(
            one.retained_facets
                .as_ref()
                .and_then(|x: &BTreeMap<String, u32>| x.get("conversation")),
            Some(&1)
        );
        assert_eq!(one.connection_count, Some(1));
        assert_eq!(shift_retention(&one, &use_, -1), EMPTY_RETAIN_INFO);
    }
}
