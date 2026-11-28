#[cfg(all(windows, not(target_pointer_width = "64")))]
compile_error!("dsh-subprocess-win32-process implements the oracle's x64 Win32 ABI layout");

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::{
    SystemWin32ProcessBindings, extend_win32_process_bindings, load_win32_process_bindings,
};

use std::fmt;
use std::time::Duration;

/// Numeric representation of a Win32 handle or native memory address.
///
/// The oracle brands Koffi's bigint pointer type. Rust uses the pointer-sized
/// `u64` representation required by the supported x64 Windows ABI; zero is
/// NULL and `u64::MAX` is the bit pattern of `INVALID_HANDLE_VALUE`.
pub type NativePtr = u64;

/// Immutable UTF-16 text in the exact code-unit representation used by Win32
/// and JavaScript strings.
///
/// Unlike Rust `String`, this representation can carry unpaired surrogates.
/// Windows file names and process argv are UTF-16 sequences rather than Unicode
/// scalar-value strings, so the process contract uses this type at every
/// command/path/environment boundary. Convenience `From<&str>` conversion is
/// available for ordinary valid Unicode text.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct WideString {
    units: Vec<u16>,
}

impl WideString {
    /// Construct from exact UTF-16 code units without validation.
    pub fn from_units(units: impl Into<Vec<u16>>) -> Self {
        Self {
            units: units.into(),
        }
    }

    /// Exact UTF-16 code units.
    pub fn as_units(&self) -> &[u16] {
        &self.units
    }

    /// Lossy display form for diagnostics; process creation never uses it.
    pub fn to_string_lossy(&self) -> String {
        String::from_utf16_lossy(&self.units)
    }

    /// Preserve the exact UTF-16 contents of a Windows OS string.
    #[cfg(windows)]
    pub fn from_os_str(text: &std::ffi::OsStr) -> Self {
        use std::os::windows::ffi::OsStrExt;
        Self::from_units(text.encode_wide().collect::<Vec<_>>())
    }
}

impl From<&str> for WideString {
    fn from(value: &str) -> Self {
        Self::from_units(value.encode_utf16().collect::<Vec<_>>())
    }
}

impl From<String> for WideString {
    fn from(value: String) -> Self {
        Self::from(value.as_str())
    }
}

impl From<&String> for WideString {
    fn from(value: &String) -> Self {
        Self::from(value.as_str())
    }
}

impl From<Vec<u16>> for WideString {
    fn from(value: Vec<u16>) -> Self {
        Self::from_units(value)
    }
}

impl From<&[u16]> for WideString {
    fn from(value: &[u16]) -> Self {
        Self::from_units(value.to_vec())
    }
}

impl AsRef<[u16]> for WideString {
    fn as_ref(&self) -> &[u16] {
        self.as_units()
    }
}

/// STARTUPINFOW uses the standard input, output, and error handles.
pub const STARTF_USESTDHANDLES: u32 = 0x0000_0100;
/// STARTUPINFOW applies wShowWindow when creating a console window.
pub const STARTF_USESHOWWINDOW: u32 = 0x0000_0001;
/// Initial window visibility that preserves the child's console attachment.
pub const SW_HIDE: u16 = 0;
/// HandleInformation flag that permits child inheritance.
pub const HANDLE_FLAG_INHERIT: u32 = 0x1;
/// Infinite WaitForSingleObject timeout.
pub const INFINITE: u32 = 0xFFFF_FFFF;
/// WaitForSingleObject returned because a zero-time probe is not signalled.
pub const WAIT_TIMEOUT: u32 = 258;
/// WaitForSingleObject failed.
pub const WAIT_FAILED: u32 = 0xFFFF_FFFF;
/// CreateProcess flag that prevents user code from running before resume.
pub const CREATE_SUSPENDED: u32 = 0x4;
/// CreateProcess flag selecting a UTF-16 environment block.
pub const CREATE_UNICODE_ENVIRONMENT: u32 = 0x400;
/// GetStdHandle selector for standard input.
pub const STD_INPUT_HANDLE: i32 = -10;
/// GetStdHandle selector for standard output.
pub const STD_OUTPUT_HANDLE: i32 = -11;
/// GetStdHandle selector for standard error.
pub const STD_ERROR_HANDLE: i32 = -12;
/// FormatMessage reads the operating system message table.
pub const FORMAT_MESSAGE_FROM_SYSTEM: u32 = 0x0000_1000;
/// FormatMessage leaves insertion placeholders uninterpreted.
pub const FORMAT_MESSAGE_IGNORE_INSERTS: u32 = 0x0000_0200;
/// Win32 code reporting a caller-provided buffer is too small.
pub const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
/// Win32 code reporting that the other pipe end closed.
pub const ERROR_BROKEN_PIPE: u32 = 109;
/// Win32 code reporting that a pipe has no remaining data.
pub const ERROR_NO_DATA: u32 = 232;
/// Job limit that terminates every member when the final Job handle closes.
pub const JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE: u32 = 0x0000_2000;
/// QueryInformationJobObject class for basic accounting and active-process count.
pub const JOB_OBJECT_BASIC_ACCOUNTING_INFORMATION: u32 = 1;
/// SetInformationJobObject class for JOBOBJECT_EXTENDED_LIMIT_INFORMATION.
pub const JOB_OBJECT_EXTENDED_LIMIT_INFORMATION: u32 = 9;
/// x64 JOBOBJECT_BASIC_ACCOUNTING_INFORMATION byte size.
pub const JOB_OBJECT_BASIC_ACCOUNTING_SIZE: usize = 48;
/// Byte offset of ActiveProcesses in JOBOBJECT_BASIC_ACCOUNTING_INFORMATION.
pub const JOB_OBJECT_BASIC_ACCOUNTING_ACTIVE_PROCESSES_OFFSET: usize = 40;
/// x64 JOBOBJECT_EXTENDED_LIMIT_INFORMATION byte size.
pub const JOB_OBJECT_EXTENDED_LIMIT_SIZE: usize = 144;
/// Byte offset of BasicLimitInformation.LimitFlags in the extended Job record.
pub const JOB_OBJECT_EXTENDED_LIMIT_FLAGS_OFFSET: usize = 16;
/// x64 STARTUPINFOW byte size verified by the native probe.
pub const STARTUPINFOW_SIZE: usize = 104;
/// x64 PROCESS_INFORMATION byte size verified by the native probe.
pub const PROCESS_INFORMATION_SIZE: usize = 24;
/// Harness error code carried by every Win32Error in the oracle.
pub const WIN32_ERROR: &str = "WIN32_ERROR";

const STARTUPINFO_CB_OFFSET: usize = 0;
const STARTUPINFO_FLAGS_OFFSET: usize = 60;
const STARTUPINFO_SHOW_WINDOW_OFFSET: usize = 64;
const STARTUPINFO_RESERVED2_SIZE_OFFSET: usize = 66;
const STARTUPINFO_RESERVED2_OFFSET: usize = 72;
const STARTUPINFO_STD_INPUT_OFFSET: usize = 80;
const STARTUPINFO_STD_OUTPUT_OFFSET: usize = 88;
const STARTUPINFO_STD_ERROR_OFFSET: usize = 96;
const PROCESS_INFO_THREAD_ID_OFFSET: usize = 20;

/// Win32 call failure with the exact API name and error code.
///
/// The display form is exactly `{api} failed (Win32 {code})` with an optional
/// `: {detail}` suffix, matching the oracle's HarnessError message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Win32Error {
    /// Win32 function whose checked result failed.
    pub api: String,
    /// Exact GetLastError value or direct Win32 API error code.
    pub win32_code: u32,
    detail: Option<String>,
}

impl Win32Error {
    /// Construct the oracle diagnostic shape.
    pub fn new(api: impl Into<String>, win32_code: u32, detail: Option<String>) -> Self {
        Self {
            api: api.into(),
            win32_code,
            detail,
        }
    }

    /// Optional operation detail incorporated in the message.
    pub fn detail(&self) -> Option<&str> {
        self.detail.as_deref()
    }

    /// Stable oracle HarnessError code.
    pub fn code(&self) -> &'static str {
        WIN32_ERROR
    }
}

impl fmt::Display for Win32Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{} failed (Win32 {})", self.api, self.win32_code)?;
        if let Some(detail) = &self.detail {
            write!(formatter, ": {detail}")?;
        }
        Ok(())
    }
}

impl std::error::Error for Win32Error {}

/// Error distinction preserved from the oracle: checked Win32 operations throw
/// `Win32Error`, while malformed/null native results throw a plain Error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProcessError {
    /// A Win32 API failed and its exact code was captured.
    Win32(Win32Error),
    /// A plain operation-contract failure without a Win32 error code.
    Message(String),
}

impl fmt::Display for ProcessError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Win32(error) => fmt::Display::fmt(error, formatter),
            Self::Message(message) => formatter.write_str(message),
        }
    }
}

impl std::error::Error for ProcessError {}

impl From<Win32Error> for ProcessError {
    fn from(value: Win32Error) -> Self {
        Self::Win32(value)
    }
}

/// Result type of the exported process operations.
pub type ProcessResult<T> = Result<T, ProcessError>;

/// Owned native memory used by the FFI-shaped contract.
///
/// Koffi allocations in the oracle are raw pointers whose backing memory stays
/// alive until explicitly freed. Rust instead owns the bytes in this small RAII
/// allocation. The allocation address is stable because the bytes live in the
/// vector's heap allocation; moving this value does not move the pointee.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeAllocation {
    bytes: Vec<u8>,
}

impl NativeAllocation {
    fn zeroed(length: usize) -> Self {
        Self {
            bytes: vec![0; length],
        }
    }

    fn copied(bytes: &[u8]) -> Self {
        Self {
            bytes: bytes.to_vec(),
        }
    }

    /// Stable address of the first byte, represented as a NativePtr.
    pub fn ptr(&self) -> NativePtr {
        self.bytes.as_ptr() as usize as NativePtr
    }

    /// Raw byte view used by native backends.
    pub fn as_slice(&self) -> &[u8] {
        &self.bytes
    }

    /// Mutable raw byte view used by native backends.
    pub fn as_mut_slice(&mut self) -> &mut [u8] {
        &mut self.bytes
    }

    /// Write one pointer-sized value at offset zero.
    pub fn write_ptr(&mut self, value: NativePtr) {
        self.write_u64_at(0, value);
    }

    /// Write one little-endian u32 at offset zero.
    pub fn write_u32(&mut self, value: u32) {
        self.write_u32_at(0, value);
    }

    fn write_u32_at(&mut self, offset: usize, value: u32) {
        self.bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }

