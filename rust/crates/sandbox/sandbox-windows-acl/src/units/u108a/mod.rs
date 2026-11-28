//! Migration unit `u108a` for `packages/sandbox/sandbox-windows-acl`.
//!
//! Native Rust implementation of the Windows ACL sandbox's security-sensitive
//! portable decision layer: exact Win32 constants and byte layouts, workspace
//! and temp capability SID derivation, canonical capability-boundary checks,
//! runner argv/mode validation, restricting-list selection, and grant lifetime
//! accounting. Win32 token creation, DACL mutation, and process launch attach
//! through the platform FFI boundary during integration; those paths remain
//! fail-closed and never spawn unrestricted when bindings are unavailable.

pub mod acl_bytes;
pub mod grant;
pub mod path_boundary;
pub mod runner;
pub mod win32_abi;
pub mod workspace_sid;

pub use acl_bytes::{
    NativePtr, build_explicit_access, build_grant_entries, build_revoke_entry, has_exact_deny,
    has_exact_entry, has_exact_grant, has_exact_label, has_foreign_grant, lock_file_path,
    low_label_acl_bytes, same_sid_at,
};
pub use grant::{
    CleanupReport, GrantPaths, KeepAliveSid, RestrictingSidPlan, restricting_sid_plan, revoke_all,
};
pub use path_boundary::{
    assert_private_temp_disjoint, assert_temp_root_outside_workspace, canonical_contains,
    canonicalized_contains, is_temp_root_inside_workspace,
};
pub use runner::{
    AclMode, ParsedArgs, RUNNER_FAILURE_EXIT, RUNNER_SIGNATURE, parse_args, require_directory,
    restricting_list_includes_capabilities, seam_managed_sids, standalone_temp_sid,
    verify_workspace_sid,
};
pub use workspace_sid::{temp_write_sid, workspace_write_sid};
