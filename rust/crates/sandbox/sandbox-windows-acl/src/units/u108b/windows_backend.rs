//! Native Windows backend implementing the ACL/token and restricted-process
//! seams through `windows-sys`.
//!
//! Every raw handle is stored in the crate's opaque `u64` representation only
//! at the portable boundary. Inside this module the original Win32 pointer type
//! is reconstructed immediately before the owning API call.

use super::super::u108a::NativePtr;
use super::super::u108c::spawn::{
    RestrictedProcessSpawner, RestrictedSpawnOptions, SpawnedInherited, SpawnedNative,
    build_command_line,
};
use super::ffi::{AclError, AclResult, Win32Bindings, throw_last_error, throw_win32};
use std::collections::HashSet;
use std::ffi::c_void;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Security::Authorization::*;
use windows_sys::Win32::Security::*;
use windows_sys::Win32::Storage::FileSystem::*;
use windows_sys::Win32::System::Console::{
    GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, SetConsoleCtrlHandler,
};
use windows_sys::Win32::System::Diagnostics::Debug::{
    FORMAT_MESSAGE_FROM_SYSTEM, FORMAT_MESSAGE_IGNORE_INSERTS, FormatMessageW,
};
use windows_sys::Win32::System::Environment::SetEnvironmentVariableW;
use windows_sys::Win32::System::JobObjects::*;
use windows_sys::Win32::System::Memory::LocalAlloc;
use windows_sys::Win32::System::Pipes::{CreatePipe, PeekNamedPipe};
use windows_sys::Win32::System::Threading::*;

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

fn as_handle(value: NativePtr) -> HANDLE {
    value as usize as HANDLE
}

fn as_ptr<T>(value: *mut T) -> NativePtr {
    value as usize as NativePtr
}

fn null_handle(value: HANDLE) -> bool {
    value.is_null()
}

/// The process-local native backend. It is stateless like the oracle's cached
/// Koffi binding table; every call resolves directly against system DLLs.
#[derive(Debug, Default, Clone, Copy)]
pub struct WindowsBackend;

impl WindowsBackend {
    pub fn new() -> Self {
        Self
    }
}

impl Win32Bindings for WindowsBackend {
    fn get_last_error(&self) -> u32 {
        unsafe { GetLastError() }
    }

    fn error_text(&self, win32_code: u32) -> String {
        let mut buffer = vec![0u16; 1024];
        let length = unsafe {
            FormatMessageW(
                FORMAT_MESSAGE_FROM_SYSTEM | FORMAT_MESSAGE_IGNORE_INSERTS,
                null(),
                win32_code,
                0,
                buffer.as_mut_ptr(),
                buffer.len() as u32,
                null(),
            )
        };
        if length == 0 {
            return String::new();
        }
        String::from_utf16_lossy(&buffer[..length as usize])
            .trim()
            .to_owned()
    }

    fn close_handle(&self, handle: NativePtr) -> i32 {
        unsafe { CloseHandle(as_handle(handle)) }
    }

    fn open_process(&self, desired_access: u32, inherit_handle: i32, pid: u32) -> NativePtr {
        as_ptr(unsafe { OpenProcess(desired_access, inherit_handle, pid) })
    }

    fn open_process_token(
        &self,
        process: NativePtr,
        desired_access: u32,
        token_handle: &mut NativePtr,
    ) -> i32 {
        let mut out = null_mut();
        let result = unsafe { OpenProcessToken(as_handle(process), desired_access, &mut out) };
        *token_handle = as_ptr(out);
        result
    }

    fn local_alloc(&self, flags: u32, bytes: usize) -> NativePtr {
        as_ptr(unsafe { LocalAlloc(flags, bytes) })
    }

    fn local_free(&self, memory: NativePtr) -> NativePtr {
        as_ptr(unsafe { LocalFree(memory as usize as HLOCAL) })
    }