    fn write_u64_at(&mut self, offset: usize, value: u64) {
        self.bytes[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
    }

    fn read_u32_at(&self, offset: usize) -> u32 {
        u32::from_le_bytes(
            self.bytes[offset..offset + 4]
                .try_into()
                .expect("u32 field"),
        )
    }

    fn read_u16_at(&self, offset: usize) -> u16 {
        u16::from_le_bytes(
            self.bytes[offset..offset + 2]
                .try_into()
                .expect("u16 field"),
        )
    }

    fn read_u64_at(&self, offset: usize) -> u64 {
        u64::from_le_bytes(
            self.bytes[offset..offset + 8]
                .try_into()
                .expect("u64 field"),
        )
    }
}

/// Allocate a pointer-sized out-parameter slot.
pub fn alloc_ptr_slot() -> NativeAllocation {
    NativeAllocation::zeroed(8)
}

/// Allocate a uint32 out-parameter slot.
pub fn alloc_uint32() -> NativeAllocation {
    NativeAllocation::zeroed(4)
}

/// Decode a pointer out-parameter; zero decodes to None exactly like the oracle.
pub fn decode_ptr(slot: &NativeAllocation) -> Option<NativePtr> {
    assert_eq!(slot.bytes.len(), 8, "pointer slot length");
    let value = slot.read_u64_at(0);
    (value != 0).then_some(value)
}

/// Decode a uint32 out-parameter.
pub fn decode_uint32(slot: &NativeAllocation) -> u32 {
    assert_eq!(slot.bytes.len(), 4, "uint32 slot length");
    slot.read_u32_at(0)
}

/// STARTUPINFOW fields used by inherited or piped stdio launches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StartupInfoInput {
    pub cb: u32,
    pub dw_flags: u32,
    pub w_show_window: u16,
    pub h_std_input: NativePtr,
    pub h_std_output: NativePtr,
    pub h_std_error: NativePtr,
    pub cb_reserved2: u16,
    pub lp_reserved2: NativePtr,
}

/// Decoded PROCESS_INFORMATION result.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ProcessInfoOutput {
    pub h_process: Option<NativePtr>,
    pub h_thread: Option<NativePtr>,
    pub dw_process_id: u32,
    pub dw_thread_id: u32,
}

/// Native x64 struct layout metadata replacing Koffi's runtime struct object.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NativeStructLayout {
    pub size: usize,
}

/// Materialize the STARTUPINFOW layout contract.
pub fn startup_info_type() -> NativeStructLayout {
    NativeStructLayout {
        size: STARTUPINFOW_SIZE,
    }
}

/// Materialize the PROCESS_INFORMATION layout contract.
pub fn process_information_type() -> NativeStructLayout {
    NativeStructLayout {
        size: PROCESS_INFORMATION_SIZE,
    }
}

/// Allocate a zeroed STARTUPINFOW byte record.
pub fn alloc_startup_info() -> NativeAllocation {
    NativeAllocation::zeroed(STARTUPINFOW_SIZE)
}

/// Encode the stdio-bearing STARTUPINFOW fields in the x64 oracle layout.
pub fn encode_startup_info(startup_info: &mut NativeAllocation, fields: StartupInfoInput) {
    assert_eq!(startup_info.bytes.len(), STARTUPINFOW_SIZE);
    startup_info.write_u32_at(STARTUPINFO_CB_OFFSET, fields.cb);
    startup_info.write_u32_at(STARTUPINFO_FLAGS_OFFSET, fields.dw_flags);
    startup_info.bytes[STARTUPINFO_SHOW_WINDOW_OFFSET..STARTUPINFO_SHOW_WINDOW_OFFSET + 2]
        .copy_from_slice(&fields.w_show_window.to_le_bytes());
    startup_info.bytes[STARTUPINFO_RESERVED2_SIZE_OFFSET..STARTUPINFO_RESERVED2_SIZE_OFFSET + 2]
        .copy_from_slice(&fields.cb_reserved2.to_le_bytes());
    startup_info.write_u64_at(STARTUPINFO_RESERVED2_OFFSET, fields.lp_reserved2);
    startup_info.write_u64_at(STARTUPINFO_STD_INPUT_OFFSET, fields.h_std_input);
    startup_info.write_u64_at(STARTUPINFO_STD_OUTPUT_OFFSET, fields.h_std_output);
    startup_info.write_u64_at(STARTUPINFO_STD_ERROR_OFFSET, fields.h_std_error);
}

/// Decode the STARTUPINFOW fields carried by this contract.
pub fn decode_startup_info(startup_info: &NativeAllocation) -> StartupInfoInput {
    assert_eq!(startup_info.bytes.len(), STARTUPINFOW_SIZE);
    StartupInfoInput {
        cb: startup_info.read_u32_at(STARTUPINFO_CB_OFFSET),
        dw_flags: startup_info.read_u32_at(STARTUPINFO_FLAGS_OFFSET),
        w_show_window: startup_info.read_u16_at(STARTUPINFO_SHOW_WINDOW_OFFSET),
        h_std_input: startup_info.read_u64_at(STARTUPINFO_STD_INPUT_OFFSET),
        h_std_output: startup_info.read_u64_at(STARTUPINFO_STD_OUTPUT_OFFSET),
        h_std_error: startup_info.read_u64_at(STARTUPINFO_STD_ERROR_OFFSET),
        cb_reserved2: startup_info.read_u16_at(STARTUPINFO_RESERVED2_SIZE_OFFSET),
        lp_reserved2: startup_info.read_u64_at(STARTUPINFO_RESERVED2_OFFSET),
    }
}

/// Allocate a zeroed PROCESS_INFORMATION byte record.
pub fn alloc_process_info() -> NativeAllocation {
    NativeAllocation::zeroed(PROCESS_INFORMATION_SIZE)
}

/// Encode PROCESS_INFORMATION in the x64 oracle layout.
pub fn encode_process_info(process_info: &mut NativeAllocation, output: ProcessInfoOutput) {
    assert_eq!(process_info.bytes.len(), PROCESS_INFORMATION_SIZE);
    process_info.write_u64_at(0, output.h_process.unwrap_or(0));
    process_info.write_u64_at(8, output.h_thread.unwrap_or(0));
    process_info.write_u32_at(16, output.dw_process_id);
    process_info.write_u32_at(PROCESS_INFO_THREAD_ID_OFFSET, output.dw_thread_id);
}

/// Decode PROCESS_INFORMATION.
pub fn decode_process_info(process_info: &NativeAllocation) -> ProcessInfoOutput {
    assert_eq!(process_info.bytes.len(), PROCESS_INFORMATION_SIZE);
    let h_process = process_info.read_u64_at(0);
    let h_thread = process_info.read_u64_at(8);
    ProcessInfoOutput {
        h_process: (h_process != 0).then_some(h_process),
        h_thread: (h_thread != 0).then_some(h_thread),
        dw_process_id: process_info.read_u32_at(16),
        dw_thread_id: process_info.read_u32_at(PROCESS_INFO_THREAD_ID_OFFSET),
    }
}

/// Return whether a native pointer value is NULL.
pub fn is_null_ptr(value: NativePtr) -> bool {
    value == 0
}

/// Checked low-level operations required by generic Win32 process launching.
///
/// This is the Rust analogue of the oracle's binding object. Fixed NULL FFI
/// parameters are omitted, slices replace pointer-plus-length pairs, and
/// out-parameters are owned `NativeAllocation` values. Integer results remain
/// intentionally raw so process code can capture `GetLastError` before any
/// cleanup exactly where the oracle does.
pub trait Win32ProcessBindings {
    fn close_handle(&self, handle: NativePtr) -> i32;
    fn get_last_error(&self) -> u32;
    fn get_file_type(&self, handle: NativePtr) -> u32;
    /// Return the CRT/OS handle backing a file descriptor, or None for NULL.
    fn uv_get_osfhandle(&self, file_descriptor: i32) -> Option<NativePtr>;
    fn format_message_w(
        &self,
        flags: u32,
        message_id: u32,
        language_id: u32,
        buffer: &mut [u16],
    ) -> u32;
    fn create_pipe(
        &self,
        read_handle: &mut NativeAllocation,
        write_handle: &mut NativeAllocation,
        size: u32,
    ) -> i32;
    fn set_handle_information(&self, handle: NativePtr, mask: u32, flags: u32) -> i32;
    #[allow(clippy::too_many_arguments)]
    fn create_process_as_user_w(
        &self,
        token: NativePtr,
        application_name: Option<&WideString>,
        command_line: &WideString,
        inherit_handles: i32,
        creation_flags: u32,
        current_directory: Option<&WideString>,
        startup_info: &NativeAllocation,
        process_info: &mut NativeAllocation,
    ) -> i32;
    #[allow(clippy::too_many_arguments)]
    fn create_process_w(
        &self,
        application_name: Option<&WideString>,
        command_line: &WideString,
        inherit_handles: i32,
        creation_flags: u32,
        environment: Option<&[u16]>,
        current_directory: Option<&WideString>,
        startup_info: &NativeAllocation,
        process_info: &mut NativeAllocation,
    ) -> i32;
    fn read_file(
        &self,
        file: NativePtr,
        buffer: &mut [u8],
        bytes_read: &mut NativeAllocation,
    ) -> i32;
    fn peek_named_pipe(&self, pipe: NativePtr, total_avail: &mut NativeAllocation) -> i32;
    fn wait_for_single_object(&self, handle: NativePtr, milliseconds: u32) -> u32;
    fn get_exit_code_process(&self, process: NativePtr, exit_code: &mut NativeAllocation) -> i32;
    fn create_job_object_w(&self) -> NativePtr;
    fn set_information_job_object(&self, job: NativePtr, class: u32, information: &[u8]) -> i32;
    fn query_information_job_object(
        &self,
        job: NativePtr,
        class: u32,
        information: &mut [u8],
    ) -> i32;
    fn assign_process_to_job_object(&self, job: NativePtr, process: NativePtr) -> i32;
    fn resume_thread(&self, thread: NativePtr) -> u32;
    fn terminate_process(&self, process: NativePtr, exit_code: u32) -> i32;
    fn terminate_job_object(&self, job: NativePtr, exit_code: u32) -> i32;
    fn get_std_handle(&self, std_handle: i32) -> NativePtr;
}

/// Binding table able to resolve CRT descriptors for ordinary current-token launches.
///
/// The oracle exposes the descriptor bridge on both interfaces; this marker is
/// blanket-implemented for every complete Rust binding table to preserve that
/// runtime fact without duplicating the method.
pub trait CurrentTokenProcessBindings: Win32ProcessBindings {}
impl<T: Win32ProcessBindings + ?Sized> CurrentTokenProcessBindings for T {}

/// Library context handed to binding extensions.
///
/// Rust links Win32 directly rather than dynamically binding Koffi functions,
/// so the context carries the two oracle library identities as type-level
/// evidence but no callable binder. Extension crates implement typed traits or
/// use windows-sys directly and compose them here.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Win32BindingContext {
    pub kernel32: Win32Library,
    pub advapi32: Win32Library,
}

