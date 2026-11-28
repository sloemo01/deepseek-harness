//! Client time-zone sampling for one prompt RPC.

use std::path::Path;

fn zoneinfo_suffix(path: &Path) -> Option<String> {
    let text = path.to_string_lossy();
    text.split("/zoneinfo/")
        .nth(1)
        .filter(|zone| !zone.is_empty() && !zone.contains(".."))
        .map(str::to_owned)
}

/// Resolve the current local IANA zone for one outbound operation.
///
/// The browser oracle uses `Intl.DateTimeFormat().resolvedOptions().timeZone`.
/// Native desktop platforms expose the same zone through their operating-system
/// configuration. Unix platforms normally materialize it in `TZ` or the
/// `/etc/localtime` zoneinfo link/copy; an unavailable or empty value fails
/// loudly rather than silently substituting UTC.
pub fn resolved_client_time_zone() -> Result<String, String> {
    if let Ok(zone) = std::env::var("TZ") {
        if !zone.is_empty() {
            return Ok(zone);
        }
    }

    #[cfg(unix)]
    {
        for candidate in ["/etc/localtime", "/var/db/timezone/zoneinfo"] {
            let path = Path::new(candidate);
            if let Ok(target) = std::fs::read_link(path) {
                if let Some(zone) = zoneinfo_suffix(&target) {
                    return Ok(zone);
                }
            }
            if let Some(zone) = zoneinfo_suffix(path) {
                return Ok(zone);
            }
        }
        // Linux systems without a zoneinfo symlink often carry the zone name in
        // /etc/timezone. Treat whitespace as formatting, not as part of the zone.
        if let Ok(zone) = std::fs::read_to_string("/etc/timezone") {
            let zone = zone.trim();
            if !zone.is_empty() {
                return Ok(zone.to_owned());
            }
        }
    }

    Err("browser time zone is unavailable".to_owned())
}