    fn read_memory(&self, ptr: NativePtr, offset: usize, len: usize) -> Option<Vec<u8>> {
        if ptr == 0 {
            return None;
        }
        let mut out = vec![0u8; len];
        // SAFETY: callers pass live Win32 allocations owned by the security
        // descriptor/token operation and a length bounded by that allocation's
        // own header. This backend never writes through the source pointer.
        unsafe {
            std::ptr::copy_nonoverlapping(
                (ptr as usize as *const u8).add(offset),
                out.as_mut_ptr(),
                len,
            );
        }
        Some(out)
    }

    fn convert_string_sid_to_sid_w(&self, string_sid: &str, sid: &mut NativePtr) -> i32 {
        let text = wide(string_sid);
        let mut out = null_mut();
        let result = unsafe { ConvertStringSidToSidW(text.as_ptr(), &mut out) };
        *sid = as_ptr(out);
        result
    }

    fn create_well_known_sid(&self, kind: u32, sid: NativePtr, size: &mut u32) -> i32 {
        unsafe { CreateWellKnownSid(kind as i32, null_mut(), sid as usize as PSID, size) }
    }

    fn is_valid_sid(&self, sid: NativePtr) -> i32 {
        unsafe { IsValidSid(sid as usize as PSID) }
    }

    fn get_length_sid(&self, sid: NativePtr) -> u32 {
        unsafe { GetLengthSid(sid as usize as PSID) }
    }

    fn copy_sid(&self, length: u32, destination: NativePtr, source: NativePtr) -> i32 {
        unsafe {
            CopySid(
                length,
                destination as usize as PSID,
                source as usize as PSID,
            )
        }
    }

    fn get_token_information(
        &self,
        token: NativePtr,
        class: u32,
        info: Option<&mut [u8]>,
        needed: &mut u32,
    ) -> i32 {
        let (ptr, len) = match info {
            Some(buffer) => (buffer.as_mut_ptr().cast::<c_void>(), buffer.len() as u32),
            None => (null_mut(), 0),
        };
        unsafe { GetTokenInformation(as_handle(token), class as i32, ptr, len, needed) }
    }

    fn set_token_information(&self, token: NativePtr, class: u32, info: &[u8]) -> i32 {
        unsafe {
            SetTokenInformation(
                as_handle(token),
                class as i32,
                info.as_ptr().cast::<c_void>(),
                info.len() as u32,
            )
        }
    }

    fn create_restricted_token(
        &self,
        existing: NativePtr,
        flags: u32,
        disable_count: u32,
        delete_privilege_count: u32,
        restrict_count: u32,
        restricting_sids: &[u8],
        new_token: &mut NativePtr,
    ) -> i32 {
        let mut sids = Vec::with_capacity(restrict_count as usize);
        for index in 0..restrict_count as usize {
            let offset = index * 16;
            let sid = restricting_sids
                .get(offset..offset + 8)
                .and_then(|bytes| <[u8; 8]>::try_from(bytes).ok())
                .map(u64::from_le_bytes)
                .unwrap_or(0);
            sids.push(SID_AND_ATTRIBUTES {
                Sid: sid as usize as PSID,
                Attributes: 0,
            });
        }
        let mut out = null_mut();
        let result = unsafe {
            CreateRestrictedToken(
                as_handle(existing),
                flags,
                disable_count,
                null(),
                delete_privilege_count,
                null(),
                restrict_count,
                if sids.is_empty() {
                    null()
                } else {
                    sids.as_ptr()
                },
                &mut out,
            )
        };
        *new_token = as_ptr(out);
        result
    }