/// Identity of a system library participating in the process binding context.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Win32Library {
    #[default]
    Kernel32,
    Advapi32,
}

impl Win32BindingContext {
    pub fn new() -> Self {
        Self {
            kernel32: Win32Library::Kernel32,
            advapi32: Win32Library::Advapi32,
        }
    }
}

/// Generic process bindings composed with caller-owned extension operations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExtendedWin32ProcessBindings<B, E> {
    pub process: B,
    pub extension: E,
}

impl<B, E> ExtendedWin32ProcessBindings<B, E> {
    pub fn new(process: B, extension: E) -> Self {
        Self { process, extension }
    }
}

impl<B: Win32ProcessBindings, E> Win32ProcessBindings for ExtendedWin32ProcessBindings<B, E> {
    fn close_handle(&self, handle: NativePtr) -> i32 {
        self.process.close_handle(handle)
    }
    fn get_last_error(&self) -> u32 {
        self.process.get_last_error()
    }
    fn get_file_type(&self, handle: NativePtr) -> u32 {
        self.process.get_file_type(handle)
    }
    fn uv_get_osfhandle(&self, file_descriptor: i32) -> Option<NativePtr> {
        self.process.uv_get_osfhandle(file_descriptor)
    }
    fn format_message_w(
        &self,
        flags: u32,
        message_id: u32,
        language_id: u32,
        buffer: &mut [u16],
    ) -> u32 {
        self.process
            .format_message_w(flags, message_id, language_id, buffer)
    }
    fn create_pipe(
        &self,
        read_handle: &mut NativeAllocation,
        write_handle: &mut NativeAllocation,
        size: u32,
    ) -> i32 {
        self.process.create_pipe(read_handle, write_handle, size)
    }
    fn set_handle_information(&self, handle: NativePtr, mask: u32, flags: u32) -> i32 {
        self.process.set_handle_information(handle, mask, flags)
    }
    fn create_process_as_user_w(
        &self,
        token: NativePtr,
        application_name: Option<&WideString>,
        command_line: &WideString,
        inherit_handles: i32,
        creation_flags: u32,
        current_directory: Option<&WideString>,
        startup_info: &NativeAllocation,
        process_info: &mut NativeAllocation,
    ) -> i32 {
        self.process.create_process_as_user_w(
            token,
            application_name,
            command_line,
            inherit_handles,
            creation_flags,
            current_directory,
            startup_info,
            process_info,
        )
    }
    fn create_process_w(
        &self,
        application_name: Option<&WideString>,
        command_line: &WideString,
        inherit_handles: i32,
        creation_flags: u32,
        environment: Option<&[u16]>,
        current_directory: Option<&WideString>,
        startup_info: &NativeAllocation,
        process_info: &mut NativeAllocation,
    ) -> i32 {
        self.process.create_process_w(
            application_name,
            command_line,
            inherit_handles,
            creation_flags,
            environment,
            current_directory,
            startup_info,
            process_info,
        )
    }
    fn read_file(
        &self,
        file: NativePtr,
        buffer: &mut [u8],
        bytes_read: &mut NativeAllocation,
    ) -> i32 {
        self.process.read_file(file, buffer, bytes_read)
    }
    fn peek_named_pipe(&self, pipe: NativePtr, total_avail: &mut NativeAllocation) -> i32 {
        self.process.peek_named_pipe(pipe, total_avail)
    }
    fn wait_for_single_object(&self, handle: NativePtr, milliseconds: u32) -> u32 {
        self.process.wait_for_single_object(handle, milliseconds)
    }
    fn get_exit_code_process(&self, process: NativePtr, exit_code: &mut NativeAllocation) -> i32 {
        self.process.get_exit_code_process(process, exit_code)
    }
    fn create_job_object_w(&self) -> NativePtr {
        self.process.create_job_object_w()
    }
    fn set_information_job_object(&self, job: NativePtr, class: u32, information: &[u8]) -> i32 {
        self.process
            .set_information_job_object(job, class, information)
    }
    fn query_information_job_object(
        &self,
        job: NativePtr,
        class: u32,
        information: &mut [u8],
    ) -> i32 {
        self.process
            .query_information_job_object(job, class, information)
    }
    fn assign_process_to_job_object(&self, job: NativePtr, process: NativePtr) -> i32 {
        self.process.assign_process_to_job_object(job, process)
    }
    fn resume_thread(&self, thread: NativePtr) -> u32 {
        self.process.resume_thread(thread)
    }
    fn terminate_process(&self, process: NativePtr, exit_code: u32) -> i32 {
        self.process.terminate_process(process, exit_code)
    }
    fn terminate_job_object(&self, job: NativePtr, exit_code: u32) -> i32 {
        self.process.terminate_job_object(job, exit_code)
    }
    fn get_std_handle(&self, std_handle: i32) -> NativePtr {
        self.process.get_std_handle(std_handle)
    }
}

/// Format a Win32 error code through FormatMessageW.
pub fn error_text(api: &impl Win32ProcessBindings, win32_code: u32) -> String {
    // The oracle allocates 1024 bytes and passes 512 UTF-16 code units.
    let mut buffer = vec![0u16; 512];
    let length = api.format_message_w(
        FORMAT_MESSAGE_FROM_SYSTEM | FORMAT_MESSAGE_IGNORE_INSERTS,
        win32_code,
        0,
        &mut buffer,
    ) as usize;
    if length == 0 {
        String::new()
    } else {
        String::from_utf16_lossy(&buffer[..length.min(buffer.len())])
            .trim()
            .to_string()
    }
}

/// Construct the current GetLastError value as a Win32Error.
///
/// Like the oracle's throwing helper, an absent explicit detail is replaced by
/// the system error text even when that text is empty.
pub fn throw_last_error(
    api: &impl Win32ProcessBindings,
    name: &str,
    detail: Option<String>,
) -> Win32Error {
    throw_win32(api, name, api.get_last_error(), detail)
}

/// Construct an explicitly captured Win32 error code as a Win32Error.
pub fn throw_win32(
    api: &impl Win32ProcessBindings,
    name: &str,
    win32_code: u32,
    detail: Option<String>,
) -> Win32Error {
    let detail = detail.or_else(|| Some(error_text(api, win32_code)));
    Win32Error::new(name, win32_code, detail)
}

/// Quote one valid-Unicode argument according to CommandLineToArgvW parsing.
pub fn quote_arg(argument: &str) -> String {
    let output = quote_arg_wide(&argument.encode_utf16().collect::<Vec<_>>());
    String::from_utf16(&output).expect("quoting valid UTF-16 preserves valid UTF-16")
}

/// Quote one exact UTF-16 argv entry according to CommandLineToArgvW parsing.
pub fn quote_arg_wide(argument: &[u16]) -> Vec<u16> {
    let mut output = Vec::new();
    quote_wide_into(argument, &mut output);
    output
}

/// Build the mutable command line accepted by CreateProcessAsUserW.
pub fn build_command_line(program: &str, args: &[&str]) -> String {
    std::iter::once(program)
        .chain(args.iter().copied())
        .map(quote_arg)
        .collect::<Vec<_>>()
        .join(" ")
}

/// Build a command line from exact UTF-16 argv entries.
pub fn build_command_line_wide(program: &[u16], args: &[&[u16]]) -> Vec<u16> {
    let mut output = Vec::new();
    for arg in std::iter::once(program).chain(args.iter().copied()) {
        if !output.is_empty() {
            output.push(b' ' as u16);
        }
        quote_wide_into(arg, &mut output);
    }
    output
}

/// Sort and encode one Windows environment block from UTF-16 key/value unit
/// pairs, mirroring `encodeWindowsEnvironment`: entries are stable-sorted by
/// their uppercase-folded key, keys colliding only by case are both retained
/// in input order, and the block ends with a double NUL terminator.
pub fn encode_environment_block(entries: Vec<(Vec<u16>, Vec<u16>)>) -> Vec<u16> {
    encode_sorted_environment_entries(entries)
}

fn encode_sorted_environment_entries<Key, Value>(
    entries: impl IntoIterator<Item = (Key, Value)>,
) -> Vec<u16>
where
    Key: AsRef<[u16]>,
    Value: AsRef<[u16]>,
{
    // Decorate once: JavaScript uppercases before comparing, and its stable sort
    // keeps insertion order for keys colliding only by case. Comparing UTF-16
    // units is significant for astral characters because UTF-16 lexicographic
    // order differs from Unicode scalar/UTF-8 order above the BMP.
    let mut decorated = entries
        .into_iter()
        .map(|(key, value)| (fold_key(key.as_ref()), key, value))
        .collect::<Vec<_>>();
    decorated.sort_by(|left, right| left.0.cmp(&right.0));
    let mut output = Vec::new();
    for (_, key, value) in decorated {
        output.extend_from_slice(key.as_ref());
        output.push(b'=' as u16);
        output.extend_from_slice(value.as_ref());
        output.push(0);
    }
    if output.is_empty() {
        output.push(0);
    }
    output.push(0);
    output
}

/// Encode a complete target environment in insertion order, preserving
/// case-colliding entries exactly like JavaScript object entries followed by a
/// stable uppercase-key sort.
pub fn encode_windows_environment(env: &[(WideString, WideString)]) -> Vec<u16> {
    // Borrow the caller's key/value units while sorting. The only payload copy
    // is the required double-NUL-terminated process-creation block itself.
    encode_sorted_environment_entries(env.iter().map(|(key, value)| (key, value)))
}

fn fold_key(units: &[u16]) -> Vec<u16> {
    let mut folded = Vec::with_capacity(units.len());
    let mut index = 0;
    while index < units.len() {
        let unit = units[index];
        let mut push_char = |character: char| {
            for uppercase in character.to_uppercase() {
                let mut buffer = [0u16; 2];
                folded.extend_from_slice(&uppercase.encode_utf16(&mut buffer)[..]);
            }
        };
        if (0xD800..0xDC00).contains(&unit)
            && units
                .get(index + 1)
                .is_some_and(|low| (0xDC00..0xE000).contains(low))
        {
            let high = u32::from(unit - 0xD800);
            let low = u32::from(units[index + 1] - 0xDC00);
            let scalar = 0x1_0000 + ((high << 10) | low);
            if let Some(character) = char::from_u32(scalar) {
                push_char(character);
            }
            index += 2;
            continue;
        }
        if !(0xD800..0xE000).contains(&unit)
            && let Some(character) = char::from_u32(u32::from(unit))
        {
            push_char(character);
        } else {
            // JavaScript case conversion preserves unpaired surrogates.
            folded.push(unit);
        }
        index += 1;
    }
    folded
}

