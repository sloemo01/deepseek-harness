//! Restricted-token construction with fail-closed Win32 checking.

use super::super::u108a::runner::AclMode;
use super::super::u108a::win32_abi as abi;
use super::super::u108a::{NativePtr, build_explicit_access};
use super::ffi::{
    AclError, AclResult, Win32Bindings, alloc_bytes, decode_ptr_at, decode_u32_at, encode_u64,
    is_null_ptr, throw_last_error, throw_win32,
};

/// Open the current process token with every right token restriction,
/// integrity adjustment, default-DACL mutation, and CreateProcessAsUser need.
pub fn open_current_process_token(api: &dyn Win32Bindings) -> AclResult<NativePtr> {
    let pid = std::process::id();
    let process_handle = api.open_process(abi::PROCESS_QUERY_INFORMATION, 0, pid);
    if is_null_ptr(process_handle) {
        return throw_last_error(api, "OpenProcess", Some(&format!("pid {pid}")));
    }

    let mut token_slot = 0;
    let opened = api.open_process_token(
        process_handle,
        abi::TOKEN_QUERY
            | abi::TOKEN_DUPLICATE
            | abi::TOKEN_ADJUST_DEFAULT
            | abi::TOKEN_ASSIGN_PRIMARY,
        &mut token_slot,
    );
    if opened == 0 {
        let win32_code = api.get_last_error();
        api.close_handle(process_handle);
        return throw_win32(
            api,
            "OpenProcessToken",
            win32_code,
            Some(format!("pid {pid}")),
        );
    }
    if api.close_handle(process_handle) == 0 {
        return throw_last_error(api, "CloseHandle", Some("OpenProcess process handle"));
    }
    if token_slot == 0 {
        return throw_win32(
            api,
            "OpenProcessToken",
            api.get_last_error(),
            Some("null token handle".to_owned()),
        );
    }
    Ok(token_slot)
}

/// Find and copy the token's logon session SID (`SE_GROUP_LOGON_ID`).
pub fn find_logon_sid(api: &dyn Win32Bindings, token: NativePtr) -> AclResult<NativePtr> {
    let mut needed = 0;
    // The first call is expected to fail with ERROR_INSUFFICIENT_BUFFER while
    // writing the required size. The oracle deliberately ignores that result.
    let _ = api.get_token_information(token, abi::TOKEN_GROUPS, None, &mut needed);
    if needed == 0 {
        return throw_last_error(api, "GetTokenInformation", Some("TokenGroups size query"));
    }
    if needed < abi::TOKEN_GROUPS_OFFSET as u32 {
        return throw_win32(
            api,
            "GetTokenInformation",
            api.get_last_error(),
            Some(format!("implausible TokenGroups size {needed}")),
        );
    }

    let mut groups = vec![0u8; needed as usize];
    if api.get_token_information(token, abi::TOKEN_GROUPS, Some(&mut groups), &mut needed) == 0 {
        return throw_last_error(api, "GetTokenInformation", Some("TokenGroups"));
    }
    let group_count = decode_u32_at(&groups, 0).unwrap_or(0);
    for index in 0..group_count as usize {
        let entry = abi::TOKEN_GROUPS_OFFSET + index * abi::SID_AND_ATTRIBUTES_SIZE;
        let sid_ptr = decode_ptr_at(&groups, entry);
        let attributes = decode_u32_at(&groups, entry + 8).unwrap_or(0);
        if sid_ptr.is_none() || attributes & abi::SE_GROUP_LOGON_ID != abi::SE_GROUP_LOGON_ID {
            continue;
        }
        let sid_ptr = sid_ptr.expect("checked above");
        let sid_length = api.get_length_sid(sid_ptr);
        if sid_length == 0 {
            return throw_last_error(
                api,
                "GetLengthSid",
                Some(&format!("logon SID group {index}")),
            );
        }
        let copy = alloc_bytes(api, sid_length as usize)?;
        if api.copy_sid(sid_length, copy, sid_ptr) == 0 {
            return throw_last_error(api, "CopySid", Some(&format!("logon SID group {index}")));
        }
        return Ok(copy);
    }
    Err(AclError::message(format!(
        "CreateRestrictedToken prerequisite failed: no logon SID found among {group_count} token groups"
    )))
}

/// Create one valid well-known SID in a 68-byte allocation.
pub fn make_well_known_sid(api: &dyn Win32Bindings, kind: u32) -> AclResult<NativePtr> {
    let sid = alloc_bytes(api, abi::SECURITY_MAX_SID_SIZE)?;
    let mut size = abi::SECURITY_MAX_SID_SIZE as u32;
    if api.create_well_known_sid(kind, sid, &mut size) == 0 {
        return throw_last_error(api, "CreateWellKnownSid", Some(&format!("type {kind}")));
    }
    if api.is_valid_sid(sid) == 0 {
        return throw_last_error(
            api,
            "IsValidSid",
            Some(&format!("CreateWellKnownSid type {kind}")),
        );
    }
    Ok(sid)
}