    fn set_entries_in_acl_w(
        &self,
        count: u32,
        entries: &[u8],
        old_acl: Option<NativePtr>,
        new_acl: &mut NativePtr,
    ) -> u32 {
        fn u32_at(bytes: &[u8], offset: usize) -> u32 {
            u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap_or([0; 4]))
        }
        fn u64_at(bytes: &[u8], offset: usize) -> u64 {
            u64::from_le_bytes(bytes[offset..offset + 8].try_into().unwrap_or([0; 8]))
        }
        let mut native = Vec::with_capacity(count as usize);
        for index in 0..count as usize {
            let at = index * 48;
            native.push(EXPLICIT_ACCESS_W {
                grfAccessPermissions: u32_at(entries, at),
                grfAccessMode: u32_at(entries, at + 4) as i32,
                grfInheritance: u32_at(entries, at + 8),
                Trustee: TRUSTEE_W {
                    pMultipleTrustee: u64_at(entries, at + 16) as usize as *mut TRUSTEE_W,
                    MultipleTrusteeOperation: u32_at(entries, at + 24) as i32,
                    TrusteeForm: u32_at(entries, at + 28) as i32,
                    TrusteeType: u32_at(entries, at + 32) as i32,
                    ptstrName: u64_at(entries, at + 40) as usize as windows_sys::core::PWSTR,
                },
            });
        }
        let mut out: *mut ACL = null_mut();
        let result = unsafe {
            SetEntriesInAclW(
                count,
                if native.is_empty() {
                    null()
                } else {
                    native.as_ptr()
                },
                old_acl.map_or(null(), |ptr| ptr as usize as *const ACL),
                &mut out,
            )
        };
        *new_acl = as_ptr(out);
        result
    }

    fn initialize_acl(&self, acl: NativePtr, length: u32, revision: u32) -> i32 {
        unsafe { InitializeAcl(acl as usize as *mut ACL, length, revision) }
    }

    fn add_mandatory_ace(
        &self,
        acl: NativePtr,
        revision: u32,
        ace_flags: u32,
        policy: u32,
        sid: NativePtr,
    ) -> i32 {
        unsafe {
            AddMandatoryAce(
                acl as usize as *mut ACL,
                revision,
                ace_flags,
                policy,
                sid as usize as PSID,
            )
        }
    }

    fn set_named_security_info_w(
        &self,
        path: &str,
        object_type: u32,
        information: u32,
        dacl: Option<NativePtr>,
        sacl: Option<NativePtr>,
    ) -> u32 {
        let path = wide(path);
        unsafe {
            SetNamedSecurityInfoW(
                path.as_ptr(),
                object_type as i32,
                information,
                null_mut(),
                null_mut(),
                dacl.map_or(null(), |ptr| ptr as usize as *const ACL),
                sacl.map_or(null(), |ptr| ptr as usize as *const ACL),
            )
        }
    }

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
    ) -> u32 {
        let path = wide(path);
        let mut owner_out = null_mut();
        let mut group_out = null_mut();
        let mut dacl_out: *mut ACL = null_mut();
        let mut sacl_out: *mut ACL = null_mut();
        let mut descriptor_out = null_mut();
        let result = unsafe {
            GetNamedSecurityInfoW(
                path.as_ptr(),
                object_type as i32,
                information,
                &mut owner_out,
                &mut group_out,
                &mut dacl_out,
                &mut sacl_out,
                &mut descriptor_out,
            )
        };
        *owner = as_ptr(owner_out);
        *group = as_ptr(group_out);
        *dacl = as_ptr(dacl_out);
        *sacl = as_ptr(sacl_out);
        *descriptor = as_ptr(descriptor_out);
        result
    }

    fn get_temp_path_w(&self, buffer: &mut [u16]) -> u32 {
        unsafe { GetTempPathW(buffer.len() as u32, buffer.as_mut_ptr()) }
    }

    fn set_environment_variable_w(&self, name: &str, value: &str) -> i32 {
        let name = wide(name);
        let value = wide(value);
        unsafe { SetEnvironmentVariableW(name.as_ptr(), value.as_ptr()) }
    }

    fn set_console_ctrl_handler_null(&self, add: i32) -> i32 {
        unsafe { SetConsoleCtrlHandler(None, add) }
    }

    fn create_file_w(
        &self,
        file_name: &str,
        desired_access: u32,
        share_mode: u32,
        creation_disposition: u32,
        flags_and_attributes: u32,
    ) -> NativePtr {
        let file_name = wide(file_name);
        as_ptr(unsafe {
            CreateFileW(
                file_name.as_ptr(),
                desired_access,
                share_mode,
                null(),
                creation_disposition,
                flags_and_attributes,
                null_mut(),
            )
        })
    }

    fn lock_file_ex(
        &self,
        file: NativePtr,
        flags: u32,
        bytes_low: u32,
        bytes_high: u32,
        _overlapped: &[u8; 32],
    ) -> i32 {
        let mut overlapped = windows_sys::Win32::System::IO::OVERLAPPED::default();
        unsafe {
            LockFileEx(
                as_handle(file),
                flags,
                0,
                bytes_low,
                bytes_high,
                &mut overlapped,
            )
        }
    }

    fn unlock_file_ex(
        &self,
        file: NativePtr,
        bytes_low: u32,
        bytes_high: u32,
        _overlapped: &[u8; 32],
    ) -> i32 {
        let mut overlapped = windows_sys::Win32::System::IO::OVERLAPPED::default();
        unsafe { UnlockFileEx(as_handle(file), 0, bytes_low, bytes_high, &mut overlapped) }
    }
}