/// CRT descriptor flag marking an open entry.
pub const CRT_FOPEN: u8 = 0x01;
/// CRT descriptor flag marking a pipe entry.
pub const CRT_FPIPE: u8 = 0x08;
/// CRT descriptor flag marking a character-device entry.
pub const CRT_FDEV: u8 = 0x40;
/// Empty CRT descriptor table handle slot.
pub const CRT_INVALID_HANDLE: u64 = 0xffff_ffff_ffff_ffff;

/// Encode the CRT startup descriptor table carried in STARTUPINFO's reserved
/// fields before the child runtime allocates descriptors.
///
/// Mirrors `inheritedControlStdio`: the layout is a little-endian u32 descriptor
/// count, one flag byte per descriptor, then one 64-bit handle per descriptor.
/// Empty slots stay closed with the invalid-handle pattern. `slots` is a list
/// of `(file descriptor, handle value, flag bits)` entries.
pub fn encode_crt_descriptor_table(count: u32, slots: &[(u32, u64, u8)]) -> Vec<u8> {
    let count = count as usize;
    let handle_offset = 4 + count;
    let mut bytes = vec![0u8; handle_offset + count * 8];
    bytes[0..4].copy_from_slice(&(count as u32).to_le_bytes());
    for index in 0..count {
        bytes[handle_offset + index * 8..handle_offset + index * 8 + 8]
            .copy_from_slice(&CRT_INVALID_HANDLE.to_le_bytes());
    }
    for &(fd, handle, flags) in slots {
        bytes[4 + fd as usize] = flags;
        let at = handle_offset + fd as usize * 8;
        bytes[at..at + 8].copy_from_slice(&handle.to_le_bytes());
    }
    bytes
}

fn quote_wide_into(arg: &[u16], output: &mut Vec<u16>) {
    const QUOTE: u16 = b'"' as u16;
    const SLASH: u16 = b'\\' as u16;
    let needs_quotes = |unit| matches!(unit, QUOTE | 0x0009..=0x000D | 0x0020 | 0x00A0 | 0x1680 | 0x2000..=0x200A | 0x2028 | 0x2029 | 0x202F | 0x205F | 0x3000 | 0xFEFF);
    if !arg.is_empty() && !arg.iter().copied().any(needs_quotes) {
        output.extend_from_slice(arg);
        return;
    }
    output.push(QUOTE);
    let mut slashes = 0;
    for &unit in arg {
        if unit == SLASH {
            slashes += 1;
            continue;
        }
        output.extend(std::iter::repeat_n(
            SLASH,
            if unit == QUOTE {
                slashes * 2 + 1
            } else {
                slashes
            },
        ));
        output.push(unit);
        slashes = 0;
    }
    output.extend(std::iter::repeat_n(SLASH, slashes * 2));
    output.push(QUOTE);
}

/// Type-level representation of the only supported control descriptor, fd 7.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ControlFileDescriptor7;

impl ControlFileDescriptor7 {
    pub const VALUE: i32 = 7;
    pub fn value(self) -> i32 {
        Self::VALUE
    }
}

/// Ordinary process creation inputs used by the local Win32 runner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CurrentTokenProcessSpawnOptions {
    /// Executable argv entry passed through CreateProcess.
    pub command: WideString,
    /// Arguments excluding the executable.
    pub args: Vec<WideString>,
    /// Existing child working directory.
    pub cwd: WideString,
    /// Resolved executable path passed separately from the preserved argv entry.
    pub application_name: WideString,
    /// Complete target environment passed without mutating the runner.
    ///
    /// A vector is used rather than a map because JavaScript object insertion
    /// order is observable when keys collide after uppercase folding.
    pub env: Vec<(WideString, WideString)>,
    /// Runner CRT descriptors carrying target stdin, stdout, and stderr.
    pub stdio: CurrentTokenStdioFileDescriptors,
}

/// Runner CRT descriptors whose OS handles become the target standard handles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CurrentTokenStdioFileDescriptors {
    pub stdin: i32,
    pub stdout: i32,
    pub stderr: i32,
    /// Optional carrier and target descriptor for the inherited control pipe.
    pub control: Option<ControlFileDescriptor7>,
}

/// Restricted-token process creation inputs owned by the Windows ACL sandbox.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestrictedProcessSpawnOptions {
    /// Executable argv entry passed through CreateProcess.
    pub command: WideString,
    /// Arguments excluding the executable.
    pub args: Vec<WideString>,
    /// Existing child working directory.
    pub cwd: WideString,
    /// Restricted primary token supplied by sandbox policy.
    pub token: NativePtr,
    /// Optional control pipe inherited at the same descriptor in the payload.
    pub control_file_descriptor: Option<ControlFileDescriptor7>,
}

/// Piped child resources whose process and read handles remain caller-owned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpawnedPipedProcess {
    /// Direct child process id.
    pub pid: u32,
    /// Process handle closed by wait_for_process_exit.
    pub process: NativePtr,
    /// Stdout pipe read end closed by drain_pipe.
    pub stdout_read: NativePtr,
    /// Stderr pipe read end closed by drain_pipe.
    pub stderr_read: NativePtr,
}

/// Suspended child assigned to one caller-owned kill-on-close Job before resume.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpawnedJobProcess {
    /// Direct child process id.
    pub pid: u32,
    /// Process handle closed by wait_for_process_exit.
    pub process: NativePtr,
    /// Job handle closed by the lifecycle owner.
    pub job: NativePtr,
}

/// Insertion-ordered ownership set for pipe ends.
///
/// JavaScript Set iteration preserves insertion order and failure-path tests
/// pin that cleanup order. At most six pipe ends are present, so a tiny vector
/// is both deterministic and allocation-bounded.
#[derive(Default)]
struct OwnedHandles {
    handles: Vec<NativePtr>,
}

impl OwnedHandles {
    fn insert(&mut self, handle: NativePtr) {
        if !self.handles.contains(&handle) {
            self.handles.push(handle);
        }
    }

    fn remove(&mut self, handle: NativePtr) -> bool {
        let Some(index) = self
            .handles
            .iter()
            .position(|candidate| *candidate == handle)
        else {
            return false;
        };
        self.handles.remove(index);
        true
    }

    fn drain(&mut self) -> impl Iterator<Item = NativePtr> + '_ {
        self.handles.drain(..)
    }
}

#[derive(Debug, Clone, Copy)]
struct PipePair {
    read: NativePtr,
    write: NativePtr,
}

fn close_best_effort(api: &impl Win32ProcessBindings, handle: Option<NativePtr>) {
    if let Some(handle) = handle.filter(|handle| !is_null_ptr(*handle)) {
        api.close_handle(handle);
    }
}

fn create_pipe_pair(
    api: &impl Win32ProcessBindings,
    owned: &mut OwnedHandles,
) -> ProcessResult<PipePair> {
    let mut read_slot = alloc_ptr_slot();
    let mut write_slot = alloc_ptr_slot();
    if api.create_pipe(&mut read_slot, &mut write_slot, 0) == 0 {
        return Err(throw_last_error(api, "CreatePipe", None).into());
    }
    let read = decode_ptr(&read_slot);
    let write = decode_ptr(&write_slot);
    let (Some(read), Some(write)) = (read, write) else {
        close_best_effort(api, read);
        close_best_effort(api, write);
        return Err(throw_last_error(api, "CreatePipe", Some("null pipe handle".into())).into());
    };
    owned.insert(read);
    owned.insert(write);
    Ok(PipePair { read, write })
}

fn close_owned(api: &impl Win32ProcessBindings, owned: &mut OwnedHandles, handle: NativePtr) {
    if owned.remove(handle) {
        api.close_handle(handle);
    }
}

fn close_all_owned(api: &impl Win32ProcessBindings, owned: &mut OwnedHandles) {
    for handle in owned.drain() {
        api.close_handle(handle);
    }
}

fn startup_fields(
    input: NativePtr,
    output: NativePtr,
    error: NativePtr,
    control_block: Option<&NativeAllocation>,
) -> StartupInfoInput {
    StartupInfoInput {
        cb: STARTUPINFOW_SIZE as u32,
        // Preserve console inheritance: CREATE_NO_WINDOW can fail restricted-token DLL initialization.
        dw_flags: STARTF_USESTDHANDLES | STARTF_USESHOWWINDOW,
        w_show_window: SW_HIDE,
        h_std_input: input,
        h_std_output: output,
        h_std_error: error,
        cb_reserved2: control_block.map_or(0, |block| block.as_slice().len() as u16),
        lp_reserved2: control_block.map_or(0, NativeAllocation::ptr),
    }
}

/// Spawn a process with anonymous-pipe stdout/stderr and immediate stdin EOF.
/// New console windows start hidden without changing console inheritance.
///
/// The returned process and pipe handles are caller-owned. `wait_for_process_exit`
/// closes the process handle and `drain_pipe` closes each read end.
pub fn spawn_piped_process(
    api: &impl Win32ProcessBindings,
    options: &RestrictedProcessSpawnOptions,
) -> ProcessResult<SpawnedPipedProcess> {
    let mut owned = OwnedHandles::default();
    let result = (|| {
        let std_in = create_pipe_pair(api, &mut owned)?;
        let std_out = create_pipe_pair(api, &mut owned)?;
        let std_err = create_pipe_pair(api, &mut owned)?;
        for (handle, label) in [
            (std_in.read, "stdin read end"),
            (std_out.write, "stdout write end"),
            (std_err.write, "stderr write end"),
        ] {
            if api.set_handle_information(handle, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) == 0 {
                return Err(
                    throw_last_error(api, "SetHandleInformation", Some(label.into())).into(),
                );
            }
        }
        let mut startup_info = alloc_startup_info();
        encode_startup_info(
            &mut startup_info,
            startup_fields(std_in.read, std_out.write, std_err.write, None),
        );
        let mut process_info = alloc_process_info();
        let args = options
            .args
            .iter()
            .map(|arg| arg.as_units())
            .collect::<Vec<_>>();
        let command_line =
            WideString::from_units(build_command_line_wide(options.command.as_units(), &args));
        let created = api.create_process_as_user_w(
            options.token,
            None,
            &command_line,
            1,
            0,
            Some(&options.cwd),
            &startup_info,
            &mut process_info,
        );
        if created == 0 {
            let win32_code = api.get_last_error();
            return Err(throw_win32(
                api,
                "CreateProcessAsUserW",
                win32_code,
                Some(format!(
                    "command: {}, cwd: {}",
                    options.command.to_string_lossy(),
                    options.cwd.to_string_lossy()
                )),
            )
            .into());
        }
        let info = decode_process_info(&process_info);
        if info.h_process.is_none() || info.h_thread.is_none() {
            if let Some(process) = info.h_process {
                api.terminate_process(process, 1);
            }
            close_best_effort(api, info.h_thread);
            close_best_effort(api, info.h_process);
            return Err(ProcessError::Message(format!(
                "CreateProcessAsUserW succeeded but returned null process/thread handles (pid {})",
                info.dw_process_id
            )));
        }
        close_owned(api, &mut owned, std_in.read);
        close_owned(api, &mut owned, std_in.write);
        close_owned(api, &mut owned, std_out.write);
        close_owned(api, &mut owned, std_err.write);
        close_best_effort(api, info.h_thread);
        owned.remove(std_out.read);
        owned.remove(std_err.read);
        Ok(SpawnedPipedProcess {
            pid: info.dw_process_id,
            process: info.h_process.expect("checked process handle"),
            stdout_read: std_out.read,
            stderr_read: std_err.read,
        })
    })();
    if result.is_err() {
        close_all_owned(api, &mut owned);
    }
    result
}

