//! ACL/token Win32 binding facade and portable pointer/byte helpers.
//!
//! The TypeScript implementation reaches these APIs through Koffi and the
//! shared `dsh-win32-process` binding table. Rust keeps the same checked-call
//! contract behind this narrow trait: it is the integration seam a native
//! Windows backend implements, while the security-sensitive sequencing in
//! `acl_ops` and `token_ops` remains portable and testable.

use super::super::u108a::NativePtr;
use super::super::u108a::win32_abi as abi;
use std::error::Error;
use std::fmt::{Display, Formatter};

pub const ERROR_INSUFFICIENT_BUFFER: u32 = 122;

/// Error type of this crate's portable ACL/token operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AclError {
    Win32(Win32Error),
    Message(String),
    Aggregate {
        message: String,
        failures: Vec<String>,
    },
    Io(String),
}

impl AclError {
    pub fn message(message: impl Into<String>) -> Self {
        Self::Message(message.into())
    }
}

impl Display for AclError {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Win32(error) => Display::fmt(error, f),
            Self::Message(message) => f.write_str(message),
            // TypeScript AggregateError.message is exactly the constructor's
            // summary string; the contained failures are inspectable but are
            // not concatenated into `.message` (the runner prints `.message`).
            Self::Aggregate { message, .. } => f.write_str(message),
            Self::Io(message) => f.write_str(message),
        }
    }
}

impl Error for AclError {}

impl From<Win32Error> for AclError {
    fn from(value: Win32Error) -> Self {
        Self::Win32(value)
    }
}

impl From<std::io::Error> for AclError {
    fn from(value: std::io::Error) -> Self {
        Self::Io(value.to_string())
    }
}

pub type AclResult<T> = Result<T, AclError>;

/// Win32 call failure with the exact API name and error code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Win32Error {
    pub api: String,
    pub win32_code: u32,
    detail: Option<String>,
}

impl Win32Error {
    pub fn new(api: impl Into<String>, win32_code: u32, detail: Option<String>) -> Self {
        Self {
            api: api.into(),
            win32_code,
            detail,
        }
    }

    pub fn detail(&self) -> Option<&str> {
        self.detail.as_deref()
    }
}

impl Display for Win32Error {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} failed (Win32 {})", self.api, self.win32_code)?;
        if let Some(detail) = &self.detail {
            write!(f, ": {detail}")?;
        }
        Ok(())
    }
}

impl Error for Win32Error {}

/// Checked low-level operations required by the ACL/token sandbox.
///
/// Integer results deliberately mirror Win32/Koffi rather than collapsing into
/// `Result`: the oracle captures `GetLastError` before best-effort cleanup on
/// several paths, and preserving zero/non-zero outcomes preserves that order.
/// Pointer output parameters live in Rust stack slots (`&mut u64`) rather than
/// Koffi allocations; their ownership semantics are unchanged.
pub trait Win32Bindings {
    fn get_last_error(&self) -> u32;
    /// System message for a Win32 code, without the trailing newline. Backends
    /// that cannot query `FormatMessageW` return an empty string, matching the
    /// TypeScript fallback.
    fn error_text(&self, _win32_code: u32) -> String {
        String::new()
    }

    fn close_handle(&self, handle: NativePtr) -> i32;
    fn open_process(&self, desired_access: u32, inherit_handle: i32, pid: u32) -> NativePtr;
    fn open_process_token(
        &self,
        process: NativePtr,
        desired_access: u32,
        token_handle: &mut NativePtr,
    ) -> i32;

    fn local_alloc(&self, flags: u32, bytes: usize) -> NativePtr;
    fn local_free(&self, memory: NativePtr) -> NativePtr;
    /// Read bytes owned by the Win32 backend. Returns `None` when the pointer
    /// is not readable; ACL probing treats that as malformed input, exactly
    /// like the oracle's conservative decode fallback.
    fn read_memory(&self, ptr: NativePtr, offset: usize, len: usize) -> Option<Vec<u8>>;

    fn convert_string_sid_to_sid_w(&self, string_sid: &str, sid: &mut NativePtr) -> i32;
    fn create_well_known_sid(&self, kind: u32, sid: NativePtr, size: &mut u32) -> i32;
    fn is_valid_sid(&self, sid: NativePtr) -> i32;
    fn get_length_sid(&self, sid: NativePtr) -> u32;
    fn copy_sid(&self, length: u32, destination: NativePtr, source: NativePtr) -> i32;