#[derive(Clone, Copy)]
struct PipePair {
    read: NativePtr,
    write: NativePtr,
}

fn close_best_effort(backend: &WindowsBackend, handle: NativePtr) {
    if handle != 0 {
        backend.close_handle(handle);
    }
}

fn create_pipe(backend: &WindowsBackend, owned: &mut HashSet<NativePtr>) -> AclResult<PipePair> {
    let mut read = null_mut();
    let mut write = null_mut();
    if unsafe { CreatePipe(&mut read, &mut write, null(), 0) } == 0 {
        return throw_last_error(backend, "CreatePipe", None);
    }
    let pair = PipePair {
        read: as_ptr(read),
        write: as_ptr(write),
    };
    if pair.read == 0 || pair.write == 0 {
        close_best_effort(backend, pair.read);
        close_best_effort(backend, pair.write);
        return throw_last_error(backend, "CreatePipe", Some("null pipe handle"));
    }
    owned.insert(pair.read);
    owned.insert(pair.write);
    Ok(pair)
}

fn close_owned(backend: &WindowsBackend, owned: &mut HashSet<NativePtr>, handle: NativePtr) {
    if owned.remove(&handle) {
        backend.close_handle(handle);
    }
}

fn close_all_owned(backend: &WindowsBackend, owned: &mut HashSet<NativePtr>) {
    for handle in owned.drain() {
        backend.close_handle(handle);
    }
}

fn startup_info(input: HANDLE, output: HANDLE, error: HANDLE) -> STARTUPINFOW {
    let mut startup = STARTUPINFOW::default();
    startup.cb = size_of::<STARTUPINFOW>() as u32;
    startup.dwFlags = STARTF_USESTDHANDLES | STARTF_USESHOWWINDOW;
    startup.wShowWindow = 0; // SW_HIDE
    startup.hStdInput = input;
    startup.hStdOutput = output;
    startup.hStdError = error;
    startup
}

fn create_restricted_process(
    token: NativePtr,
    options: &RestrictedSpawnOptions,
    command_line: &str,
    creation_flags: u32,
    startup: &STARTUPINFOW,
    process_info: &mut PROCESS_INFORMATION,
) -> i32 {
    let mut command = wide(command_line);
    let cwd = wide(&options.cwd);
    // lpEnvironment remains NULL: the sandbox mutates its own TMP/TEMP before
    // spawning, and an explicit block trips ERROR_INVALID_PARAMETER through the
    // restricted-token path (the oracle's verified Koffi behavior).
    unsafe {
        CreateProcessAsUserW(
            as_handle(token),
            null(),
            command.as_mut_ptr(),
            null(),
            null(),
            1,
            creation_flags,
            null(),
            cwd.as_ptr(),
            startup,
            process_info,
        )
    }
}