/// Drain one anonymous pipe until the writer closes it.
///
/// The handle is always closed. The synchronous Rust port preserves the
/// oracle's PeekNamedPipe/ReadFile/1 ms polling order; data is accumulated in
/// one output vector rather than copying through a final Buffer.concat.
pub async fn drain_pipe(
    api: &impl Win32ProcessBindings,
    handle: NativePtr,
) -> ProcessResult<Vec<u8>> {
    let mut output = Vec::new();
    let mut chunks = 0usize;
    let mut count_slot = alloc_uint32();
    let result = loop {
        if api.peek_named_pipe(handle, &mut count_slot) == 0 {
            let win32_code = api.get_last_error();
            if win32_code == ERROR_BROKEN_PIPE || win32_code == ERROR_NO_DATA {
                break Ok(());
            }
            break Err(throw_last_error(
                api,
                "PeekNamedPipe",
                Some(format!("drain failure after {chunks} chunk(s)")),
            )
            .into());
        }
        let available = decode_uint32(&count_slot) as usize;
        if available > 0 {
            let mut chunk = vec![0u8; available];
            if api.read_file(handle, &mut chunk, &mut count_slot) == 0 {
                break Err(throw_last_error(
                    api,
                    "ReadFile",
                    Some(format!("drain failure after {chunks} chunk(s)")),
                )
                .into());
            }
            let read = decode_uint32(&count_slot) as usize;
            output.extend_from_slice(&chunk[..read.min(chunk.len())]);
            chunks += 1;
        }
        tokio::time::sleep(Duration::from_millis(1)).await;
    };
    api.close_handle(handle);
    result.map(|()| output)
}

/// Wait for a process and always close its handle.
pub fn wait_for_process_exit(
    api: &impl Win32ProcessBindings,
    process: NativePtr,
) -> ProcessResult<u32> {
    let result = (|| {
        if api.wait_for_single_object(process, INFINITE) == WAIT_FAILED {
            return Err(throw_last_error(api, "WaitForSingleObject", None).into());
        }
        let mut exit_code_slot = alloc_uint32();
        if api.get_exit_code_process(process, &mut exit_code_slot) == 0 {
            return Err(throw_last_error(api, "GetExitCodeProcess", None).into());
        }
        Ok(decode_uint32(&exit_code_slot))
    })();
    api.close_handle(process);
    result
}

fn create_kill_on_close_job(api: &impl Win32ProcessBindings) -> ProcessResult<NativePtr> {
    let job = api.create_job_object_w();
    if is_null_ptr(job) {
        return Err(throw_last_error(api, "CreateJobObjectW", None).into());
    }
    let mut information = vec![0u8; JOB_OBJECT_EXTENDED_LIMIT_SIZE];
    information[JOB_OBJECT_EXTENDED_LIMIT_FLAGS_OFFSET..JOB_OBJECT_EXTENDED_LIMIT_FLAGS_OFFSET + 4]
        .copy_from_slice(&JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE.to_le_bytes());
    if api.set_information_job_object(job, JOB_OBJECT_EXTENDED_LIMIT_INFORMATION, &information) == 0
    {
        let win32_code = api.get_last_error();
        api.close_handle(job);
        return Err(throw_win32(api, "SetInformationJobObject", win32_code, None).into());
    }
    Ok(job)
}

/// Native stdio handles plus the single additional descriptor selected by the launcher.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InheritedControlPipe {
    pub file_descriptor: ControlFileDescriptor7,
    pub handle: NativePtr,
}

/// Native stdio handles plus the fd-7 control pipe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InheritedControlStdio {
    pub stdin: NativePtr,
    pub stdout: NativePtr,
    pub stderr: NativePtr,
    pub control: InheritedControlPipe,
}

#[derive(Debug, Clone, Copy)]
struct ProcessStandardHandles {
    stdin: NativePtr,
    stdout: NativePtr,
    stderr: NativePtr,
    control: Option<InheritedControlPipe>,
}

const UV_INVALID_OS_FILE_HANDLE: u64 = 0xffff_ffff_ffff_ffff;
const UV_INVALID_FILE_DESCRIPTOR: u64 = 0xffff_ffff_ffff_fffe;
const FILE_TYPE_CHAR: u32 = 2;
const FILE_TYPE_PIPE: u32 = 3;

/// Encode the CRT's descriptor table before the child runtime allocates descriptors.
///
/// Supported Windows targets use 64-bit handles. Empty slots remain closed, and
/// the returned allocation input must remain alive until CreateProcess returns.
pub fn inherited_control_stdio(
    api: &impl Win32ProcessBindings,
    stdio: InheritedControlStdio,
) -> ProcessResult<Vec<u8>> {
    let control_fd = stdio.control.file_descriptor.value() as u32;
    let count = control_fd + 1;
    let mut slots = Vec::with_capacity(4);
    // Preserve the oracle's observable GetFileType ordering: stdin, stdout,
    // stderr, then control; the control kind is rejected while it is visited.
    for (fd, handle) in [
        (0, stdio.stdin),
        (1, stdio.stdout),
        (2, stdio.stderr),
        (control_fd, stdio.control.handle),
    ] {
        let kind = api.get_file_type(handle);
        if fd == control_fd && kind != FILE_TYPE_PIPE {
            return Err(ProcessError::Message(
                "subprocess control descriptor is not a Windows pipe".to_string(),
            ));
        }
        slots.push((
            fd,
            handle,
            CRT_FOPEN
                | match kind {
                    FILE_TYPE_PIPE => CRT_FPIPE,
                    FILE_TYPE_CHAR => CRT_FDEV,
                    _ => 0,
                },
        ));
    }
    Ok(encode_crt_descriptor_table(count, &slots))
}

fn inherited_standard_handles(
    api: &impl Win32ProcessBindings,
    control_file_descriptor: Option<ControlFileDescriptor7>,
) -> ProcessResult<ProcessStandardHandles> {
    let get = |selector: i32, label: &str| -> ProcessResult<NativePtr> {
        let handle = api.get_std_handle(selector);
        if !is_null_ptr(handle) {
            return Ok(handle);
        }
        Err(throw_last_error(api, "GetStdHandle", Some(format!("null {label} handle"))).into())
    };
    Ok(ProcessStandardHandles {
        stdin: get(STD_INPUT_HANDLE, "stdin")?,
        stdout: get(STD_OUTPUT_HANDLE, "stdout")?,
        stderr: get(STD_ERROR_HANDLE, "stderr")?,
        control: control_file_descriptor
            .map(|fd| {
                descriptor_handle(api, fd.value(), "control").map(|handle| InheritedControlPipe {
                    file_descriptor: fd,
                    handle,
                })
            })
            .transpose()?,
    })
}

fn descriptor_handle(
    api: &impl Win32ProcessBindings,
    file_descriptor: i32,
    label: &str,
) -> ProcessResult<NativePtr> {
    let handle = api.uv_get_osfhandle(file_descriptor).unwrap_or(0);
    if is_null_ptr(handle)
        || handle == UV_INVALID_OS_FILE_HANDLE
        || handle == UV_INVALID_FILE_DESCRIPTOR
    {
        return Err(ProcessError::Message(format!(
            "uv_get_osfhandle returned an invalid handle for target {label} fd {file_descriptor}"
        )));
    }
    Ok(handle)
}

fn target_carrier_handles(
    api: &impl CurrentTokenProcessBindings,
    descriptors: CurrentTokenStdioFileDescriptors,
) -> ProcessResult<ProcessStandardHandles> {
    Ok(ProcessStandardHandles {
        stdin: descriptor_handle(api, descriptors.stdin, "stdin")?,
        stdout: descriptor_handle(api, descriptors.stdout, "stdout")?,
        stderr: descriptor_handle(api, descriptors.stderr, "stderr")?,
        control: descriptors
            .control
            .map(|fd| {
                descriptor_handle(api, fd.value(), "control").map(|handle| InheritedControlPipe {
                    file_descriptor: fd,
                    handle,
                })
            })
            .transpose()?,
    })
}

/// Shared suspended-create, Job-assignment, and resume lifecycle.
fn spawn_job_process(
    api: &impl Win32ProcessBindings,
    command: &WideString,
    cwd: &WideString,
    resolve_stdio: impl FnOnce() -> ProcessResult<ProcessStandardHandles>,
    create_name: &'static str,
    create: impl FnOnce(&NativeAllocation, &mut NativeAllocation) -> i32,
) -> ProcessResult<SpawnedJobProcess> {
    let job = create_kill_on_close_job(api)?;
    let mut enabled = Vec::new();
    let mut process_info = alloc_process_info();
    let mut created = 0;
    let mut create_failure_code = 0;
    let preparation = (|| -> ProcessResult<()> {
        let stdio = resolve_stdio()?;
        let mut inherited = vec![
            (stdio.stdin, "stdin"),
            (stdio.stdout, "stdout"),
            (stdio.stderr, "stderr"),
        ];
        if let Some(control) = stdio.control {
            inherited.push((control.handle, "control"));
        }
        for (handle, label) in inherited {
            if api.set_handle_information(handle, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) == 0 {
                return Err(throw_last_error(
                    api,
                    "SetHandleInformation",
                    Some(format!("{label} (enable inherit)")),
                )
                .into());
            }
            enabled.push(handle);
        }
        let control_bytes = if let Some(control) = stdio.control {
            Some(inherited_control_stdio(
                api,
                InheritedControlStdio {
                    stdin: stdio.stdin,
                    stdout: stdio.stdout,
                    stderr: stdio.stderr,
                    control,
                },
            )?)
        } else {
            None
        };
        let control_block = control_bytes.as_deref().map(NativeAllocation::copied);
        let mut startup_info = alloc_startup_info();
        encode_startup_info(
            &mut startup_info,
            startup_fields(
                stdio.stdin,
                stdio.stdout,
                stdio.stderr,
                control_block.as_ref(),
            ),
        );
        created = create(&startup_info, &mut process_info);
        if created == 0 {
            create_failure_code = api.get_last_error();
        }
        Ok(())
    })();
    for handle in enabled {
        // The runner spawns nothing else; cleanup failure must not mask the child.
        api.set_handle_information(handle, HANDLE_FLAG_INHERIT, 0);
    }
    if let Err(error) = preparation {
        api.close_handle(job);
        return Err(error);
    }
    if created == 0 {
        api.close_handle(job);
        return Err(throw_win32(
            api,
            create_name,
            create_failure_code,
            Some(format!(
                "command: {}, cwd: {}",
                command.to_string_lossy(),
                cwd.to_string_lossy()
            )),
        )
        .into());
    }
    let info = decode_process_info(&process_info);
    if info.h_process.is_none() || info.h_thread.is_none() {
        if let Some(process) = info.h_process {
            api.terminate_process(process, 1);
        }
        api.close_handle(job);
        close_best_effort(api, info.h_thread);
        close_best_effort(api, info.h_process);
        return Err(ProcessError::Message(format!(
            "{create_name} succeeded but returned null process/thread handles (pid {})",
            info.dw_process_id
        )));
    }
    let process = info.h_process.expect("checked process handle");
    let thread = info.h_thread.expect("checked thread handle");
    if api.assign_process_to_job_object(job, process) == 0 {
        let win32_code = api.get_last_error();
        api.terminate_process(process, 1);
        close_best_effort(api, Some(thread));
        close_best_effort(api, Some(process));
        api.close_handle(job);
        return Err(throw_win32(
            api,
            "AssignProcessToJobObject",
            win32_code,
            Some(format!("pid {}", info.dw_process_id)),
        )
        .into());
    }
    if api.resume_thread(thread) == u32::MAX {
        let win32_code = api.get_last_error();
        close_best_effort(api, Some(thread));
        close_best_effort(api, Some(process));
        api.close_handle(job);
        return Err(throw_win32(
            api,
            "ResumeThread",
            win32_code,
            Some(format!("pid {}", info.dw_process_id)),
        )
        .into());
    }
    close_best_effort(api, Some(thread));
    Ok(SpawnedJobProcess {
        pid: info.dw_process_id,
        process,
        job,
    })
}

