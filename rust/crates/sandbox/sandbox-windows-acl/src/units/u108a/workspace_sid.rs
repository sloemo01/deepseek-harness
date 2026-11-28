//! Deterministic per-workspace and per-temp write identities.

use sha2::{Digest, Sha256};

fn subauthorities(digest: &[u8]) -> (u32, u32) {
    let first = (u32::from_le_bytes(digest[0..4].try_into().unwrap()) % (2u32.pow(30) - 1)) + 1;
    let second = (u32::from_le_bytes(digest[4..8].try_into().unwrap()) % (2u32.pow(30) - 1)) + 1;
    (first, second)
}

/// Derive the workspace's write SID (`S-1-4-x-y`) from the canonical path.
/// Renaming the workspace deliberately derives a new identity; old ACEs are
/// inert residue and the next session re-propagates once.
pub fn workspace_write_sid(workspace_root: &str) -> String {
    let digest = Sha256::digest(workspace_root.as_bytes());
    let (first, second) = subauthorities(&digest);
    format!("S-1-4-{first}-{second}")
}

/// Derive one private temp directory's write SID. The fixed third subauthority
/// domain-separates it from every two-subauthority workspace SID.
pub fn temp_write_sid(temp_dir: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"temp\0");
    hasher.update(temp_dir.as_bytes());
    let digest = hasher.finalize();
    let (first, second) = subauthorities(&digest);
    format!("S-1-4-{first}-{second}-1")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_sid_is_deterministic_and_shaped() {
        let sid = workspace_write_sid(r"C:\work\repo");
        assert_eq!(sid, workspace_write_sid(r"C:\work\repo"));
        assert!(sid.starts_with("S-1-4-"));
        assert_eq!(sid.split('-').count(), 5);
        assert_ne!(sid, workspace_write_sid(r"C:\work\other"));
    }

    #[test]
    fn temp_sid_is_domain_separated() {
        let sid = temp_write_sid(r"C:\temp\session");
        assert_eq!(sid.split('-').count(), 6);
        assert!(sid.ends_with("-1"));
    }
}
