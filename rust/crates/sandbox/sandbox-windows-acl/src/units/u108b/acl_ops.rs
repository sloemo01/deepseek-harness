//! Checked read-merge-write ACL operations.
//!
//! This is the operation-sequencing layer of `acl.ts`: every Win32 result is
//! checked in the same order, allocation ownership follows the security
//! descriptor contract, and grant/revoke are serialized by the per-path lock.

use super::super::u108a::win32_abi as abi;
use super::super::u108a::{
    NativePtr, build_explicit_access, build_grant_entries, build_revoke_entry, has_foreign_grant,
    lock_file_path,
};
use super::ffi::{
    AclError, AclResult, Win32Bindings, alloc_overlapped, is_invalid_handle, is_null_ptr,
    throw_last_error, throw_win32,
};
use std::fs;
use std::path::Path;

/// Read the directory's current explicit DACL and mandatory label.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CurrentSecurity {
    pub old_acl: Option<NativePtr>,
    pub label_acl: Option<NativePtr>,
    pub descriptor: Option<NativePtr>,
}

pub fn read_current_security(api: &dyn Win32Bindings, path: &str) -> AclResult<CurrentSecurity> {
    let mut owner = 0;
    let mut group = 0;
    let mut dacl = 0;
    let mut sacl = 0;
    let mut descriptor = 0;
    let read_result = api.get_named_security_info_w(
        path,
        abi::SE_FILE_OBJECT,
        abi::DACL_SECURITY_INFORMATION | abi::LABEL_SECURITY_INFORMATION,
        &mut owner,
        &mut group,
        &mut dacl,
        &mut sacl,
        &mut descriptor,
    );
    if read_result != abi::ERROR_SUCCESS {
        return throw_win32(
            api,
            "GetNamedSecurityInfoW",
            read_result,
            Some(path.to_owned()),
        );
    }
    Ok(CurrentSecurity {
        old_acl: (dacl != 0).then_some(dacl),
        label_acl: (sacl != 0).then_some(sacl),
        descriptor: (descriptor != 0).then_some(descriptor),
    })
}

/// Run `action` holding the per-path exclusive byte-range lock.
///
/// Open/lock/unlock/close failures fail closed. Cleanup on the action-failure
/// path is best-effort so it cannot mask the action's original error.
pub fn with_path_lock<T>(
    api: &dyn Win32Bindings,
    path: &str,
    action: impl FnOnce() -> AclResult<T>,
) -> AclResult<T> {
    let temp = super::ffi::get_temp_path(api)?;
    let lock_path = lock_file_path(Path::new(&temp), path);
    if let Some(parent) = lock_path.parent() {
        fs::create_dir_all(parent)?;
    }
    let lock_path_string = lock_path.to_string_lossy().into_owned();
    let handle = api.create_file_w(
        &lock_path_string,
        abi::GENERIC_READ | abi::GENERIC_WRITE,
        abi::FILE_SHARE_READ | abi::FILE_SHARE_WRITE,
        abi::OPEN_ALWAYS,
        0,
    );
    if is_invalid_handle(Some(handle)) {
        return throw_last_error(api, "CreateFileW", Some(&lock_path_string));
    }
    let overlapped = alloc_overlapped();
    if api.lock_file_ex(handle, abi::LOCKFILE_EXCLUSIVE_LOCK, 1, 0, &overlapped) == 0 {
        let win32_code = api.get_last_error();
        api.close_handle(handle);
        return throw_win32(api, "LockFileEx", win32_code, Some(lock_path_string));
    }

    let result = match action() {
        Err(error) => {
            api.unlock_file_ex(handle, 1, 0, &overlapped);
            api.close_handle(handle);
            return Err(error);
        }
        Ok(value) => value,
    };
    if api.unlock_file_ex(handle, 1, 0, &overlapped) == 0 {
        let win32_code = api.get_last_error();
        api.close_handle(handle);
        return throw_win32(api, "UnlockFileEx", win32_code, Some(lock_path_string));
    }
    if api.close_handle(handle) == 0 {
        return throw_last_error(
            api,
            "CloseHandle",
            Some(&format!("lock file {lock_path_string}")),
        );
    }
    Ok(result)
}

