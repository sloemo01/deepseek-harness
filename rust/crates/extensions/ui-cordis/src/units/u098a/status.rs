//! Shared status derivation over Host inventory and this page's Client live set.

use super::events::{
    CordisDynamicPackageId, DynamicCordisInventoryPackage, DynamicCordisInventoryRow,
    DynamicCordisLivePackage,
};

/// The three product-visible lifecycle readings.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CordisVisibleStatus {
    Idle,
    ClientPending,
    Running,
}

impl CordisVisibleStatus {
    pub fn as_wire_str(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::ClientPending => "client-pending",
            Self::Running => "running",
        }
    }
}

/// Locate one immutable Package inside a Plugin row.
pub fn package_of<'a>(
    row: &'a DynamicCordisInventoryRow,
    package_id: &CordisDynamicPackageId,
) -> Option<&'a DynamicCordisInventoryPackage> {
    row.packages
        .iter()
        .find(|package| &package.package_id == package_id)
}

/// Derive the visible state of one Package.
pub fn cordis_visible_status(
    row: &DynamicCordisInventoryRow,
    package_id: &CordisDynamicPackageId,
    loaded: &[DynamicCordisLivePackage],
) -> CordisVisibleStatus {
    let Some(run) = &row.active_run else {
        return CordisVisibleStatus::Idle;
    };
    if &run.package_id != package_id {
        return CordisVisibleStatus::Idle;
    }
    let package = package_of(row, package_id);
    if package.is_none_or(|package| !package.has_client_half) {
        return CordisVisibleStatus::Running;
    }
    if loaded.iter().any(|live| {
        live.plugin_id == row.plugin_id
            && &live.package_id == package_id
            && live.plugin_run_id == run.plugin_run_id
    }) {
        CordisVisibleStatus::Running
    } else {
        CordisVisibleStatus::ClientPending
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u098a::events::{
        CordisDynamicPluginRunId, DynamicCordisActiveRun, SessionId,
    };

    fn row(client: bool) -> DynamicCordisInventoryRow {
        DynamicCordisInventoryRow {
            plugin_id: "clock-1".into(),
            agent_id: SessionId::new("session-1"),
            packages: vec![DynamicCordisInventoryPackage {
                package_id: "pkg-1".into(),
                name: "Clock".to_owned(),
                purpose: "show time".to_owned(),
                has_host_half: true,
                has_client_half: client,
            }],
            current_package_id: Some("pkg-1".into()),
            next_package_id: None,
            active_run: Some(DynamicCordisActiveRun {
                plugin_run_id: "run-1".into(),
                package_id: "pkg-1".into(),
            }),
            latest_run: None,
        }
    }

    #[test]
    fn distinguishes_host_only_pending_and_loaded() {
        let package = CordisDynamicPackageId::new("pkg-1");
        assert_eq!(
            cordis_visible_status(&row(false), &package, &[]),
            CordisVisibleStatus::Running
        );
        assert_eq!(
            cordis_visible_status(&row(true), &package, &[]),
            CordisVisibleStatus::ClientPending
        );
        let loaded = vec![DynamicCordisLivePackage {
            plugin_id: "clock-1".into(),
            package_id: package.clone(),
            plugin_run_id: CordisDynamicPluginRunId::new("run-1"),
            name: "Clock".to_owned(),
            slots: vec![],
            style_count: 0,
        }];
        assert_eq!(
            cordis_visible_status(&row(true), &package, &loaded),
            CordisVisibleStatus::Running
        );
    }
}
