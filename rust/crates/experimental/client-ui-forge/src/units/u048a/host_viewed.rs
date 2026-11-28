//! Conversion and reconciliation of code-host viewed marks.

use std::collections::HashMap;

use crate::units::u044::types::{ForgeDiffFile, ForgeViewedFiles, ForgeViewedState};

pub type ViewedMarks = HashMap<String, String>;
const DISMISSED: &str = "";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HostViewed {
    Read {
        files: HashMap<String, ForgeViewedState>,
    },
    Failed {
        message: String,
    },
}

/// Convert host states and in-flight reader choices to change digests.
pub fn host_marks_of(
    files: &[ForgeDiffFile],
    host: &HashMap<String, ForgeViewedState>,
    chosen: &HashMap<String, bool>,
) -> ViewedMarks {
    let mut marks = HashMap::new();
    for file in files {
        let state = chosen
            .get(&file.path)
            .map(|viewed| {
                if *viewed {
                    ForgeViewedState::Viewed
                } else {
                    ForgeViewedState::Unviewed
                }
            })
            .or_else(|| host.get(&file.path).copied());
        match state {
            Some(ForgeViewedState::Viewed) => {
                marks.insert(file.path.clone(), file.digest.clone());
            }
            Some(ForgeViewedState::Dismissed) => {
                marks.insert(file.path.clone(), DISMISSED.to_string());
            }
            _ => {}
        }
    }
    marks
}

/// Convert a host read to the state the view keeps for a diff read at `head_sha`.
pub fn host_viewed_of(
    result: Option<Result<Option<ForgeViewedFiles>, String>>,
    head_sha: &str,
) -> Option<HostViewed> {
    match result? {
        Err(message) => Some(HostViewed::Failed { message }),
        Ok(None) => None,
        Ok(Some(value)) if value.head_sha == head_sha => {
            Some(HostViewed::Read { files: value.files })
        }
        Ok(Some(value)) => Some(HostViewed::Failed {
            message: format!(
                "viewed marks were read at {}, the diff at {head_sha}",
                value.head_sha
            ),
        }),
    }
}