/// Build the Low mandatory label applied with every write grant.
pub fn build_low_label_acl(
    api: &dyn Win32Bindings,
    low_label_sid_ptr: NativePtr,
) -> AclResult<NativePtr> {
    let sid_length = api.get_length_sid(low_label_sid_ptr);
    if sid_length == 0 {
        return throw_last_error(api, "GetLengthSid", Some("Low mandatory label SID"));
    }
    let acl_length = abi::ACL_HEADER_SIZE + abi::MANDATORY_ACE_OVERHEAD + sid_length as usize;
    let acl = api.local_alloc(abi::LPTR, acl_length);
    if is_null_ptr(acl) {
        return throw_last_error(api, "LocalAlloc", Some("Low mandatory label ACL"));
    }
    if api.initialize_acl(acl, acl_length as u32, u32::from(abi::ACL_REVISION)) == 0 {
        let win32_code = api.get_last_error();
        api.local_free(acl);
        return throw_win32(
            api,
            "InitializeAcl",
            win32_code,
            Some("Low mandatory label ACL".to_owned()),
        );
    }
    if api.add_mandatory_ace(
        acl,
        u32::from(abi::ACL_REVISION),
        abi::SUB_CONTAINERS_AND_OBJECTS_INHERIT,
        abi::SYSTEM_MANDATORY_LABEL_NO_WRITE_UP,
        low_label_sid_ptr,
    ) == 0
    {
        let win32_code = api.get_last_error();
        api.local_free(acl);
        return throw_win32(
            api,
            "AddMandatoryAce",
            win32_code,
            Some("Low mandatory label ACL".to_owned()),
        );
    }
    Ok(acl)
}

fn read_acl(api: &dyn Win32Bindings, acl: NativePtr) -> Option<Vec<u8>> {
    let header = api.read_memory(acl, 0, abi::ACL_HEADER_SIZE)?;
    let size = super::ffi::decode_u16_at(&header, 2)? as usize;
    if size < abi::ACL_HEADER_SIZE || size > 1_048_576 {
        return None;
    }
    api.read_memory(acl, 0, size)
}

fn has_exact_native_entry(
    api: &dyn Win32Bindings,
    acl: NativePtr,
    ace_type: u8,
    inheritance: u8,
    mask: u32,
    sid_ptr: NativePtr,
) -> bool {
    let Some(acl_bytes) = read_acl(api, acl) else {
        return false;
    };
    let Some(sid_len) = api.get_length_sid(sid_ptr).checked_mul(1) else {
        return false;
    };
    if sid_len == 0 {
        return false;
    }
    let Some(sid) = api.read_memory(sid_ptr, 0, sid_len as usize) else {
        return false;
    };
    super::super::u108a::has_exact_entry(&acl_bytes, ace_type, inheritance, mask, &sid)
}

pub fn has_exact_native_grant(
    api: &dyn Win32Bindings,
    old_acl: NativePtr,
    sid_ptr: NativePtr,
) -> bool {
    has_exact_native_entry(
        api,
        old_acl,
        abi::ACCESS_ALLOWED_ACE_TYPE,
        abi::SUB_CONTAINERS_AND_OBJECTS_INHERIT as u8,
        abi::GRANT_MASK,
        sid_ptr,
    )
}

pub fn has_exact_native_deny(
    api: &dyn Win32Bindings,
    old_acl: NativePtr,
    world_sid_ptr: NativePtr,
) -> bool {
    has_exact_native_entry(
        api,
        old_acl,
        abi::ACCESS_DENIED_ACE_TYPE,
        abi::CONTAINER_INHERIT_ACE as u8,
        abi::FILE_DELETE_CHILD,
        world_sid_ptr,
    )
}

pub fn has_exact_native_label(
    api: &dyn Win32Bindings,
    label_acl: NativePtr,
    low_label_sid_ptr: NativePtr,
) -> bool {
    has_exact_native_entry(
        api,
        label_acl,
        abi::SYSTEM_MANDATORY_LABEL_ACE_TYPE,
        abi::SUB_CONTAINERS_AND_OBJECTS_INHERIT as u8,
        abi::SYSTEM_MANDATORY_LABEL_NO_WRITE_UP,
        low_label_sid_ptr,
    )
}

