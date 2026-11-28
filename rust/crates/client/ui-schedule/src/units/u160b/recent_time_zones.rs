//! Browser-local recently selected IANA time zones, ported from
//! `recent-time-zones.ts` with the storage surface made explicit for native integration.

pub const RECENT_TIME_ZONE_STORAGE_KEY: &str = "dsh.schedule.recent-time-zones.v1";
pub const RECENT_TIME_ZONE_LIMIT: usize = 5;

/// First-run choices follow the device rather than guessing location from UI language.
pub fn defaults(system: &str) -> Vec<String> {
    let mut values = Vec::new();
    for zone in [system, "UTC"] {
        if !values.iter().any(|existing| existing == zone) {
            values.push(zone.to_owned());
        }
    }
    values
}

/// Decode the stored array. Malformed JSON, non-arrays, empty results, and
/// non-string entries fall back or are dropped exactly as the oracle does.
pub fn decode_recent_time_zones(system: &str, raw: Option<&str>) -> Vec<String> {
    let Some(raw) = raw else {
        return defaults(system);
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(raw) else {
        return defaults(system);
    };
    let Some(array) = value.as_array() else {
        return defaults(system);
    };
    let mut zones: Vec<String> = Vec::new();
    for value in array {
        let Some(zone) = value.as_str() else {
            continue;
        };
        if zone.is_empty() || zones.iter().any(|existing| existing == zone) {
            continue;
        }
        zones.push(zone.to_owned());
    }
    if zones.is_empty() {
        defaults(system)
    } else {
        zones.truncate(RECENT_TIME_ZONE_LIMIT);
        zones
    }
}

/// Load up to five recent zones, or the system-zone/UTC first-run seed.
///
/// Native storage owners pass the raw value they read; `None` covers both a
/// missing key and unavailable storage, which are indistinguishable here just
/// as they are to the oracle's catch/default paths.
pub fn load_recent_time_zones(system: &str, stored: Option<&str>) -> Vec<String> {
    decode_recent_time_zones(system, stored)
}

/// Promote one exact IANA id and return the bounded list.
pub fn remember_time_zone(recent: &[String], zone: &str) -> Vec<String> {
    let mut next = Vec::with_capacity(RECENT_TIME_ZONE_LIMIT);
    next.push(zone.to_owned());
    for value in recent {
        if value != zone && next.len() < RECENT_TIME_ZONE_LIMIT {
            next.push(value.clone());
        }
    }
    next.truncate(RECENT_TIME_ZONE_LIMIT);
    next
}

/// Serialize the bounded list for the storage owner.
pub fn serialize_recent_time_zones(recent: &[String]) -> String {
    serde_json::to_string(recent).unwrap_or_else(|_| "[]".to_owned())
}

/// Native equivalent of the tiny storage surface the oracle reads.
pub trait RecentTimeZoneStorage {
    fn get(&self, key: &str) -> Result<Option<String>, ()>;
    fn set(&self, key: &str, value: &str) -> Result<(), ()>;
}

/// Load through one storage provider. Read failures and absent storage both
/// use the same first-run seed as browser `localStorage` unavailability.
pub fn load_recent_time_zones_from_storage(
    system: &str,
    storage: Option<&dyn RecentTimeZoneStorage>,
) -> Vec<String> {
    let raw = storage.and_then(|storage| storage.get(RECENT_TIME_ZONE_STORAGE_KEY).ok().flatten());
    load_recent_time_zones(system, raw.as_deref())
}

/// Promote a zone and persist the bounded list. Persistence failure never
/// blocks editing, matching the oracle's deliberately swallowed storage error.
pub fn remember_time_zone_in_storage(
    recent: &[String],
    zone: &str,
    storage: Option<&dyn RecentTimeZoneStorage>,
) -> Vec<String> {
    let next = remember_time_zone(recent, zone);
    if let Some(storage) = storage {
        let _ = storage.set(
            RECENT_TIME_ZONE_STORAGE_KEY,
            &serialize_recent_time_zones(&next),
        );
    }
    next
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_run_defaults_system_then_utc_without_duplicate() {
        assert_eq!(defaults("Europe/Paris"), vec!["Europe/Paris", "UTC"]);
        assert_eq!(defaults("UTC"), vec!["UTC"]);
    }

    #[test]
    fn malformed_storage_falls_back() {
        assert_eq!(load_recent_time_zones("UTC", Some("not json")), vec!["UTC"]);
        assert_eq!(load_recent_time_zones("UTC", Some("[]")), vec!["UTC"]);
        assert_eq!(load_recent_time_zones("UTC", Some("{}")), vec!["UTC"]);
    }

    #[test]
    fn stored_values_filter_deduplicate_and_bound() {
        let raw = serde_json::json!(["A", "", 3, "B", "A", "C", "D", "E", "F"]).to_string();
        assert_eq!(
            load_recent_time_zones("UTC", Some(&raw)),
            vec!["A", "B", "C", "D", "E"],
        );
    }

    #[test]
    fn remember_promotes_exact_zone_and_bounds() {
        let recent = vec!["A".to_owned(), "B".to_owned()];
        assert_eq!(remember_time_zone(&recent, "B"), vec!["B", "A"]);
        let mut recent = Vec::new();
        for zone in ["A", "B", "C", "D", "E", "F"] {
            recent = remember_time_zone(&recent, zone);
        }
        assert_eq!(recent, vec!["F", "E", "D", "C", "B"]);
    }
}