fn create_kill_on_close_job(backend: &WindowsBackend) -> AclResult<NativePtr> {
    let job = unsafe { CreateJobObjectW(null(), null()) };
    if null_handle(job) {
        return throw_last_error(backend, "CreateJobObjectW", None);
    }
    let mut information = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    information.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    if unsafe {
        SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            (&information as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
            size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        )
    } == 0
    {
        let code = backend.get_last_error();
        backend.close_handle(as_ptr(job));
        return throw_win32(backend, "SetInformationJobObject", code, None);
    }
    Ok(as_ptr(job))
}

fn decode_crt_control_block(
    stdio: [NativePtr; 3],
    control_fd: u8,
    control: NativePtr,
) -> AclResult<Vec<u8>> {
    const HANDLE_BYTES: usize = 8;
    const FOPEN: u8 = 0x01;
    const FPIPE: u8 = 0x08;
    const FDEV: u8 = 0x40;
    let count = usize::from(control_fd) + 1;
    let handle_offset = 4 + count;
    let mut bytes = vec![0u8; handle_offset + count * HANDLE_BYTES];
    bytes[..4].copy_from_slice(&(count as u32).to_le_bytes());
    for index in 0..count {
        let at = handle_offset + index * HANDLE_BYTES;
        bytes[at..at + 8].copy_from_slice(&u64::MAX.to_le_bytes());
    }
    for (fd, handle) in [
        (0usize, stdio[0]),
        (1, stdio[1]),
        (2, stdio[2]),
        (usize::from(control_fd), control),
    ] {
        let kind = unsafe { GetFileType(as_handle(handle)) };
        if fd == usize::from(control_fd) && kind != FILE_TYPE_PIPE {
            return Err(AclError::message(
                "subprocess control descriptor is not a Windows pipe",
            ));
        }
        bytes[4 + fd] = FOPEN
            | if kind == FILE_TYPE_PIPE {
                FPIPE
            } else if kind == FILE_TYPE_CHAR {
                FDEV
            } else {
                0
            };
        let at = handle_offset + fd * HANDLE_BYTES;
        bytes[at..at + 8].copy_from_slice(&handle.to_le_bytes());
    }
    Ok(bytes)
}

#[link(name = "ucrt")]
unsafe extern "C" {
    fn _get_osfhandle(fd: i32) -> isize;
}

fn inherited_control_handle(control_fd: u8) -> AclResult<NativePtr> {
    let handle = unsafe { _get_osfhandle(i32::from(control_fd)) };
    if handle <= 0 || handle == -1 || handle == -2 {
        return Err(AclError::message(format!(
            "uv_get_osfhandle returned an invalid handle for target control fd {control_fd}"
        )));
    }
    Ok(handle as NativePtr)
}

impl RestrictedProcessSpawner for WindowsBackend {
    fn spawn_sandboxed(
        &self,
        token: NativePtr,
        options: &RestrictedSpawnOptions,
    ) -> AclResult<SpawnedNative> {
        let mut owned = HashSet::new();
        let result = (|| {
            let stdin = create_pipe(self, &mut owned)?;
            let stdout = create_pipe(self, &mut owned)?;
            let stderr = create_pipe(self, &mut owned)?;
            for (handle, label) in [
                (stdin.read, "stdin read end"),
                (stdout.write, "stdout write end"),
                (stderr.write, "stderr write end"),
            ] {
                if unsafe {
                    SetHandleInformation(
                        as_handle(handle),
                        HANDLE_FLAG_INHERIT,
                        HANDLE_FLAG_INHERIT,
                    )
                } == 0
                {
                    return throw_last_error(self, "SetHandleInformation", Some(label));
                }
            }
            let startup = startup_info(
                as_handle(stdin.read),
                as_handle(stdout.write),
                as_handle(stderr.write),
            );
            let mut info = PROCESS_INFORMATION::default();
            let command = build_command_line(&options.command, &options.args);
            if create_restricted_process(token, options, &command, 0, &startup, &mut info) == 0 {
                let code = self.get_last_error();
                return throw_win32(
                    self,
                    "CreateProcessAsUserW",
                    code,
                    Some(format!(
                        "command: {}, cwd: {}",
                        options.command, options.cwd
                    )),
                );
            }
            if info.hProcess.is_null() || info.hThread.is_null() {
                if !info.hProcess.is_null() {
                    unsafe { TerminateProcess(info.hProcess, 1) };
                }
                close_best_effort(self, as_ptr(info.hThread));
                close_best_effort(self, as_ptr(info.hProcess));
                return Err(AclError::message(format!(
                    "CreateProcessAsUserW succeeded but returned null process/thread handles (pid {})",
                    info.dwProcessId
                )));
            }
            close_owned(self, &mut owned, stdin.read);
            close_owned(self, &mut owned, stdin.write);
            close_owned(self, &mut owned, stdout.write);
            close_owned(self, &mut owned, stderr.write);
            close_best_effort(self, as_ptr(info.hThread));
            owned.remove(&stdout.read);
            owned.remove(&stderr.read);
            Ok(SpawnedNative {
                pid: info.dwProcessId,
                process: as_ptr(info.hProcess),
                stdout_read: stdout.read,
                stderr_read: stderr.read,
            })
        })();
        if result.is_err() {
            close_all_owned(self, &mut owned);
        }
        result
    }