pub fn has_foreign_native_grant(
    api: &dyn Win32Bindings,
    old_acl: NativePtr,
    sid_ptr: NativePtr,
) -> bool {
    let Some(acl) = read_acl(api, old_acl) else {
        return false;
    };
    let len = api.get_length_sid(sid_ptr);
    if len == 0 {
        return false;
    }
    let Some(sid) = api.read_memory(sid_ptr, 0, len as usize) else {
        return false;
    };
    has_foreign_grant(&acl, &sid)
}

/// The mandatory-label half of an apply.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LabelEdit {
    Apply { acl: NativePtr },
    Clear,
    Keep,
}

fn local_free_checked(api: &dyn Win32Bindings, ptr: NativePtr, label: &str) -> AclResult<()> {
    let freed = api.local_free(ptr);
    if !is_null_ptr(freed) {
        return throw_last_error(api, "LocalFree", Some(label));
    }
    Ok(())
}

/// Shared tail of grant/revoke: merge entries, release the descriptor before
/// applying, then apply DACL and mandatory-label state in one call.
pub fn merge_and_apply(
    api: &dyn Win32Bindings,
    path: &str,
    entries: &[u8],
    old_acl: Option<NativePtr>,
    label_edit: LabelEdit,
    descriptor: Option<NativePtr>,
    label: &str,
) -> AclResult<()> {
    let mut new_acl_slot = 0;
    let count = entries.len() / abi::EXPLICIT_ACCESS_W_SIZE;
    let merge_result = api.set_entries_in_acl_w(count as u32, entries, old_acl, &mut new_acl_slot);
    if merge_result != abi::ERROR_SUCCESS {
        if let Some(descriptor) = descriptor {
            api.local_free(descriptor);
        }
        if let LabelEdit::Apply { acl } = label_edit {
            api.local_free(acl);
        }
        return throw_win32(
            api,
            "SetEntriesInAclW",
            merge_result,
            Some(format!("{label}({path})")),
        );
    }
    if new_acl_slot == 0 {
        if let Some(descriptor) = descriptor {
            api.local_free(descriptor);
        }
        if let LabelEdit::Apply { acl } = label_edit {
            api.local_free(acl);
        }
        return throw_win32(
            api,
            "SetEntriesInAclW",
            api.get_last_error(),
            Some(format!("{label}({path}): null new ACL")),
        );
    }

    let freed_descriptor = descriptor.map(|ptr| api.local_free(ptr));
    let apply_result = api.set_named_security_info_w(
        path,
        abi::SE_FILE_OBJECT,
        if label_edit == LabelEdit::Keep {
            abi::DACL_SECURITY_INFORMATION
        } else {
            abi::DACL_SECURITY_INFORMATION | abi::LABEL_SECURITY_INFORMATION
        },
        Some(new_acl_slot),
        match label_edit {
            LabelEdit::Apply { acl } => Some(acl),
            LabelEdit::Clear | LabelEdit::Keep => None,
        },
    );
    let freed_new = api.local_free(new_acl_slot);
    let freed_label = match label_edit {
        LabelEdit::Apply { acl } => Some(api.local_free(acl)),
        LabelEdit::Clear | LabelEdit::Keep => None,
    };
    if apply_result != abi::ERROR_SUCCESS {
        return throw_win32(
            api,
            "SetNamedSecurityInfoW",
            apply_result,
            Some(format!("{label}({path})")),
        );
    }
    if let Some(freed) = freed_descriptor {
        if !is_null_ptr(freed) {
            return throw_last_error(
                api,
                "LocalFree",
                Some(&format!("{label}({path}) descriptor")),
            );
        }
    }
    if !is_null_ptr(freed_new) {
        return throw_last_error(api, "LocalFree", Some(&format!("{label}({path}) new ACL")));
    }
    if let Some(freed) = freed_label {
        if !is_null_ptr(freed) {
            return throw_last_error(
                api,
                "LocalFree",
                Some(&format!("{label}({path}) label ACL")),
            );
        }
    }
    Ok(())
}

