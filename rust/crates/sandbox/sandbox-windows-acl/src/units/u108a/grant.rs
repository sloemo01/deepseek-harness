//! Grant lifecycle state shared by the Windows ACL provider.

use super::runner::AclMode;

/// Every directory currently carrying one write grant, split by lifetime.
///
/// Workspace paths are standing: their security-descriptor edits are the
/// cross-session reuse cache and survive disposal. Temp paths are revocable:
/// inheritable ACEs must not outlive their session temp directory.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct GrantPaths {
    standing: Vec<String>,
    revocable: Vec<String>,
}

impl GrantPaths {
    /// Record the path BEFORE granting. A post-apply failure can therefore
    /// still revoke it; revoking an ungranted path is a no-op merge.
    pub fn record_before_grant(&mut self, path: impl Into<String>, standing: bool) {
        if standing {
            self.standing.push(path.into());
        } else {
            self.revocable.push(path.into());
        }
    }

    /// Every directory currently carrying the grant, in grant order.
    pub fn paths(&self) -> Vec<&str> {
        self.standing
            .iter()
            .chain(&self.revocable)
            .map(String::as_str)
            .collect()
    }

    /// Paths disposal must revoke. Standing paths intentionally remain.
    pub fn revocable_paths(&self) -> &[String] {
        &self.revocable
    }

    pub fn standing_paths(&self) -> &[String] {
        &self.standing
    }
}

/// Aggregate every disposal failure instead of stopping at the first one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CleanupReport {
    pub failures: Vec<String>,
}

impl CleanupReport {
    pub fn finish(self) -> Result<(), String> {
        if self.failures.is_empty() {
            Ok(())
        } else {
            Err(format!(
                "AclWriteGrant dispose completed with {} cleanup failure(s)",
                self.failures.len()
            ))
        }
    }
}

/// Dispose revocable paths with the platform revoke operation, continuing
/// after failures so every path receives its cleanup attempt.
pub fn revoke_all(
    paths: &GrantPaths,
    mut revoke: impl FnMut(&str) -> Result<(), String>,
) -> Result<(), String> {
    let mut report = CleanupReport {
        failures: Vec::new(),
    };
    for path in paths.revocable_paths() {
        if let Err(error) = revoke(path) {
            report.failures.push(error);
        }
    }
    report.finish()
}

/// Well-known groups that must remain in every restricted token's list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeepAliveSid {
    Logon,
    Everyone,
}

/// Mode-selected restricting-list plan. Both modes carry the logon SID and
/// Everyone keep-alive group; workspace-write appends distinct workspace/temp
/// capability SIDs. Authenticated Users, INTERACTIVE, LOCAL, and console logon
/// are deliberately absent in both modes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestrictingSidPlan {
    pub keep_alive: Vec<KeepAliveSid>,
    pub capability_sids: Vec<String>,
}

pub fn restricting_sid_plan(mode: AclMode, write_sids: &[String]) -> RestrictingSidPlan {
    RestrictingSidPlan {
        keep_alive: vec![KeepAliveSid::Logon, KeepAliveSid::Everyone],
        capability_sids: if super::runner::restricting_list_includes_capabilities(mode) {
            write_sids.to_vec()
        } else {
            Vec::new()
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_are_ordered_and_revocation_skips_standing() {
        let mut paths = GrantPaths::default();
        paths.record_before_grant("workspace", true);
        paths.record_before_grant("temp", false);
        assert_eq!(paths.paths(), vec!["workspace", "temp"]);
        let mut revoked = Vec::new();
        revoke_all(&paths, |path| {
            revoked.push(path.to_owned());
            Ok(())
        })
        .unwrap();
        assert_eq!(revoked, vec!["temp"]);
    }

    #[test]
    fn cleanup_continues_and_aggregates_failures() {
        let mut paths = GrantPaths::default();
        paths.record_before_grant("a", false);
        paths.record_before_grant("b", false);
        let error = revoke_all(&paths, |_| Err("x".into())).unwrap_err();
        assert!(error.contains("2 cleanup failure"));
    }
}