/// Merge one full-access allow ACE for a restricting SID into the token's
/// default DACL. Without it every newly-created anonymous pipe fails the
/// write-restricted pass-2 check.
pub fn set_token_default_dacl_grant(
    api: &dyn Win32Bindings,
    token: NativePtr,
    sid_ptr: NativePtr,
) -> AclResult<()> {
    let mut needed = 0;
    let _ = api.get_token_information(token, abi::TOKEN_DEFAULT_DACL, None, &mut needed);
    if needed == 0 {
        return throw_last_error(
            api,
            "GetTokenInformation",
            Some("TokenDefaultDacl size query"),
        );
    }
    let mut buffer = vec![0u8; needed as usize];
    if api.get_token_information(
        token,
        abi::TOKEN_DEFAULT_DACL,
        Some(&mut buffer),
        &mut needed,
    ) == 0
    {
        return throw_last_error(api, "GetTokenInformation", Some("TokenDefaultDacl"));
    }
    let Some(current_dacl) = decode_ptr_at(&buffer, 0) else {
        return Err(AclError::message(
            "setTokenDefaultDaclGrant: the token carries no default DACL to extend",
        ));
    };
    let mut new_dacl = 0;
    let entry = build_explicit_access(
        sid_ptr,
        abi::GRANT_ACCESS,
        abi::FILE_ALL_ACCESS,
        abi::SUB_CONTAINERS_AND_OBJECTS_INHERIT,
    );
    let result = api.set_entries_in_acl_w(1, &entry, Some(current_dacl), &mut new_dacl);
    if result != abi::ERROR_SUCCESS {
        return throw_win32(
            api,
            "SetEntriesInAclW",
            result,
            Some("default DACL merge".into()),
        );
    }
    if new_dacl == 0 {
        return throw_win32(
            api,
            "SetEntriesInAclW",
            result,
            Some("null merged default DACL".into()),
        );
    }
    let mut info = vec![0u8; 8];
    encode_u64(&mut info, new_dacl);
    if api.set_token_information(token, abi::TOKEN_DEFAULT_DACL, &info) == 0 {
        let win32_code = api.get_last_error();
        api.local_free(new_dacl);
        return throw_win32(
            api,
            "SetTokenInformation",
            win32_code,
            Some("TokenDefaultDacl".into()),
        );
    }
    api.local_free(new_dacl);
    Ok(())
}

/// Lower a restricted token to Low integrity (`S-1-16-4096`).
pub fn restrict_token_integrity(
    api: &dyn Win32Bindings,
    token: NativePtr,
    low_label_sid_ptr: NativePtr,
) -> AclResult<()> {
    let sid_length = api.get_length_sid(low_label_sid_ptr);
    if sid_length == 0 {
        return throw_last_error(api, "GetLengthSid", Some("Low integrity label SID"));
    }
    let mut info = vec![0u8; abi::TOKEN_MANDATORY_LABEL_SIZE + sid_length as usize];
    encode_u64(&mut info[..8], low_label_sid_ptr);
    info[8..12].copy_from_slice(&abi::SE_GROUP_INTEGRITY.to_le_bytes());
    if api.set_token_information(token, abi::TOKEN_INTEGRITY_LEVEL, &info) == 0 {
        return throw_last_error(
            api,
            "SetTokenInformation",
            Some("TokenIntegrityLevel (Low)"),
        );
    }
    Ok(())
}

/// Pack `SID_AND_ATTRIBUTES[count]` with zero attributes at the x64 16-byte stride.
pub fn build_restricting_sids(sids: &[NativePtr]) -> Vec<u8> {
    let mut buffer = vec![0u8; abi::SID_AND_ATTRIBUTES_SIZE * sids.len()];
    for (index, sid) in sids.iter().enumerate() {
        let offset = abi::SID_AND_ATTRIBUTES_SIZE * index;
        encode_u64(&mut buffer[offset..offset + 8], *sid);
    }
    buffer
}

/// Well-known SIDs entering every restricted token's restricting list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RestrictingSidSet {
    pub world: NativePtr,
}

/// Create the write-restricted token with the exact mode-selected list:
/// read-only `[logon, Everyone]`; workspace-write additionally carries every
/// distinct workspace/temp capability SID.
pub fn create_restricted_token(
    api: &dyn Win32Bindings,
    current_token: NativePtr,
    logon_sid: NativePtr,
    write_sids: &[NativePtr],
    known: RestrictingSidSet,
    mode: AclMode,
) -> AclResult<NativePtr> {
    let restricting = match mode {
        AclMode::ReadOnly => vec![logon_sid, known.world],
        AclMode::WorkspaceWrite => {
            if write_sids.is_empty() {
                return Err(AclError::message(
                    "createRestrictedToken: workspace-write restricting list requires at least one write SID",
                ));
            }
            let mut sids = vec![logon_sid, known.world];
            sids.extend_from_slice(write_sids);
            sids
        }
    };
    let packed = build_restricting_sids(&restricting);
    let count = packed.len() / abi::SID_AND_ATTRIBUTES_SIZE;
    let mut token_slot = 0;
    let created = api.create_restricted_token(
        current_token,
        abi::DISABLE_MAX_PRIVILEGE | abi::WRITE_RESTRICTED,
        0,
        0,
        count as u32,
        &packed,
        &mut token_slot,
    );
    if created == 0 {
        return throw_last_error(
            api,
            "CreateRestrictedToken",
            Some(&format!("restricting SIDs: {count}")),
        );
    }
    if token_slot == 0 {
        return throw_win32(
            api,
            "CreateRestrictedToken",
            api.get_last_error(),
            Some("null token handle".to_owned()),
        );
    }
    Ok(token_slot)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restricting_sid_packing_uses_sixteen_byte_stride_and_zero_attributes() {
        let packed = build_restricting_sids(&[0x1122, 0x3344]);
        assert_eq!(packed.len(), 32);
        assert_eq!(&packed[..8], &0x1122u64.to_le_bytes());
        assert_eq!(&packed[8..16], &[0; 8]);
        assert_eq!(&packed[16..24], &0x3344u64.to_le_bytes());
    }
}
