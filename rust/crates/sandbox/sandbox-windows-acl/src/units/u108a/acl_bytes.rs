//! Byte-exact ACL/SID packing and inspection helpers.
//!
//! The Windows implementation passes these layouts to `SetEntriesInAclW` and
//! parses ACEs embedded inline in ACL blocks. Keeping the layout logic pure
//! makes the security-sensitive decisions testable off Windows.

use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

use super::win32_abi as abi;

pub type NativePtr = u64;

fn push_u32(out: &mut [u8], offset: usize, value: u32) {
    out[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

/// Pack one x64 `EXPLICIT_ACCESS_W` record (48 bytes): perms@0, mode@4,
/// inheritance@8, trustee operation@24, form@28, type@32, SID pointer@40.
pub fn build_explicit_access(
    sid_ptr: NativePtr,
    mode: u32,
    permissions: u32,
    inheritance: u32,
) -> [u8; abi::EXPLICIT_ACCESS_W_SIZE] {
    let mut entry = [0u8; abi::EXPLICIT_ACCESS_W_SIZE];
    push_u32(&mut entry, 0, permissions);
    push_u32(&mut entry, 4, mode);
    push_u32(&mut entry, 8, inheritance);
    push_u32(&mut entry, 24, abi::NO_MULTIPLE_TRUSTEE);
    push_u32(&mut entry, 28, abi::TRUSTEE_IS_SID);
    push_u32(&mut entry, 32, abi::TRUSTEE_IS_UNKNOWN);
    entry[40..48].copy_from_slice(&sid_ptr.to_le_bytes());
    entry
}

/// Entries merged by `grantWrite`, in the exact order the TypeScript oracle
/// passes them: ambient-delete deny first, then the capability grant.
pub fn build_grant_entries(sid_ptr: NativePtr, world_sid_ptr: NativePtr) -> Vec<u8> {
    let deny = build_explicit_access(
        world_sid_ptr,
        abi::DENY_ACCESS,
        abi::FILE_DELETE_CHILD,
        abi::CONTAINER_INHERIT_ACE,
    );
    let grant = build_explicit_access(
        sid_ptr,
        abi::GRANT_ACCESS,
        abi::GRANT_MASK,
        abi::SUB_CONTAINERS_AND_OBJECTS_INHERIT,
    );
    [deny, grant].concat()
}

/// Entry merged by `revokeWrite`; permission bits are zero by contract.
pub fn build_revoke_entry(sid_ptr: NativePtr) -> [u8; abi::EXPLICIT_ACCESS_W_SIZE] {
    build_explicit_access(
        sid_ptr,
        abi::REVOKE_ACCESS,
        0,
        abi::SUB_CONTAINERS_AND_OBJECTS_INHERIT,
    )
}

/// One lock file per protected path:
/// `<temp>\dsh-acl-locks\<first 16 hex of sha256(lowercased path)>.lock`.
pub fn lock_file_path(temp_path: impl AsRef<Path>, path: &str) -> PathBuf {
    let digest = Sha256::digest(path.to_lowercase().as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    temp_path
        .as_ref()
        .join("dsh-acl-locks")
        .join(format!("{}.lock", &digest[..16]))
}

fn u16_at(bytes: &[u8], offset: usize) -> Option<u16> {
    Some(u16::from_le_bytes(
        bytes.get(offset..offset + 2)?.try_into().ok()?,
    ))
}

fn u32_at(bytes: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        bytes.get(offset..offset + 4)?.try_into().ok()?,
    ))
}

fn sid_length_at(bytes: &[u8], offset: usize) -> Option<usize> {
    let subauthorities = *bytes.get(offset + 1)? as usize;
    if subauthorities > abi::SID_MAX_SUB_AUTHORITIES {
        return None;
    }
    Some(8 + subauthorities * 4)
}

/// Compare inline SID bytes semantically, bounded by the SID's own length.
pub fn same_sid_at(acl: &[u8], offset: usize, sid: &[u8]) -> bool {
    let Some(length) = sid_length_at(acl, offset) else {
        return false;
    };
    sid.len() >= length && acl.get(offset..offset + length) == sid.get(..length)
}

/// Inspect one ACL laid out as header + ACEs. Malformed or implausible headers
/// return `false`, exactly the oracle's conservative fallback to merge-apply.
pub fn has_exact_entry(acl: &[u8], ace_type: u8, inheritance: u8, mask: u32, sid: &[u8]) -> bool {
    let Some(acl_size) = u16_at(acl, 2).map(usize::from) else {
        return false;
    };
    let Some(ace_count) = u16_at(acl, 4) else {
        return false;
    };
    if acl_size < 8 || acl_size > 1_048_576 || acl.len() < acl_size {
        return false;
    }
    let mut offset = abi::ACL_HEADER_SIZE;
    for _ in 0..ace_count {
        let Some(ace_size) = u16_at(acl, offset + 2).map(usize::from) else {
            return false;
        };
        if ace_size < 8 || offset + ace_size > acl_size {
            return false;
        }
        let exact = acl.get(offset) == Some(&ace_type)
            && acl.get(offset + 1) == Some(&inheritance)
            && u32_at(acl, offset + 4) == Some(mask);
        if exact && same_sid_at(acl, offset + 8, sid) {
            return true;
        }
        offset += ace_size;
    }
    false
}

pub fn has_exact_grant(old_acl: &[u8], sid: &[u8]) -> bool {
    has_exact_entry(
        old_acl,
        abi::ACCESS_ALLOWED_ACE_TYPE,
        abi::SUB_CONTAINERS_AND_OBJECTS_INHERIT as u8,
        abi::GRANT_MASK,
        sid,
    )
}

pub fn has_exact_deny(old_acl: &[u8], world_sid: &[u8]) -> bool {
    has_exact_entry(
        old_acl,
        abi::ACCESS_DENIED_ACE_TYPE,
        abi::CONTAINER_INHERIT_ACE as u8,
        abi::FILE_DELETE_CHILD,
        world_sid,
    )
}

pub fn has_exact_label(label_acl: &[u8], low_label_sid: &[u8]) -> bool {
    has_exact_entry(
        label_acl,
        abi::SYSTEM_MANDATORY_LABEL_ACE_TYPE,
        abi::SUB_CONTAINERS_AND_OBJECTS_INHERIT as u8,
        abi::SYSTEM_MANDATORY_LABEL_NO_WRITE_UP,
        low_label_sid,
    )
}

/// True when a capability grant for a SID other than `sid` stands on this DACL.
/// Malformed input conservatively returns false so revoke leaves the shared Low
/// label alone rather than removing authority from an unrecognized grant.
pub fn has_foreign_grant(old_acl: &[u8], sid: &[u8]) -> bool {
    let Some(acl_size) = u16_at(old_acl, 2).map(usize::from) else {
        return false;
    };
    let Some(ace_count) = u16_at(old_acl, 4) else {
        return false;
    };
    if acl_size < 8 || acl_size > 1_048_576 || old_acl.len() < acl_size {
        return false;
    }
    let mut offset = abi::ACL_HEADER_SIZE;
    for _ in 0..ace_count {
        let Some(ace_size) = u16_at(old_acl, offset + 2).map(usize::from) else {
            return false;
        };
        if ace_size < 8 || offset + ace_size > acl_size {
            return false;
        }
        let is_grant = old_acl.get(offset) == Some(&abi::ACCESS_ALLOWED_ACE_TYPE)
            && u32_at(old_acl, offset + 4) == Some(abi::GRANT_MASK);
        if is_grant && !same_sid_at(old_acl, offset + 8, sid) {
            return true;
        }
        offset += ace_size;
    }
    false
}

/// Build the byte image of a one-ACE Low no-write-up mandatory label ACL.
/// Windows still owns `InitializeAcl`/`AddMandatoryAce`; this byte form is the
/// exact layout those calls produce and is used by fixtures and cross-checks.
pub fn low_label_acl_bytes(low_label_sid: &[u8]) -> Vec<u8> {
    let ace_size = 8 + low_label_sid.len();
    let acl_size = abi::ACL_HEADER_SIZE + ace_size;
    let mut acl = vec![0u8; acl_size];
    acl[0] = abi::ACL_REVISION;
    acl[2..4].copy_from_slice(&(acl_size as u16).to_le_bytes());
    acl[4..6].copy_from_slice(&1u16.to_le_bytes());
    let ace = abi::ACL_HEADER_SIZE;
    acl[ace] = abi::SYSTEM_MANDATORY_LABEL_ACE_TYPE;
    acl[ace + 1] = abi::SUB_CONTAINERS_AND_OBJECTS_INHERIT as u8;
    acl[ace + 2..ace + 4].copy_from_slice(&(ace_size as u16).to_le_bytes());
    acl[ace + 4..ace + 8].copy_from_slice(&abi::SYSTEM_MANDATORY_LABEL_NO_WRITE_UP.to_le_bytes());
    acl[ace + 8..ace + 8 + low_label_sid.len()].copy_from_slice(low_label_sid);
    acl
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sid(sub: u32) -> Vec<u8> {
        let mut sid = vec![1, 1, 0, 0, 0, 0, 0, 4];
        sid.extend(sub.to_le_bytes());
        sid
    }

    #[test]
    fn explicit_access_layout_matches_x64_abi() {
        let entry = build_explicit_access(0x1122334455667788, 1, 2, 3);
        assert_eq!(entry.len(), 48);
        assert_eq!(&entry[0..4], &2u32.to_le_bytes());
        assert_eq!(&entry[4..8], &1u32.to_le_bytes());
        assert_eq!(&entry[8..12], &3u32.to_le_bytes());
        assert_eq!(&entry[40..48], &0x1122334455667788u64.to_le_bytes());
    }

    #[test]
    fn low_label_acl_is_exactly_detected() {
        let low = sid(4096);
        let acl = low_label_acl_bytes(&low);
        assert!(has_exact_label(&acl, &low));
        assert!(!has_exact_label(&acl, &sid(4097)));
    }

    #[test]
    fn foreign_grant_detection_distinguishes_inline_sids() {
        let low = sid(4096);
        let other = sid(4097);
        let mut acl = low_label_acl_bytes(&other);
        acl[0] = abi::ACL_REVISION;
        acl[8] = abi::ACCESS_ALLOWED_ACE_TYPE;
        acl[8 + 4..8 + 8].copy_from_slice(&abi::GRANT_MASK.to_le_bytes());
        assert!(has_foreign_grant(&acl, &low));
        assert!(!has_foreign_grant(&acl, &other));
    }
}