    fn spawn_sandboxed_inherited(
        &self,
        token: NativePtr,
        options: &RestrictedSpawnOptions,
    ) -> AclResult<SpawnedInherited> {
        let job = create_kill_on_close_job(self)?;
        let mut enabled = Vec::new();
        let mut created = 0;
        let mut create_failure_code = 0;
        let mut info = PROCESS_INFORMATION::default();
        let prepare = (|| -> AclResult<()> {
            let std_handles = [
                unsafe { GetStdHandle(STD_INPUT_HANDLE) },
                unsafe { GetStdHandle(STD_OUTPUT_HANDLE) },
                unsafe { GetStdHandle(STD_ERROR_HANDLE) },
            ];
            for (index, handle) in std_handles.iter().enumerate() {
                if handle.is_null() {
                    return throw_last_error(
                        self,
                        "GetStdHandle",
                        Some(match index {
                            0 => "null stdin handle",
                            1 => "null stdout handle",
                            _ => "null stderr handle",
                        }),
                    );
                }
            }
            let control = match options.control_file_descriptor {
                Some(fd) => Some((fd, inherited_control_handle(fd)?)),
                None => None,
            };
            let mut inherited = vec![
                (as_ptr(std_handles[0]), "stdin"),
                (as_ptr(std_handles[1]), "stdout"),
                (as_ptr(std_handles[2]), "stderr"),
            ];
            if let Some((_, handle)) = control {
                inherited.push((handle, "control"));
            }
            for (handle, label) in &inherited {
                if unsafe {
                    SetHandleInformation(
                        as_handle(*handle),
                        HANDLE_FLAG_INHERIT,
                        HANDLE_FLAG_INHERIT,
                    )
                } == 0
                {
                    return throw_last_error(
                        self,
                        "SetHandleInformation",
                        Some(&format!("{label} (enable inherit)")),
                    );
                }
                enabled.push(*handle);
            }
            let control_bytes = if let Some((fd, handle)) = control {
                Some(decode_crt_control_block(
                    [
                        as_ptr(std_handles[0]),
                        as_ptr(std_handles[1]),
                        as_ptr(std_handles[2]),
                    ],
                    fd,
                    handle,
                )?)
            } else {
                None
            };
            let mut startup = startup_info(std_handles[0], std_handles[1], std_handles[2]);
            let mut control_storage = control_bytes.unwrap_or_default();
            if !control_storage.is_empty() {
                startup.cbReserved2 = control_storage.len() as u16;
                startup.lpReserved2 = control_storage.as_mut_ptr();
            }
            let command = build_command_line(&options.command, &options.args);
            created = create_restricted_process(
                token,
                options,
                &command,
                CREATE_SUSPENDED,
                &startup,
                &mut info,
            );
            if created == 0 {
                create_failure_code = self.get_last_error();
            }
            Ok(())
        })();
        for handle in &enabled {
            unsafe { SetHandleInformation(as_handle(*handle), HANDLE_FLAG_INHERIT, 0) };
        }
        if let Err(error) = prepare {
            self.close_handle(job);
            return Err(error);
        }
        if created == 0 {
            self.close_handle(job);
            return throw_win32(
                self,
                "CreateProcessAsUserW",
                create_failure_code,
                Some(format!(
                    "command: {}, cwd: {}",
                    options.command, options.cwd
                )),
            );
        }
        if info.hProcess.is_null() || info.hThread.is_null() {
            if !info.hProcess.is_null() {
                unsafe { TerminateProcess(info.hProcess, 1) };
            }
            self.close_handle(job);
            close_best_effort(self, as_ptr(info.hThread));
            close_best_effort(self, as_ptr(info.hProcess));
            return Err(AclError::message(format!(
                "CreateProcessAsUserW succeeded but returned null process/thread handles (pid {})",
                info.dwProcessId
            )));
        }
        if unsafe { AssignProcessToJobObject(as_handle(job), info.hProcess) } == 0 {
            let code = self.get_last_error();
            unsafe { TerminateProcess(info.hProcess, 1) };
            close_best_effort(self, as_ptr(info.hThread));
            close_best_effort(self, as_ptr(info.hProcess));
            self.close_handle(job);
            return throw_win32(
                self,
                "AssignProcessToJobObject",
                code,
                Some(format!("pid {}", info.dwProcessId)),
            );
        }
        if unsafe { ResumeThread(info.hThread) } == u32::MAX {
            let code = self.get_last_error();
            close_best_effort(self, as_ptr(info.hThread));
            close_best_effort(self, as_ptr(info.hProcess));
            self.close_handle(job);
            return throw_win32(
                self,
                "ResumeThread",
                code,
                Some(format!("pid {}", info.dwProcessId)),
            );
        }
        close_best_effort(self, as_ptr(info.hThread));
        Ok(SpawnedInherited {
            pid: info.dwProcessId,
            process: as_ptr(info.hProcess),
            job,
        })
    }