/// Spawn a restricted-token process suspended with hidden initial windows,
/// assign its Job, then resume it.
///
/// The returned process and Job handles are caller-owned. The target
/// environment is inherited because the sandbox mutates its process environment
/// before the call.
pub fn spawn_inherited_job_process(
    api: &impl Win32ProcessBindings,
    options: &RestrictedProcessSpawnOptions,
) -> ProcessResult<SpawnedJobProcess> {
    let args = options
        .args
        .iter()
        .map(|arg| arg.as_units())
        .collect::<Vec<_>>();
    let command_line =
        WideString::from_units(build_command_line_wide(options.command.as_units(), &args));
    spawn_job_process(
        api,
        &options.command,
        &options.cwd,
        || inherited_standard_handles(api, options.control_file_descriptor),
        "CreateProcessAsUserW",
        |startup_info, process_info| {
            api.create_process_as_user_w(
                options.token,
                None,
                &command_line,
                1,
                CREATE_SUSPENDED,
                Some(&options.cwd),
                startup_info,
                process_info,
            )
        },
    )
}

/// Spawn an ordinary process suspended with hidden initial windows, assign its
/// Job, then resume it.
pub fn spawn_current_token_job_process(
    api: &impl CurrentTokenProcessBindings,
    options: &CurrentTokenProcessSpawnOptions,
) -> ProcessResult<SpawnedJobProcess> {
    let args = options
        .args
        .iter()
        .map(|arg| arg.as_units())
        .collect::<Vec<_>>();
    let command_line =
        WideString::from_units(build_command_line_wide(options.command.as_units(), &args));
    let environment = encode_windows_environment(&options.env);
    spawn_job_process(
        api,
        &options.command,
        &options.cwd,
        || target_carrier_handles(api, options.stdio),
        "CreateProcessW",
        |startup_info, process_info| {
            api.create_process_w(
                Some(&options.application_name),
                &command_line,
                1,
                CREATE_SUSPENDED | CREATE_UNICODE_ENVIRONMENT,
                Some(&environment),
                Some(&options.cwd),
                startup_info,
                process_info,
            )
        },
    )
}

/// Verify that an unnamed kill-on-close Job can be created and released now.
pub fn probe_current_token_job_support(
    api: &impl CurrentTokenProcessBindings,
) -> ProcessResult<()> {
    let job = create_kill_on_close_job(api)?;
    close_handle_checked(api, job, "current-token Job capability probe")
}

/// Poll one process handle without blocking.
pub fn poll_process_exit(
    api: &impl Win32ProcessBindings,
    process: NativePtr,
) -> ProcessResult<Option<u32>> {
    let wait_result = api.wait_for_single_object(process, 0);
    if wait_result == WAIT_TIMEOUT {
        return Ok(None);
    }
    if wait_result == WAIT_FAILED {
        return Err(throw_last_error(api, "WaitForSingleObject", None).into());
    }
    let mut exit_code_slot = alloc_uint32();
    if api.get_exit_code_process(process, &mut exit_code_slot) == 0 {
        return Err(throw_last_error(api, "GetExitCodeProcess", None).into());
    }
    Ok(Some(decode_uint32(&exit_code_slot)))
}

/// Return whether a Job has no active processes.
pub fn is_job_empty(api: &impl Win32ProcessBindings, job: NativePtr) -> ProcessResult<bool> {
    let mut information = vec![0u8; JOB_OBJECT_BASIC_ACCOUNTING_SIZE];
    if api.query_information_job_object(
        job,
        JOB_OBJECT_BASIC_ACCOUNTING_INFORMATION,
        &mut information,
    ) == 0
    {
        return Err(throw_last_error(
            api,
            "QueryInformationJobObject",
            Some("active process count".into()),
        )
        .into());
    }
    let active = u32::from_le_bytes(
        information[JOB_OBJECT_BASIC_ACCOUNTING_ACTIVE_PROCESSES_OFFSET
            ..JOB_OBJECT_BASIC_ACCOUNTING_ACTIVE_PROCESSES_OFFSET + 4]
            .try_into()
            .expect("active process field"),
    );
    Ok(active == 0)
}

/// Terminate every process in a Job.
pub fn terminate_job(
    api: &impl Win32ProcessBindings,
    job: NativePtr,
    exit_code: u32,
) -> ProcessResult<()> {
    if api.terminate_job_object(job, exit_code) == 0 {
        return Err(throw_last_error(api, "TerminateJobObject", None).into());
    }
    Ok(())
}

