//! Most-recently-used time-zone list, ported from `recent-time-zones.ts`:
//! persisted per user, newest first, no duplicates, bounded.

/// How many zones the menu's recent section holds.
pub const RECENT_TIME_ZONE_LIMIT: usize = 5;

/// Push one zone to the front of the recent list, de-duplicated and bounded.
pub fn push_recent_zone(recent: &[String], zone: &str) -> Vec<String> {
    let mut next: Vec<String> = Vec::with_capacity(RECENT_TIME_ZONE_LIMIT);
    next.push(zone.to_owned());
    for existing in recent {
        if existing != zone && next.len() < RECENT_TIME_ZONE_LIMIT {
            next.push(existing.clone());
        }
    }
    next.truncate(RECENT_TIME_ZONE_LIMIT);
    next
}

/// Recent zones that still resolve in the runtime inventory, in stored order.
pub fn valid_recent_zones(recent: &[String], inventory: &[String]) -> Vec<String> {
    recent
        .iter()
        .filter(|zone| inventory.iter().any(|z| z == *zone))
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pushes_to_front_and_deduplicates() {
        let recent = vec!["UTC".to_owned(), "Europe/Paris".to_owned()];
        let next = push_recent_zone(&recent, "Europe/Paris");
        assert_eq!(next, vec!["Europe/Paris".to_owned(), "UTC".to_owned()]);
    }

    #[test]
    fn bounds_to_limit() {
        let mut recent: Vec<String> = vec![];
        for zone in ["A", "B", "C", "D", "E", "F"] {
            recent = push_recent_zone(&recent, zone);
        }
        assert_eq!(recent.len(), RECENT_TIME_ZONE_LIMIT);
        assert_eq!(recent[0], "F");
    }
}