    fn drain_pipe(&self, handle: NativePtr) -> AclResult<Vec<u8>> {
        let result = (|| {
            let mut chunks = Vec::new();
            loop {
                let mut available = 0u32;
                let peeked = unsafe {
                    PeekNamedPipe(
                        as_handle(handle),
                        null_mut(),
                        0,
                        null_mut(),
                        &mut available,
                        null_mut(),
                    )
                };
                if peeked == 0 {
                    let code = self.get_last_error();
                    if code == ERROR_BROKEN_PIPE || code == ERROR_NO_DATA {
                        break;
                    }
                    return throw_last_error(
                        self,
                        "PeekNamedPipe",
                        Some(&format!("drain failure after {} chunk(s)", chunks.len())),
                    );
                }
                if available > 0 {
                    let mut chunk = vec![0u8; available as usize];
                    let mut read = 0u32;
                    if unsafe {
                        ReadFile(
                            as_handle(handle),
                            chunk.as_mut_ptr(),
                            available,
                            &mut read,
                            null_mut(),
                        )
                    } == 0
                    {
                        return throw_last_error(
                            self,
                            "ReadFile",
                            Some(&format!("drain failure after {} chunk(s)", chunks.len())),
                        );
                    }
                    chunk.truncate(read as usize);
                    chunks.push(chunk);
                }
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            Ok(chunks.concat())
        })();
        self.close_handle(handle);
        result
    }

    fn wait_for_exit(&self, process: NativePtr) -> AclResult<u32> {
        let result = (|| {
            if unsafe { WaitForSingleObject(as_handle(process), INFINITE) } == WAIT_FAILED {
                return throw_last_error(self, "WaitForSingleObject", None);
            }
            let mut exit_code = 0u32;
            if unsafe { GetExitCodeProcess(as_handle(process), &mut exit_code) } == 0 {
                return throw_last_error(self, "GetExitCodeProcess", None);
            }
            Ok(exit_code)
        })();
        self.close_handle(process);
        result
    }
}
