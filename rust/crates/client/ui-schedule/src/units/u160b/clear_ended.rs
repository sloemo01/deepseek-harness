//! Host-wide removal of every ended task, ported from `clear-ended.ts`.

use dsh_prelude::async_trait;

use crate::units::u148a::model::ScheduleDeleteInactiveResult;

/// How one bulk removal settled; the wiring reports it as an app-wide notice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClearEndedOutcome {
    Cleared { count: u64 },
    Failed,
}

impl ClearEndedOutcome {
    pub const fn cleared(self) -> bool {
        matches!(self, Self::Cleared { .. })
    }

    pub const fn count(self) -> Option<u64> {
        match self {
            Self::Cleared { count } => Some(count),
            Self::Failed => None,
        }
    }
}

/// Result shape of a Remote call at this seam.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoteResult<T> {
    Ok(T),
    Err,
}

impl<T> RemoteResult<T> {
    pub const fn ok(&self) -> bool {
        matches!(self, Self::Ok(_))
    }
}

/// Remote removal and the authoritative readback that follows it.
#[async_trait(?Send)]
pub trait ClearEndedDependencies {
    /// Ask the Host to remove every ended task.
    async fn remove_inactive(&self) -> Result<RemoteResult<ScheduleDeleteInactiveResult>, ()>;
    /// Read the catalog again, superseding a read sent before the removal.
    async fn refresh(&self);
}

/// Run the management page's bulk removal once.
///
/// The call names no task ids: the Host owns which rows are ended, and a
/// delivery can have moved the catalog between confirmation and request. The
/// readback follows the acknowledged removal even when that read itself fails;
/// the removal outcome remains the acknowledged count.
pub async fn clear_ended(deps: &dyn ClearEndedDependencies) -> ClearEndedOutcome {
    let result = match deps.remove_inactive().await {
        Ok(result) => result,
        Err(()) => return ClearEndedOutcome::Failed,
    };
    let RemoteResult::Ok(value) = result else {
        return ClearEndedOutcome::Failed;
    };
    deps.refresh().await;
    ClearEndedOutcome::Cleared {
        count: value.deleted,
    }
}

/// Owned factory form of the oracle's `createClearEnded`.
pub struct ClearEnded<D> {
    deps: D,
}

impl<D> ClearEnded<D> {
    pub const fn new(deps: D) -> Self {
        Self { deps }
    }
}

impl<D: ClearEndedDependencies> ClearEnded<D> {
    pub async fn run(&self) -> ClearEndedOutcome {
        clear_ended(&self.deps).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    struct Deps {
        result: RemoteResult<ScheduleDeleteInactiveResult>,
        reject: bool,
        refreshed: Cell<bool>,
    }

    #[async_trait(?Send)]
    impl ClearEndedDependencies for Deps {
        async fn remove_inactive(&self) -> Result<RemoteResult<ScheduleDeleteInactiveResult>, ()> {
            if self.reject {
                Err(())
            } else {
                Ok(self.result.clone())
            }
        }

        async fn refresh(&self) {
            self.refreshed.set(true);
        }
    }

    #[test]
    fn acknowledged_removal_refreshes_and_reports_count() {
        let deps = Deps {
            result: RemoteResult::Ok(ScheduleDeleteInactiveResult { deleted: 3 }),
            reject: false,
            refreshed: Cell::new(false),
        };
        assert_eq!(
            dsh_prelude::futures::executor::block_on(clear_ended(&deps)),
            ClearEndedOutcome::Cleared { count: 3 },
        );
        assert!(deps.refreshed.get());
    }

    #[test]
    fn failures_do_not_refresh() {
        for deps in [
            Deps {
                result: RemoteResult::Err,
                reject: false,
                refreshed: Cell::new(false),
            },
            Deps {
                result: RemoteResult::Err,
                reject: true,
                refreshed: Cell::new(false),
            },
        ] {
            assert_eq!(
                dsh_prelude::futures::executor::block_on(clear_ended(&deps)),
                ClearEndedOutcome::Failed
            );
            assert!(!deps.refreshed.get());
        }
    }
}
