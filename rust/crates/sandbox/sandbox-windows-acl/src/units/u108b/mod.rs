//! Migration unit `u108b` for `packages/sandbox/sandbox-windows-acl`.
//!
//! Operational ACL/token layer: the checked Win32 binding facade, exact
//! read-merge-write DACL/label sequencing, per-path lock discipline, token
//! construction, default-DACL repair, integrity lowering, and restricted-token
//! list packing. Portable sequencing is tested off Windows; the native backend
//! implements the facade without relaxing the fail-closed contract.

pub mod acl_ops;
pub mod ffi;
pub mod token_ops;

#[cfg(windows)]
pub mod windows_backend;

pub use acl_ops::{
    CurrentSecurity, LabelEdit, build_low_label_acl, explicit_access_bytes, grant_write,
    has_exact_native_deny, has_exact_native_grant, has_exact_native_label,
    has_foreign_native_grant, merge_and_apply, read_current_security, revoke_write, with_path_lock,
};
pub use ffi::{
    AclError, AclResult, ERROR_INSUFFICIENT_BUFFER, Win32Bindings, Win32Error, alloc_bytes,
    alloc_overlapped, decode_ptr_at, decode_u16_at, decode_u32_at, decode_u64_at, encode_u32,
    encode_u64, get_temp_path, is_invalid_handle, is_null_ptr, same_sid_at, same_sid_bytes_at,
    throw_last_error, throw_last_error_value, throw_win32, win32_error,
};
pub use token_ops::{
    RestrictingSidSet, build_restricting_sids, create_restricted_token, find_logon_sid,
    make_well_known_sid, open_current_process_token, restrict_token_integrity,
    set_token_default_dacl_grant,
};