    fn get_token_information(
        &self,
        token: NativePtr,
        class: u32,
        info: Option<&mut [u8]>,
        needed: &mut u32,
    ) -> i32;
    fn set_token_information(&self, token: NativePtr, class: u32, info: &[u8]) -> i32;
    #[allow(clippy::too_many_arguments)]
    fn create_restricted_token(
        &self,
        existing: NativePtr,
        flags: u32,
        disable_count: u32,
        delete_privilege_count: u32,
        restrict_count: u32,
        restricting_sids: &[u8],
        new_token: &mut NativePtr,
    ) -> i32;

    fn set_entries_in_acl_w(
        &self,
        count: u32,
        entries: &[u8],
        old_acl: Option<NativePtr>,
        new_acl: &mut NativePtr,
    ) -> u32;
    fn initialize_acl(&self, acl: NativePtr, length: u32, revision: u32) -> i32;
    fn add_mandatory_ace(
        &self,
        acl: NativePtr,
        revision: u32,
        ace_flags: u32,
        policy: u32,
        sid: NativePtr,
    ) -> i32;
    #[allow(clippy::too_many_arguments)]
    fn set_named_security_info_w(
        &self,
        path: &str,
        object_type: u32,
        information: u32,
        dacl: Option<NativePtr>,
        sacl: Option<NativePtr>,
    ) -> u32;
    fn get_named_security_info_w(
        &self,
        path: &str,
        object_type: u32,
        information: u32,
        owner: &mut NativePtr,
        group: &mut NativePtr,
        dacl: &mut NativePtr,
        sacl: &mut NativePtr,
        descriptor: &mut NativePtr,
    ) -> u32;

    fn get_temp_path_w(&self, buffer: &mut [u16]) -> u32;
    fn set_environment_variable_w(&self, name: &str, value: &str) -> i32;
    fn set_console_ctrl_handler_null(&self, add: i32) -> i32;
    fn create_file_w(
        &self,
        file_name: &str,
        desired_access: u32,
        share_mode: u32,
        creation_disposition: u32,
        flags_and_attributes: u32,
    ) -> NativePtr;
    fn lock_file_ex(
        &self,
        file: NativePtr,
        flags: u32,
        bytes_low: u32,
        bytes_high: u32,
        overlapped: &[u8; 32],
    ) -> i32;
    fn unlock_file_ex(
        &self,
        file: NativePtr,
        bytes_low: u32,
        bytes_high: u32,
        overlapped: &[u8; 32],
    ) -> i32;
}

/// Return whether a pointer is null. The TS/Koffi boundary can represent both
/// integer zero and a null object; Rust's opaque `u64` representation leaves
/// only the integer sentinel.
pub fn is_null_ptr(ptr: NativePtr) -> bool {
    ptr == 0
}

/// Return whether CreateFileW produced `INVALID_HANDLE_VALUE`.
pub fn is_invalid_handle(handle: Option<NativePtr>) -> bool {
    match handle {
        None | Some(0) => true,
        Some(value) => value == u64::MAX,
    }
}

/// Allocate a zeroed raw byte block through the backend's LocalAlloc owner.
pub fn alloc_bytes(api: &dyn Win32Bindings, length: usize) -> AclResult<NativePtr> {
    let ptr = api.local_alloc(abi::LPTR, length);
    if is_null_ptr(ptr) {
        return Err(throw_last_error_value(api, "LocalAlloc", Some("native byte block")).into());
    }
    Ok(ptr)
}

/// One zeroed x64 OVERLAPPED record. Koffi crashes on NULL here; a zeroed
/// record is equivalent for synchronous lock-file handles.
pub fn alloc_overlapped() -> [u8; 32] {
    [0; 32]
}

pub fn decode_u16_at(bytes: &[u8], offset: usize) -> Option<u16> {
    Some(u16::from_le_bytes(
        bytes.get(offset..offset + 2)?.try_into().ok()?,
    ))
}

pub fn decode_u32_at(bytes: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        bytes.get(offset..offset + 4)?.try_into().ok()?,
    ))
}

pub fn decode_u64_at(bytes: &[u8], offset: usize) -> Option<u64> {
    Some(u64::from_le_bytes(
        bytes.get(offset..offset + 8)?.try_into().ok()?,
    ))
}

/// Decode a pointer value from a native record buffer.
pub fn decode_ptr_at(buffer: &[u8], offset: usize) -> Option<NativePtr> {
    decode_u64_at(buffer, offset).filter(|ptr| *ptr != 0)
}

pub fn encode_u32(slot: &mut [u8], value: u32) {
    slot[..4].copy_from_slice(&value.to_le_bytes());
}

pub fn encode_u64(slot: &mut [u8], value: u64) {
    slot[..8].copy_from_slice(&value.to_le_bytes());
}

