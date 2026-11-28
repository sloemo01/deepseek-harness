use dsh_fs_fs::{FsError, FsErrorCode, FsResult, FsTarget, FsVersion};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WriteGuard {
    CreateIfAbsent,
    ReplaceIfVersion(FsVersion),
}

/// Owned by one live session and dropped with that session.
#[derive(Default)]
pub struct Observations(Mutex<HashMap<PathBuf, Option<FsVersion>>>);

impl Observations {
    pub fn observe(&self, target: &FsTarget, version: Option<FsVersion>) {
        self.0.lock().unwrap().insert(target.key.clone(), version);
    }

    pub fn write_intent(&self, target: &FsTarget) -> WriteGuard {
        match self.0.lock().unwrap().get(&target.key) {
            Some(Some(version)) => WriteGuard::ReplaceIfVersion(version.clone()),
            _ => WriteGuard::CreateIfAbsent,
        }
    }

    pub fn edit_intent(&self, target: &FsTarget) -> FsResult<FsVersion> {
        self.require_present(target, "edit")
    }

    pub fn delete_intent(&self, target: &FsTarget) -> FsResult<FsVersion> {
        self.require_present(target, "delete")
    }

    fn require_present(&self, target: &FsTarget, verb: &str) -> FsResult<FsVersion> {
        match self.0.lock().unwrap().get(&target.key) {
            Some(Some(version)) => Ok(version.clone()),
            Some(None) => Err(FsError::at(
                FsErrorCode::NotFound,
                verb,
                &target.display_path,
                "not found",
            )),
            None => Err(FsError::new(
                FsErrorCode::NotObserved,
                format!(
                    "{verb} requires reading \"{}\" first",
                    target.display_path.display()
                ),
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_absence_and_presence_per_target_and_session() {
        let session = Observations::default();
        let target = FsTarget {
            key: "canonical".into(),
            display_path: "spelling".into(),
        };
        assert_eq!(session.write_intent(&target), WriteGuard::CreateIfAbsent);
        assert_eq!(
            session.edit_intent(&target).unwrap_err().code,
            FsErrorCode::NotObserved
        );
        session.observe(&target, None);
        assert_eq!(
            session.delete_intent(&target).unwrap_err().code,
            FsErrorCode::NotFound
        );
        let version = FsVersion("one".into());
        session.observe(&target, Some(version.clone()));
        assert_eq!(
            session.write_intent(&target),
            WriteGuard::ReplaceIfVersion(version.clone())
        );
        assert_eq!(session.edit_intent(&target).unwrap(), version);
        assert_eq!(
            Observations::default().write_intent(&target),
            WriteGuard::CreateIfAbsent
        );
    }
}