/// Close a caller-owned handle and report a labelled Win32 failure.
pub fn close_handle_checked(
    api: &impl Win32ProcessBindings,
    handle: NativePtr,
    detail: &str,
) -> ProcessResult<()> {
    if api.close_handle(handle) == 0 {
        return Err(throw_last_error(api, "CloseHandle", Some(detail.to_string())).into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    fn units(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    fn decode(block: &[u16]) -> Vec<String> {
        block
            .split(|unit| *unit == 0)
            .take_while(|part| !part.is_empty())
            .map(|part| String::from_utf16(part).unwrap())
            .collect()
    }

    #[test]
    fn quotes_for_the_windows_argv_parser() {
        // Oracle cases from the source quote spec, verbatim.
        let cases: [(&str, &str); 8] = [
            ("", r#""""#),
            ("a", "a"),
            ("a b", r#""a b""#),
            (r#"a"b"#, r#""a\"b""#),
            (r"a\b", r"a\b"),
            ("a b\\", r#""a b\\""#),
            ("a b\\\\", r#""a b\\\\""#),
            ("a\\\\\"b", r#""a\\\\\"b""#),
        ];
        for (input, expected) in cases {
            assert_eq!(quote_arg(input), expected, "quoting {input:?}");
        }
        assert_eq!(
            build_command_line("C:\\Program Files\\tool.exe", &["a b", "c"]),
            r#""C:\Program Files\tool.exe" "a b" c"#
        );
    }

    #[test]
    fn environment_block_stable_sorts_by_folded_key_and_keeps_case_collisions() {
        let block = encode_environment_block(vec![
            (units("beta"), units("2")),
            (units("ALPHA"), units("1")),
            (units("Path"), units("x")),
            (units("PATH"), units("y")),
        ]);
        assert_eq!(
            decode(&block),
            vec!["ALPHA=1", "beta=2", "Path=x", "PATH=y"]
        );
        assert_eq!(block[block.len() - 1], 0);
    }

    #[test]
    fn environment_block_matches_the_source_spawn_vector() {
        let block = encode_environment_block(vec![
            (units("ZED"), units("last")),
            (units("=C:"), units("C:\\work")),
            (units("alpha"), units("first")),
            (units("ALPHA"), units("same-folded-key")),
            (units("_A"), units("underscore")),
        ]);
        assert_eq!(
            decode(&block),
            vec![
                "=C:=C:\\work",
                "alpha=first",
                "ALPHA=same-folded-key",
                "ZED=last",
                "_A=underscore",
            ]
        );
        assert!(block.ends_with(&[0, 0]));
    }

    #[test]
    fn environment_sort_compares_uppercase_utf16_units_not_scalar_values() {
        let astral = vec![0xD800, 0xDC00];
        let bmp_private_use = vec![0xE000];
        let block = encode_environment_block(vec![
            (bmp_private_use.clone(), units("bmp")),
            (astral.clone(), units("astral")),
        ]);
        let mut expected = astral;
        expected.push(b'=' as u16);
        expected.extend(units("astral"));
        expected.push(0);
        expected.extend(bmp_private_use);
        expected.push(b'=' as u16);
        expected.extend(units("bmp"));
        expected.extend([0, 0]);
        assert_eq!(block, expected);
    }

    #[test]
    fn crt_descriptor_table_matches_the_source_byte_layout() {
        let table = encode_crt_descriptor_table(
            8,
            &[
                (0, 0x11, CRT_FOPEN | CRT_FDEV),
                (1, 0x22, CRT_FOPEN | CRT_FPIPE),
                (2, 0x33, CRT_FOPEN | CRT_FPIPE),
                (7, 0x44, CRT_FOPEN | CRT_FPIPE),
            ],
        );
        assert_eq!(table.len(), 4 + 8 + 8 * 8);
        assert_eq!(u32::from_le_bytes(table[0..4].try_into().unwrap()), 8);
        assert_eq!(table[4], CRT_FOPEN | CRT_FDEV);
        assert_eq!(table[4 + 7], CRT_FOPEN | CRT_FPIPE);
        assert_eq!(table[4 + 3], 0);
        assert_eq!(u64::from_le_bytes(table[12..20].try_into().unwrap()), 0x11);
        assert_eq!(
            u64::from_le_bytes(table[12 + 7 * 8..12 + 7 * 8 + 8].try_into().unwrap()),
            0x44
        );
        assert_eq!(
            u64::from_le_bytes(table[12 + 3 * 8..12 + 3 * 8 + 8].try_into().unwrap()),
            CRT_INVALID_HANDLE
        );
    }

    #[test]
    fn native_layouts_match_the_x64_oracle_offsets() {
        let mut startup = alloc_startup_info();
        encode_startup_info(
            &mut startup,
            StartupInfoInput {
                cb: STARTUPINFOW_SIZE as u32,
                dw_flags: STARTF_USESTDHANDLES | STARTF_USESHOWWINDOW,
                w_show_window: SW_HIDE,
                h_std_input: 10,
                h_std_output: 20,
                h_std_error: 30,
                cb_reserved2: 76,
                lp_reserved2: 40,
            },
        );
        assert_eq!(startup.as_slice()[60..64], 0x101u32.to_le_bytes());
        assert_eq!(startup.as_slice()[64..66], 0u16.to_le_bytes());
        assert_eq!(startup.as_slice()[66..68], 76u16.to_le_bytes());
        assert_eq!(startup.as_slice()[72..80], 40u64.to_le_bytes());
        assert_eq!(startup.as_slice()[80..88], 10u64.to_le_bytes());
        assert_eq!(startup.as_slice()[96..104], 30u64.to_le_bytes());
        let decoded = decode_startup_info(&startup);
        assert_eq!(decoded.h_std_output, 20);
        assert_eq!(decoded.lp_reserved2, 40);

        let mut process = alloc_process_info();
        encode_process_info(
            &mut process,
            ProcessInfoOutput {
                h_process: Some(60),
                h_thread: Some(61),
                dw_process_id: 1234,
                dw_thread_id: 5678,
            },
        );
        assert_eq!(process.as_slice()[0..8], 60u64.to_le_bytes());
        assert_eq!(process.as_slice()[8..16], 61u64.to_le_bytes());
        assert_eq!(process.as_slice()[16..20], 1234u32.to_le_bytes());
        assert_eq!(process.as_slice()[20..24], 5678u32.to_le_bytes());
        assert_eq!(
            decode_process_info(&process),
            ProcessInfoOutput {
                h_process: Some(60),
                h_thread: Some(61),
                dw_process_id: 1234,
                dw_thread_id: 5678,
            }
        );
    }

    #[test]
    fn win32_error_formats_the_api_code_and_detail() {
        assert_eq!(
            Win32Error::new("CreateProcessW", 2, None).to_string(),
            "CreateProcessW failed (Win32 2)"
        );
        assert_eq!(
            Win32Error::new("CloseHandle", 6, Some("job cleanup".to_string())).to_string(),
            "CloseHandle failed (Win32 6): job cleanup"
        );
        assert_eq!(Win32Error::new("CloseHandle", 6, None).code(), WIN32_ERROR);
    }

    #[derive(Default)]
    struct FakeBindings {
        events: RefCell<Vec<String>>,
        commands: RefCell<Vec<String>>,
        environments: RefCell<Vec<Vec<u16>>>,
        startups: RefCell<Vec<StartupInfoInput>>,
        control_tables: RefCell<Vec<Vec<u8>>>,
        creation_flags_seen: RefCell<Vec<u32>>,
        pipe_next: Cell<NativePtr>,
        peek_count: Cell<u32>,
        pipe_data: Vec<u8>,
        create_result: i32,
        create_info: ProcessInfoOutput,
        last_error: u32,
        standard_file_type: u32,
        control_file_type: u32,
        uv_invalid: bool,
        assign_result: i32,
        resume_result: u32,
    }

    impl FakeBindings {
        fn successful() -> Self {
            Self {
                create_result: 1,
                create_info: ProcessInfoOutput {
                    h_process: Some(60),
                    h_thread: Some(61),
                    dw_process_id: 1234,
                    dw_thread_id: 5678,
                },
                pipe_next: Cell::new(1),
                standard_file_type: FILE_TYPE_PIPE,
                control_file_type: FILE_TYPE_PIPE,
                assign_result: 1,
                resume_result: 1,
                ..Self::default()
            }
        }
    }

    fn control_table_bytes(startup: &StartupInfoInput) -> Option<Vec<u8>> {
        if startup.cb_reserved2 == 0 {
            return None;
        }
        assert_ne!(startup.lp_reserved2, 0);
        // SAFETY: the process implementation keeps the NativeAllocation backing
        // this pointer alive for the duration of the create call being tested.
        Some(
            unsafe {
                std::slice::from_raw_parts(
                    startup.lp_reserved2 as usize as *const u8,
                    usize::from(startup.cb_reserved2),
                )
            }
            .to_vec(),
        )
    }

    impl Win32ProcessBindings for FakeBindings {
        fn close_handle(&self, handle: NativePtr) -> i32 {
            self.events.borrow_mut().push(format!("close:{handle}"));
            1
        }
        fn get_last_error(&self) -> u32 {
            self.last_error
        }
        fn get_file_type(&self, handle: NativePtr) -> u32 {
            if handle == 107 {
                self.control_file_type
            } else {
                self.standard_file_type
            }
        }
        fn uv_get_osfhandle(&self, file_descriptor: i32) -> Option<NativePtr> {
            if self.uv_invalid {
                Some(UV_INVALID_OS_FILE_HANDLE)
            } else {
                Some(100 + file_descriptor as u64)
            }
        }
        fn format_message_w(
            &self,
            _flags: u32,
            _message_id: u32,
            _language_id: u32,
            _buffer: &mut [u16],
        ) -> u32 {
            0
        }
        fn create_pipe(
            &self,
            read_handle: &mut NativeAllocation,
            write_handle: &mut NativeAllocation,
            _size: u32,
        ) -> i32 {
            let read = self.pipe_next.get();
            self.pipe_next.set(read + 2);
            read_handle.write_ptr(read);
            write_handle.write_ptr(read + 1);
            1
        }
        fn set_handle_information(&self, _handle: NativePtr, _mask: u32, flags: u32) -> i32 {
            self.events.borrow_mut().push(if flags == 0 {
                "restore".into()
            } else {
                "inherit".into()
            });
            1
        }
        fn create_process_as_user_w(
            &self,
            _token: NativePtr,
            _application_name: Option<&WideString>,
            command_line: &WideString,
            _inherit_handles: i32,
            creation_flags: u32,
            _current_directory: Option<&WideString>,
            startup_info: &NativeAllocation,
            process_info: &mut NativeAllocation,
        ) -> i32 {
            self.events.borrow_mut().push("create".into());
            self.creation_flags_seen.borrow_mut().push(creation_flags);
            let startup = decode_startup_info(startup_info);
            assert_eq!(
                startup.dw_flags,
                STARTF_USESTDHANDLES | STARTF_USESHOWWINDOW
            );
            assert_eq!(startup.w_show_window, SW_HIDE);
            self.commands
                .borrow_mut()
                .push(command_line.to_string_lossy());
            self.startups.borrow_mut().push(startup);
            if let Some(table) = control_table_bytes(&startup) {
                self.control_tables.borrow_mut().push(table);
            }
            encode_process_info(process_info, self.create_info);
            self.create_result
        }
        fn create_process_w(
            &self,
            _application_name: Option<&WideString>,
            command_line: &WideString,
            _inherit_handles: i32,
            creation_flags: u32,
            environment: Option<&[u16]>,
            _current_directory: Option<&WideString>,
            startup_info: &NativeAllocation,
            process_info: &mut NativeAllocation,
        ) -> i32 {
            self.events.borrow_mut().push("create".into());
            self.creation_flags_seen.borrow_mut().push(creation_flags);
            let startup = decode_startup_info(startup_info);
            self.commands
                .borrow_mut()
                .push(command_line.to_string_lossy());
            self.environments
                .borrow_mut()
                .push(environment.expect("current-token environment").to_vec());
            self.startups.borrow_mut().push(startup);
            if let Some(table) = control_table_bytes(&startup) {
                self.control_tables.borrow_mut().push(table);
            }
            encode_process_info(process_info, self.create_info);
            self.create_result
        }
        fn read_file(
            &self,
            _file: NativePtr,
            buffer: &mut [u8],
            bytes_read: &mut NativeAllocation,
        ) -> i32 {
            let count = self.pipe_data.len().min(buffer.len());
            buffer[..count].copy_from_slice(&self.pipe_data[..count]);
            bytes_read.write_u32(count as u32);
            1
        }
        fn peek_named_pipe(&self, _pipe: NativePtr, total_avail: &mut NativeAllocation) -> i32 {
            let peek = self.peek_count.get() + 1;
            self.peek_count.set(peek);
            if peek == 1 && !self.pipe_data.is_empty() {
                total_avail.write_u32(self.pipe_data.len() as u32);
                return 1;
            }
            total_avail.write_u32(0);
            0
        }
        fn wait_for_single_object(&self, _handle: NativePtr, _milliseconds: u32) -> u32 {
            0
        }
        fn get_exit_code_process(
            &self,
            _process: NativePtr,
            exit_code: &mut NativeAllocation,
        ) -> i32 {
            exit_code.write_u32(9);
            1
        }
        fn create_job_object_w(&self) -> NativePtr {
            50
        }
        fn set_information_job_object(
            &self,
            _job: NativePtr,
            _class: u32,
            information: &[u8],
        ) -> i32 {
            assert_eq!(information.len(), JOB_OBJECT_EXTENDED_LIMIT_SIZE);
            assert_eq!(
                u32::from_le_bytes(
                    information[JOB_OBJECT_EXTENDED_LIMIT_FLAGS_OFFSET
                        ..JOB_OBJECT_EXTENDED_LIMIT_FLAGS_OFFSET + 4]
                        .try_into()
                        .unwrap()
                ),
                JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
            );
            1
        }
        fn query_information_job_object(
            &self,
            _job: NativePtr,
            _class: u32,
            information: &mut [u8],
        ) -> i32 {
            information[JOB_OBJECT_BASIC_ACCOUNTING_ACTIVE_PROCESSES_OFFSET
                ..JOB_OBJECT_BASIC_ACCOUNTING_ACTIVE_PROCESSES_OFFSET + 4]
                .copy_from_slice(&0u32.to_le_bytes());
            1
        }
        fn assign_process_to_job_object(&self, job: NativePtr, process: NativePtr) -> i32 {
            assert_eq!((job, process), (50, 60));
            self.events.borrow_mut().push("assign".into());
            self.assign_result
        }
        fn resume_thread(&self, thread: NativePtr) -> u32 {
            assert_eq!(thread, 61);
            self.events.borrow_mut().push("resume".into());
            self.resume_result
        }
        fn terminate_process(&self, process: NativePtr, exit_code: u32) -> i32 {
            self.events
                .borrow_mut()
                .push(format!("terminate:{process}:{exit_code}"));
            1
        }
        fn terminate_job_object(&self, _job: NativePtr, _exit_code: u32) -> i32 {
            1
        }
        fn get_std_handle(&self, std_handle: i32) -> NativePtr {
            (100 - std_handle) as NativePtr
        }
    }

    fn restricted_options(
        control: Option<ControlFileDescriptor7>,
    ) -> RestrictedProcessSpawnOptions {
        RestrictedProcessSpawnOptions {
            command: "cmd.exe".into(),
            args: vec!["/c".into(), "exit".into(), "0".into()],
            cwd: "C:\\work".into(),
            token: 70,
            control_file_descriptor: control,
        }
    }

    #[test]
    fn inherited_spawn_creates_suspended_assigns_job_then_resumes() {
        let api = FakeBindings::successful();
        let child = spawn_inherited_job_process(&api, &restricted_options(None)).unwrap();
        assert_eq!(
            child,
            SpawnedJobProcess {
                pid: 1234,
                process: 60,
                job: 50,
            }
        );
        let events = api.events.borrow();
        let create = events.iter().position(|event| event == "create").unwrap();
        let assign = events.iter().position(|event| event == "assign").unwrap();
        let resume = events.iter().position(|event| event == "resume").unwrap();
        assert!(create < assign && assign < resume);
        assert_eq!(events.iter().filter(|event| *event == "inherit").count(), 3);
        assert_eq!(events.iter().filter(|event| *event == "restore").count(), 3);
    }

    #[test]
    fn inherited_spawn_inherits_fd7_control_pipe() {
        let api = FakeBindings::successful();
        let child =
            spawn_inherited_job_process(&api, &restricted_options(Some(ControlFileDescriptor7)))
                .unwrap();
        assert_eq!(child.pid, 1234);
        let events = api.events.borrow();
        assert_eq!(events.iter().filter(|event| *event == "inherit").count(), 4);
        assert_eq!(events.iter().filter(|event| *event == "restore").count(), 4);
    }

    fn current_options(control: Option<ControlFileDescriptor7>) -> CurrentTokenProcessSpawnOptions {
        CurrentTokenProcessSpawnOptions {
            command: "probe.exe".into(),
            args: vec![],
            cwd: "C:\\work".into(),
            application_name: "C:\\resolved\\probe.exe".into(),
            env: vec![],
            stdio: CurrentTokenStdioFileDescriptors {
                stdin: 4,
                stdout: 5,
                stderr: 6,
                control,
            },
        }
    }

    #[test]
    fn ordinary_spawn_passes_exact_command_environment_and_carrier_handles() {
        let api = FakeBindings::successful();
        let mut options = current_options(None);
        options.args = vec!["literal $VALUE".into(), "a b".into()];
        options.env = vec![
            ("ZED".into(), "last".into()),
            ("=C:".into(), "C:\\work".into()),
            ("alpha".into(), "first".into()),
            ("ALPHA".into(), "same-folded-key".into()),
            ("_A".into(), "underscore".into()),
        ];
        let child = spawn_current_token_job_process(&api, &options).unwrap();
        assert_eq!(child.pid, 1234);
        assert_eq!(
            api.commands.borrow().as_slice(),
            ["probe.exe \"literal $VALUE\" \"a b\""]
        );
        assert_eq!(
            api.creation_flags_seen.borrow().as_slice(),
            [CREATE_SUSPENDED | CREATE_UNICODE_ENVIRONMENT]
        );
        assert_eq!(
            decode(&api.environments.borrow()[0]),
            vec![
                "=C:=C:\\work",
                "alpha=first",
                "ALPHA=same-folded-key",
                "ZED=last",
                "_A=underscore",
            ]
        );
        let startup = api.startups.borrow()[0];
        assert_eq!(startup.h_std_input, 104);
        assert_eq!(startup.h_std_output, 105);
        assert_eq!(startup.h_std_error, 106);
        assert_eq!(startup.cb_reserved2, 0);
    }

    #[test]
    fn ordinary_control_pipe_uses_exact_crt_table_and_restores_inheritance() {
        let api = FakeBindings {
            standard_file_type: FILE_TYPE_CHAR,
            ..FakeBindings::successful()
        };
        let child =
            spawn_current_token_job_process(&api, &current_options(Some(ControlFileDescriptor7)))
                .unwrap();
        assert_eq!(child.pid, 1234);
        let tables = api.control_tables.borrow();
        assert_eq!(tables.len(), 1);
        let table = &tables[0];
        assert_eq!(table.len(), 76);
        assert_eq!(u32::from_le_bytes(table[0..4].try_into().unwrap()), 8);
        assert_eq!(&table[4..12], &[65, 65, 65, 0, 0, 0, 0, 9]);
        assert_eq!(
            u64::from_le_bytes(table[12 + 7 * 8..12 + 7 * 8 + 8].try_into().unwrap()),
            107
        );
        assert_eq!(
            u64::from_le_bytes(table[12 + 3 * 8..12 + 3 * 8 + 8].try_into().unwrap()),
            CRT_INVALID_HANDLE
        );
        let events = api.events.borrow();
        assert_eq!(events.iter().filter(|event| *event == "inherit").count(), 4);
        assert_eq!(events.iter().filter(|event| *event == "restore").count(), 4);
    }

    #[test]
    fn control_pipe_type_is_rejected_before_target_creation() {
        let api = FakeBindings {
            control_file_type: 1,
            ..FakeBindings::successful()
        };
        let error =
            spawn_current_token_job_process(&api, &current_options(Some(ControlFileDescriptor7)))
                .unwrap_err();
        assert_eq!(
            error.to_string(),
            "subprocess control descriptor is not a Windows pipe"
        );
        assert!(api.commands.borrow().is_empty());
        assert!(api.events.borrow().iter().any(|event| event == "close:50"));
    }

    #[test]
    fn invalid_carrier_descriptor_is_rejected_before_target_creation() {
        let api = FakeBindings {
            uv_invalid: true,
            ..FakeBindings::successful()
        };
        let error = spawn_current_token_job_process(&api, &current_options(None)).unwrap_err();
        assert_eq!(
            error.to_string(),
            "uv_get_osfhandle returned an invalid handle for target stdin fd 4"
        );
        assert!(api.commands.borrow().is_empty());
        assert!(api.events.borrow().iter().any(|event| event == "close:50"));
    }

    #[test]
    fn piped_spawn_success_returns_caller_owned_reads_and_closes_child_ends() {
        let api = FakeBindings::successful();
        let child = spawn_piped_process(&api, &restricted_options(None)).unwrap();
        assert_eq!(
            child,
            SpawnedPipedProcess {
                pid: 1234,
                process: 60,
                stdout_read: 3,
                stderr_read: 5,
            }
        );
        assert_eq!(api.creation_flags_seen.borrow().as_slice(), [0]);
        let events = api.events.borrow();
        let closes = events
            .iter()
            .filter(|event| event.starts_with("close:"))
            .cloned()
            .collect::<Vec<_>>();
        assert_eq!(
            closes,
            vec!["close:1", "close:2", "close:4", "close:6", "close:61"]
        );
    }

    #[test]
    fn piped_create_failure_closes_all_six_pipe_handles_in_insertion_order() {
        let api = FakeBindings {
            create_result: 0,
            last_error: 5,
            ..FakeBindings::successful()
        };
        let error = spawn_piped_process(&api, &restricted_options(None)).unwrap_err();
        assert!(matches!(
            error,
            ProcessError::Win32(Win32Error { ref api, win32_code: 5, .. })
                if api == "CreateProcessAsUserW"
        ));
        let events = api.events.borrow();
        let closes = events
            .iter()
            .filter(|event| event.starts_with("close:"))
            .cloned()
            .collect::<Vec<_>>();
        assert_eq!(
            closes,
            vec![
                "close:1", "close:2", "close:3", "close:4", "close:5", "close:6"
            ]
        );
    }

    #[test]
    fn job_assignment_failure_terminates_then_closes_thread_process_job() {
        let api = FakeBindings {
            assign_result: 0,
            last_error: 5,
            ..FakeBindings::successful()
        };
        let error = spawn_inherited_job_process(&api, &restricted_options(None)).unwrap_err();
        assert!(matches!(
            error,
            ProcessError::Win32(Win32Error { ref api, win32_code: 5, .. })
                if api == "AssignProcessToJobObject"
        ));
        let events = api.events.borrow();
        let teardown = events
            .iter()
            .filter(|event| event.starts_with("close:") || event.starts_with("terminate:"))
            .cloned()
            .collect::<Vec<_>>();
        assert_eq!(
            teardown,
            vec!["terminate:60:1", "close:61", "close:60", "close:50"]
        );
    }

    #[test]
    fn resume_failure_closes_thread_process_and_job_without_terminating() {
        let api = FakeBindings {
            resume_result: u32::MAX,
            last_error: 5,
            ..FakeBindings::successful()
        };
        let error = spawn_inherited_job_process(&api, &restricted_options(None)).unwrap_err();
        assert!(matches!(
            error,
            ProcessError::Win32(Win32Error { ref api, win32_code: 5, .. })
                if api == "ResumeThread"
        ));
        let events = api.events.borrow();
        assert!(!events.iter().any(|event| event.starts_with("terminate:")));
        let closes = events
            .iter()
            .filter(|event| event.starts_with("close:"))
            .cloned()
            .collect::<Vec<_>>();
        assert_eq!(closes, vec!["close:61", "close:60", "close:50"]);
    }

    #[tokio::test]
    async fn drain_pipe_reads_available_bytes_stops_at_broken_pipe_and_closes() {
        let api = FakeBindings {
            pipe_data: b"a".to_vec(),
            last_error: ERROR_BROKEN_PIPE,
            ..FakeBindings::successful()
        };
        assert_eq!(drain_pipe(&api, 70).await.unwrap(), b"a");
        assert!(api.events.borrow().iter().any(|event| event == "close:70"));
    }

    #[test]
    fn create_failure_captures_error_before_restore_and_closes_job() {
        let api = FakeBindings {
            create_result: 0,
            create_info: ProcessInfoOutput {
                h_process: None,
                h_thread: None,
                dw_process_id: 0,
                dw_thread_id: 0,
            },
            last_error: 87,
            ..FakeBindings::default()
        };
        let error = spawn_inherited_job_process(&api, &restricted_options(None)).unwrap_err();
        assert!(matches!(
            error,
            ProcessError::Win32(Win32Error { ref api, win32_code: 87, .. }) if api == "CreateProcessAsUserW"
        ));
        assert!(api.events.borrow().iter().any(|event| event == "close:50"));
    }

    #[test]
    fn wait_always_closes_process_and_returns_exit_code() {
        let api = FakeBindings::successful();
        assert_eq!(wait_for_process_exit(&api, 60).unwrap(), 9);
        assert!(api.events.borrow().iter().any(|event| event == "close:60"));
    }

    #[test]
    fn job_queries_and_control_operations_use_oracle_constants() {
        let api = FakeBindings::successful();
        assert!(is_job_empty(&api, 50).unwrap());
        terminate_job(&api, 50, 3).unwrap();
        probe_current_token_job_support(&api).unwrap();
    }
}
