//! Client-safe browse-level vocabulary mirrored onto the wire.

use serde::{Deserialize, Serialize};

/// One directory row: a listing child or a breadcrumb ancestor.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DirectoryEntry {
    /// Base name shown in a browser row (a root crumb carries its full path).
    pub name: String,
    /// Absolute host path. Clients never join path segments themselves.
    pub path: String,
    /// Hidden by the host platform's convention (dot-prefixed on POSIX).
    pub hidden: bool,
}

/// One directory level plus its ancestry, as a browse backend reports it.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DirectoryListing {
    /// Absolute path of the listed directory.
    pub path: String,
    /// The host account's home directory (breadcrumb "Home" rooting).
    pub home: String,
    /// Ancestor chain from the filesystem root to the listed directory inclusive.
    pub crumbs: Vec<DirectoryEntry>,
    /// Direct child directories, name-sorted; symlinks to directories included.
    pub entries: Vec<DirectoryEntry>,
    /// True when the backend cut `entries` at its complete-result bound.
    pub truncated: bool,
}

#[cfg(test)]
mod tests {
    use dsh_prelude::serde_json::json;

    use super::*;

    #[test]
    fn listing_serializes_with_the_exact_wire_vocabulary() {
        let listing = DirectoryListing {
            path: "/home/u/work".into(),
            home: "/home/u".into(),
            crumbs: vec![
                DirectoryEntry {
                    name: "/".into(),
                    path: "/".into(),
                    hidden: false,
                },
                DirectoryEntry {
                    name: "home".into(),
                    path: "/home".into(),
                    hidden: false,
                },
            ],
            entries: vec![DirectoryEntry {
                name: ".git".into(),
                path: "/home/u/work/.git".into(),
                hidden: true,
            }],
            truncated: true,
        };

        assert_eq!(
            dsh_prelude::serde_json::to_value(listing).unwrap(),
            json!({
                "path": "/home/u/work",
                "home": "/home/u",
                "crumbs": [
                    { "name": "/", "path": "/", "hidden": false },
                    { "name": "home", "path": "/home", "hidden": false }
                ],
                "entries": [
                    { "name": ".git", "path": "/home/u/work/.git", "hidden": true }
                ],
                "truncated": true
            })
        );
    }
}