/// Grant write/delete authority to the capability SID, deny the ambient
/// delete-child right to Everyone, and apply the inheritable Low label.
pub fn grant_write(
    api: &dyn Win32Bindings,
    path: &str,
    sid_ptr: NativePtr,
    low_label_sid_ptr: NativePtr,
    world_sid_ptr: NativePtr,
) -> AclResult<()> {
    with_path_lock(api, path, || {
        let security = read_current_security(api, path)?;
        if let (Some(old_acl), Some(label_acl)) = (security.old_acl, security.label_acl) {
            if has_exact_native_grant(api, old_acl, sid_ptr)
                && has_exact_native_deny(api, old_acl, world_sid_ptr)
                && has_exact_native_label(api, label_acl, low_label_sid_ptr)
            {
                if let Some(descriptor) = security.descriptor {
                    local_free_checked(api, descriptor, &format!("grantWrite({path}) descriptor"))?;
                }
                return Ok(());
            }
        }
        let label = match build_low_label_acl(api, low_label_sid_ptr) {
            Ok(label) => label,
            Err(error) => {
                if let Some(descriptor) = security.descriptor {
                    api.local_free(descriptor);
                }
                return Err(error);
            }
        };
        merge_and_apply(
            api,
            path,
            &build_grant_entries(sid_ptr, world_sid_ptr),
            security.old_acl,
            LabelEdit::Apply { acl: label },
            security.descriptor,
            "grantWrite",
        )
    })
}

/// Remove every ACE for the capability SID. Returns false when the directory
/// carries no explicit DACL at all.
pub fn revoke_write(api: &dyn Win32Bindings, path: &str, sid_ptr: NativePtr) -> AclResult<bool> {
    with_path_lock(api, path, || {
        let security = read_current_security(api, path)?;
        let Some(old_acl) = security.old_acl else {
            if let Some(descriptor) = security.descriptor {
                local_free_checked(api, descriptor, &format!("revokeWrite({path}) descriptor"))?;
            }
            return Ok(false);
        };
        let label_edit = if has_foreign_native_grant(api, old_acl, sid_ptr) {
            LabelEdit::Keep
        } else {
            LabelEdit::Clear
        };
        merge_and_apply(
            api,
            path,
            &build_revoke_entry(sid_ptr),
            Some(old_acl),
            label_edit,
            security.descriptor,
            "revokeWrite",
        )?;
        Ok(true)
    })
}

/// Build one explicit-access byte record (re-exported here as the operational
/// ACL API surface, while the byte layout itself remains owned by u108a).
pub fn explicit_access_bytes(
    sid_ptr: NativePtr,
    mode: u32,
    permissions: u32,
    inheritance: u32,
) -> [u8; abi::EXPLICIT_ACCESS_W_SIZE] {
    build_explicit_access(sid_ptr, mode, permissions, inheritance)
}