/// Compare two in-memory SID records without string conversion. Revision,
/// identifier authority, sub-authority count, and every sub-authority must
/// match; counts above `SID_MAX_SUB_AUTHORITIES` are malformed.
pub fn same_sid_bytes_at(
    left: &[u8],
    left_offset: usize,
    right: &[u8],
    right_offset: usize,
) -> bool {
    let Some(&left_revision) = left.get(left_offset) else {
        return false;
    };
    if Some(&left_revision) != right.get(right_offset) {
        return false;
    }
    let (Some(&left_count), Some(&right_count)) =
        (left.get(left_offset + 1), right.get(right_offset + 1))
    else {
        return false;
    };
    if left_count != right_count || usize::from(left_count) > abi::SID_MAX_SUB_AUTHORITIES {
        return false;
    }
    for index in 0..6 {
        if left.get(left_offset + 2 + index) != right.get(right_offset + 2 + index) {
            return false;
        }
    }
    for index in 0..usize::from(left_count) {
        if left.get(left_offset + 8 + index * 4..left_offset + 12 + index * 4)
            != right.get(right_offset + 8 + index * 4..right_offset + 12 + index * 4)
        {
            return false;
        }
    }
    true
}

/// Compare backend-owned SID memory through bounded reads.
pub fn same_sid_at(
    api: &dyn Win32Bindings,
    left: NativePtr,
    left_offset: usize,
    right: NativePtr,
    right_offset: usize,
) -> bool {
    let read_sid = |ptr, offset| {
        let header = api.read_memory(ptr, offset, 2)?;
        let count = usize::from(*header.get(1)?);
        if count > abi::SID_MAX_SUB_AUTHORITIES {
            return None;
        }
        api.read_memory(ptr, offset, 8 + count * 4)
    };
    let (Some(left_bytes), Some(right_bytes)) =
        (read_sid(left, left_offset), read_sid(right, right_offset))
    else {
        return false;
    };
    same_sid_bytes_at(&left_bytes, 0, &right_bytes, 0)
}

pub fn win32_error(
    api: &dyn Win32Bindings,
    name: &str,
    win32_code: u32,
    detail: Option<String>,
) -> Win32Error {
    let detail = detail.or_else(|| {
        let text = api.error_text(win32_code);
        (!text.is_empty()).then_some(text)
    });
    Win32Error::new(name, win32_code, detail)
}

pub fn throw_last_error_value(
    api: &dyn Win32Bindings,
    name: &str,
    detail: Option<&str>,
) -> Win32Error {
    win32_error(api, name, api.get_last_error(), detail.map(str::to_owned))
}

pub fn throw_last_error<T>(
    api: &dyn Win32Bindings,
    name: &str,
    detail: Option<&str>,
) -> AclResult<T> {
    Err(throw_last_error_value(api, name, detail).into())
}

pub fn throw_win32<T>(
    api: &dyn Win32Bindings,
    name: &str,
    win32_code: u32,
    detail: Option<String>,
) -> AclResult<T> {
    Err(win32_error(api, name, win32_code, detail).into())
}

/// Resolve the current Windows temporary directory with the exact
/// `MAX_PATH + 1` buffer contract of the TypeScript implementation.
pub fn get_temp_path(api: &dyn Win32Bindings) -> AclResult<String> {
    let mut buffer = vec![0u16; abi::MAX_PATH + 1];
    let length = api.get_temp_path_w(&mut buffer) as usize;
    if length == 0 {
        return throw_last_error(api, "GetTempPathW", None);
    }
    if length > buffer.len() {
        return throw_win32(
            api,
            "GetTempPathW",
            ERROR_INSUFFICIENT_BUFFER,
            Some(format!(
                "required {length} chars exceed the {}-char buffer; nothing was written",
                buffer.len()
            )),
        );
    }
    String::from_utf16(&buffer[..length]).map_err(|error| AclError::message(error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_handle_accepts_both_null_and_all_bits_one() {
        assert!(is_invalid_handle(None));
        assert!(is_invalid_handle(Some(0)));
        assert!(is_invalid_handle(Some(u64::MAX)));
        assert!(!is_invalid_handle(Some(7)));
    }

    #[test]
    fn sid_comparison_is_bounded_and_semantic() {
        let sid = [1, 1, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0];
        assert!(same_sid_bytes_at(&sid, 0, &sid, 0));
        let mut other = sid;
        other[8] = 1;
        assert!(!same_sid_bytes_at(&sid, 0, &other, 0));
    }

    #[test]
    fn win32_display_preserves_exact_contract() {
        let error = Win32Error::new("CreateFileW", 5, Some("C:\\x".into()));
        assert_eq!(error.to_string(), "CreateFileW failed (Win32 5): C:\\x");
    }
}