impl From<AclError> for String {
    fn from(value: AclError) -> Self {
        value.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::u108a::{has_exact_deny, has_exact_grant, has_exact_label};
    use super::*;
    use std::cell::RefCell;
    use std::collections::HashMap;

    #[derive(Default)]
    struct MemoryAclBackend {
        memory: RefCell<HashMap<NativePtr, Vec<u8>>>,
        next: RefCell<NativePtr>,
        dacls: RefCell<HashMap<String, Vec<u8>>>,
        labels: RefCell<HashMap<String, Vec<u8>>>,
        set_named_calls: RefCell<usize>,
    }

    impl MemoryAclBackend {
        fn allocate(&self, bytes: Vec<u8>) -> NativePtr {
            let mut next = self.next.borrow_mut();
            if *next == 0 {
                *next = 0x1000;
            }
            let ptr = *next;
            *next += 0x1000;
            self.memory.borrow_mut().insert(ptr, bytes);
            ptr
        }

        fn write_memory(&self, ptr: NativePtr, bytes: Vec<u8>) {
            self.memory.borrow_mut().insert(ptr, bytes);
        }

        fn sid(&self, marker: u32) -> NativePtr {
            let mut bytes = vec![1, 1, 0, 0, 0, 0, 0, 5];
            bytes.extend_from_slice(&marker.to_le_bytes());
            self.allocate(bytes)
        }

        fn acl_bytes(&self, ptr: NativePtr) -> Vec<u8> {
            let memory = self.memory.borrow();
            let bytes = memory.get(&ptr).unwrap();
            let size = u16::from_le_bytes(bytes[2..4].try_into().unwrap()) as usize;
            bytes[..size].to_vec()
        }

        fn parse_aces(bytes: &[u8]) -> Vec<(u8, u8, u32, Vec<u8>)> {
            if bytes.len() < 8 {
                return Vec::new();
            }
            let size = u16::from_le_bytes(bytes[2..4].try_into().unwrap()) as usize;
            let count = u16::from_le_bytes(bytes[4..6].try_into().unwrap()) as usize;
            let mut offset = 8;
            let mut out = Vec::new();
            for _ in 0..count {
                if offset + 8 > size || offset + 8 > bytes.len() {
                    break;
                }
                let ace_size =
                    u16::from_le_bytes(bytes[offset + 2..offset + 4].try_into().unwrap()) as usize;
                let sid_count = bytes[offset + 9] as usize;
                let sid_len = 8 + sid_count * 4;
                out.push((
                    bytes[offset],
                    bytes[offset + 1],
                    u32::from_le_bytes(bytes[offset + 4..offset + 8].try_into().unwrap()),
                    bytes[offset + 8..offset + 8 + sid_len].to_vec(),
                ));
                offset += ace_size;
            }
            out
        }

        fn build_acl(aces: &[(u8, u8, u32, Vec<u8>)]) -> Vec<u8> {
            let size = 8 + aces
                .iter()
                .map(|(_, _, _, sid)| 8 + sid.len())
                .sum::<usize>();
            let mut bytes = vec![0u8; size];
            bytes[0] = abi::ACL_REVISION;
            bytes[2..4].copy_from_slice(&(size as u16).to_le_bytes());
            bytes[4..6].copy_from_slice(&(aces.len() as u16).to_le_bytes());
            let mut offset = 8;
            for (kind, flags, mask, sid) in aces {
                let ace_size = 8 + sid.len();
                bytes[offset] = *kind;
                bytes[offset + 1] = *flags;
                bytes[offset + 2..offset + 4].copy_from_slice(&(ace_size as u16).to_le_bytes());
                bytes[offset + 4..offset + 8].copy_from_slice(&mask.to_le_bytes());
                bytes[offset + 8..offset + 8 + sid.len()].copy_from_slice(sid);
                offset += ace_size;
            }
            bytes
        }
    }

    impl Win32Bindings for MemoryAclBackend {
        fn get_last_error(&self) -> u32 {
            0
        }
        fn close_handle(&self, _handle: NativePtr) -> i32 {
            1
        }
        fn open_process(&self, _desired_access: u32, _inherit_handle: i32, _pid: u32) -> NativePtr {
            0
        }
        fn open_process_token(
            &self,
            _process: NativePtr,
            _desired_access: u32,
            _token_handle: &mut NativePtr,
        ) -> i32 {
            0
        }
        fn local_alloc(&self, _flags: u32, bytes: usize) -> NativePtr {
            self.allocate(vec![0; bytes])
        }
        fn local_free(&self, _memory: NativePtr) -> NativePtr {
            0
        }
        fn read_memory(&self, ptr: NativePtr, offset: usize, len: usize) -> Option<Vec<u8>> {
            self.memory
                .borrow()
                .get(&ptr)?
                .get(offset..offset + len)
                .map(<[u8]>::to_vec)
        }
        fn convert_string_sid_to_sid_w(&self, _string_sid: &str, _sid: &mut NativePtr) -> i32 {
            0
        }
        fn create_well_known_sid(&self, _kind: u32, _sid: NativePtr, _size: &mut u32) -> i32 {
            0
        }
        fn is_valid_sid(&self, _sid: NativePtr) -> i32 {
            1
        }
        fn get_length_sid(&self, sid: NativePtr) -> u32 {
            let memory = self.memory.borrow();
            let Some(bytes) = memory.get(&sid) else {
                return 0;
            };
            8 + u32::from(bytes.get(1).copied().unwrap_or(0)) * 4
        }
        fn copy_sid(&self, length: u32, destination: NativePtr, source: NativePtr) -> i32 {
            let mut memory = self.memory.borrow_mut();
            let Some(source_bytes) = memory.get(&source).cloned() else {
                return 0;
            };
            let Some(destination_bytes) = memory.get_mut(&destination) else {
                return 0;
            };
            destination_bytes[..length as usize].copy_from_slice(&source_bytes[..length as usize]);
            1
        }
        fn get_token_information(
            &self,
            _token: NativePtr,
            _class: u32,
            _info: Option<&mut [u8]>,
            _needed: &mut u32,
        ) -> i32 {
            0
        }
        fn set_token_information(&self, _token: NativePtr, _class: u32, _info: &[u8]) -> i32 {
            0
        }
        fn create_restricted_token(
            &self,
            _existing: NativePtr,
            _flags: u32,
            _disable_count: u32,
            _delete_privilege_count: u32,
            _restrict_count: u32,
            _restricting_sids: &[u8],
            _new_token: &mut NativePtr,
        ) -> i32 {
            0
        }
        fn set_entries_in_acl_w(
            &self,
            count: u32,
            entries: &[u8],
            old_acl: Option<NativePtr>,
            new_acl: &mut NativePtr,
        ) -> u32 {
            let mut aces = old_acl
                .map(|ptr| Self::parse_aces(&self.acl_bytes(ptr)))
                .unwrap_or_default();
            for index in 0..count as usize {
                let at = index * abi::EXPLICIT_ACCESS_W_SIZE;
                let mask = u32::from_le_bytes(entries[at..at + 4].try_into().unwrap());
                let mode = u32::from_le_bytes(entries[at + 4..at + 8].try_into().unwrap());
                let inheritance =
                    u32::from_le_bytes(entries[at + 8..at + 12].try_into().unwrap()) as u8;
                let sid_ptr = u64::from_le_bytes(entries[at + 40..at + 48].try_into().unwrap());
                let sid_len = self.get_length_sid(sid_ptr) as usize;
                let sid = self.memory.borrow().get(&sid_ptr).unwrap()[..sid_len].to_vec();
                if mode == abi::REVOKE_ACCESS {
                    aces.retain(|(_, _, _, existing)| *existing != sid);
                } else {
                    let kind = if mode == abi::DENY_ACCESS {
                        abi::ACCESS_DENIED_ACE_TYPE
                    } else {
                        abi::ACCESS_ALLOWED_ACE_TYPE
                    };
                    aces.push((kind, inheritance, mask, sid));
                }
            }
            *new_acl = self.allocate(Self::build_acl(&aces));
            abi::ERROR_SUCCESS
        }
        fn initialize_acl(&self, acl: NativePtr, length: u32, revision: u32) -> i32 {
            let mut bytes = vec![0u8; length as usize];
            bytes[0] = revision as u8;
            bytes[2..4].copy_from_slice(&(length as u16).to_le_bytes());
            self.write_memory(acl, bytes);
            1
        }
        fn add_mandatory_ace(
            &self,
            acl: NativePtr,
            _revision: u32,
            ace_flags: u32,
            policy: u32,
            sid: NativePtr,
        ) -> i32 {
            let sid_len = self.get_length_sid(sid) as usize;
            let sid_bytes = self.memory.borrow().get(&sid).unwrap()[..sid_len].to_vec();
            let ace = (
                abi::SYSTEM_MANDATORY_LABEL_ACE_TYPE,
                ace_flags as u8,
                policy,
                sid_bytes,
            );
            self.write_memory(acl, Self::build_acl(&[ace]));
            1
        }
        fn set_named_security_info_w(
            &self,
            path: &str,
            _object_type: u32,
            information: u32,
            dacl: Option<NativePtr>,
            sacl: Option<NativePtr>,
        ) -> u32 {
            *self.set_named_calls.borrow_mut() += 1;
            if let Some(dacl) = dacl {
                self.dacls
                    .borrow_mut()
                    .insert(path.to_owned(), self.acl_bytes(dacl));
            }
            if information & abi::LABEL_SECURITY_INFORMATION != 0 {
                if let Some(sacl) = sacl {
                    self.labels
                        .borrow_mut()
                        .insert(path.to_owned(), self.acl_bytes(sacl));
                } else {
                    self.labels.borrow_mut().remove(path);
                }
            }
            abi::ERROR_SUCCESS
        }
        fn get_named_security_info_w(
            &self,
            path: &str,
            _object_type: u32,
            _information: u32,
            owner: &mut NativePtr,
            group: &mut NativePtr,
            dacl: &mut NativePtr,
            sacl: &mut NativePtr,
            descriptor: &mut NativePtr,
        ) -> u32 {
            *owner = 0;
            *group = 0;
            *dacl = self
                .dacls
                .borrow()
                .get(path)
                .map(|bytes| self.allocate(bytes.clone()))
                .unwrap_or(0);
            *sacl = self
                .labels
                .borrow()
                .get(path)
                .map(|bytes| self.allocate(bytes.clone()))
                .unwrap_or(0);
            *descriptor = self.allocate(vec![1]);
            abi::ERROR_SUCCESS
        }
        fn get_temp_path_w(&self, buffer: &mut [u16]) -> u32 {
            let temp = std::env::temp_dir()
                .to_string_lossy()
                .encode_utf16()
                .collect::<Vec<_>>();
            let len = temp.len().min(buffer.len());
            buffer[..len].copy_from_slice(&temp[..len]);
            len as u32
        }
        fn set_environment_variable_w(&self, _name: &str, _value: &str) -> i32 {
            1
        }
        fn set_console_ctrl_handler_null(&self, _add: i32) -> i32 {
            1
        }
        fn create_file_w(
            &self,
            _file_name: &str,
            _desired_access: u32,
            _share_mode: u32,
            _creation_disposition: u32,
            _flags_and_attributes: u32,
        ) -> NativePtr {
            7
        }
        fn lock_file_ex(
            &self,
            _file: NativePtr,
            _flags: u32,
            _bytes_low: u32,
            _bytes_high: u32,
            _overlapped: &[u8; 32],
        ) -> i32 {
            1
        }
        fn unlock_file_ex(
            &self,
            _file: NativePtr,
            _bytes_low: u32,
            _bytes_high: u32,
            _overlapped: &[u8; 32],
        ) -> i32 {
            1
        }
    }

    fn sid_bytes(api: &MemoryAclBackend, sid: NativePtr) -> Vec<u8> {
        let len = api.get_length_sid(sid) as usize;
        api.memory.borrow().get(&sid).unwrap()[..len].to_vec()
    }

    #[test]
    fn grant_is_idempotent_and_revoke_clears_unshared_label() {
        let api = MemoryAclBackend::default();
        let capability = api.sid(10);
        let low = api.sid(20);
        let world = api.sid(30);
        grant_write(&api, r"C:\workspace", capability, low, world).unwrap();
        assert_eq!(*api.set_named_calls.borrow(), 1);
        let dacl = api.dacls.borrow().get(r"C:\workspace").unwrap().clone();
        let label = api.labels.borrow().get(r"C:\workspace").unwrap().clone();
        assert!(has_exact_grant(&dacl, &sid_bytes(&api, capability)));
        assert!(has_exact_deny(&dacl, &sid_bytes(&api, world)));
        assert!(has_exact_label(&label, &sid_bytes(&api, low)));

        grant_write(&api, r"C:\workspace", capability, low, world).unwrap();
        assert_eq!(
            *api.set_named_calls.borrow(),
            1,
            "exact ACE+deny+label skips propagation"
        );

        assert!(revoke_write(&api, r"C:\workspace", capability).unwrap());
        let dacl = api.dacls.borrow().get(r"C:\workspace").unwrap().clone();
        assert!(!has_exact_grant(&dacl, &sid_bytes(&api, capability)));
        assert!(!api.labels.borrow().contains_key(r"C:\workspace"));
    }

    #[test]
    fn revoke_keeps_shared_low_label_while_foreign_capability_grant_remains() {
        let api = MemoryAclBackend::default();
        let first = api.sid(10);
        let second = api.sid(11);
        let low = api.sid(20);
        let world = api.sid(30);
        grant_write(&api, r"C:\shared", first, low, world).unwrap();
        grant_write(&api, r"C:\shared", second, low, world).unwrap();

        assert!(revoke_write(&api, r"C:\shared", first).unwrap());
        assert!(api.labels.borrow().contains_key(r"C:\shared"));
        assert!(revoke_write(&api, r"C:\shared", second).unwrap());
        assert!(!api.labels.borrow().contains_key(r"C:\shared"));
    }
}
