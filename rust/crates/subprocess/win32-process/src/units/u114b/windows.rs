//! Native Windows implementation of the exported process binding table.

use super::{
    ExtendedWin32ProcessBindings, NativeAllocation, NativePtr, ProcessInfoOutput, WideString,
    Win32BindingContext, Win32ProcessBindings, decode_startup_info, encode_process_info,
};
use std::ptr::{null, null_mut};
use windows_sys::Win32::{
    Foundation::{CloseHandle, GetLastError, HANDLE, SetHandleInformation},
    Storage::FileSystem::{GetFileType, ReadFile},
    System::{
        Console::GetStdHandle,
        Diagnostics::Debug::FormatMessageW,
        JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, QueryInformationJobObject,
            SetInformationJobObject, TerminateJobObject,
        },
        Pipes::{CreatePipe, PeekNamedPipe},
        Threading::{
            CreateProcessAsUserW, CreateProcessW, GetExitCodeProcess, PROCESS_INFORMATION,
            ResumeThread, STARTUPINFOW, TerminateProcess, WaitForSingleObject,
        },
    },
};

/// Zero-sized binding table backed by directly linked Windows system APIs.
///
/// The oracle caches one Koffi table per process. There is no runtime-loaded
/// state or allocation cache in the Rust backend, so constructing this value is
/// infallible and has no memory footprint beyond the value itself.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SystemWin32ProcessBindings;

/// Load the generic process binding table without policy-specific extensions.
pub fn load_win32_process_bindings() -> SystemWin32ProcessBindings {
    SystemWin32ProcessBindings
}

/// Extend the shared process table with caller-owned typed operations.
///
/// Unlike Koffi, Rust extensions bind their APIs directly (normally through
/// windows-sys); this composition helper preserves the oracle's public
/// extension shape while keeping extension ownership explicit.
pub fn extend_win32_process_bindings<Extension>(
    create: impl FnOnce(Win32BindingContext) -> Extension,
) -> ExtendedWin32ProcessBindings<SystemWin32ProcessBindings, Extension> {
    ExtendedWin32ProcessBindings::new(
        load_win32_process_bindings(),
        create(Win32BindingContext::new()),
    )
}

fn as_handle(value: NativePtr) -> HANDLE {
    value as usize as HANDLE
}

fn as_native(handle: HANDLE) -> NativePtr {
    handle as usize as NativePtr
}

fn wide(text: &WideString) -> Vec<u16> {
    text.as_units()
        .iter()
        .copied()
        .chain(std::iter::once(0))
        .collect()
}

fn startup_record(input: &NativeAllocation) -> STARTUPINFOW {
    let decoded = decode_startup_info(input);
    let mut startup = STARTUPINFOW::default();
    startup.cb = decoded.cb;
    startup.dwFlags = decoded.dw_flags;
    startup.wShowWindow = decoded.w_show_window;
    startup.cbReserved2 = decoded.cb_reserved2;
    startup.lpReserved2 = decoded.lp_reserved2 as usize as *mut u8;
    startup.hStdInput = as_handle(decoded.h_std_input);
    startup.hStdOutput = as_handle(decoded.h_std_output);
    startup.hStdError = as_handle(decoded.h_std_error);
    startup
}

fn store_process_info(output: &mut NativeAllocation, info: &PROCESS_INFORMATION) {
    encode_process_info(
        output,
        ProcessInfoOutput {
            h_process: (!info.hProcess.is_null()).then_some(as_native(info.hProcess)),
            h_thread: (!info.hThread.is_null()).then_some(as_native(info.hThread)),
            dw_process_id: info.dwProcessId,
            dw_thread_id: info.dwThreadId,
        },
    );
}

#[link(name = "ucrt")]
unsafe extern "C" {
    fn _get_osfhandle(fd: i32) -> isize;
}

impl Win32ProcessBindings for SystemWin32ProcessBindings {
    fn close_handle(&self, handle: NativePtr) -> i32 {
        unsafe { CloseHandle(as_handle(handle)) }
    }

    fn get_last_error(&self) -> u32 {
        unsafe { GetLastError() }
    }

    fn get_file_type(&self, handle: NativePtr) -> u32 {
        unsafe { GetFileType(as_handle(handle)) }
    }

    fn uv_get_osfhandle(&self, file_descriptor: i32) -> Option<NativePtr> {
        // Node forwards the same CRT descriptor through uv_get_osfhandle. In a
        // native Rust process the CRT primitive itself is the exact owner.
        let value = unsafe { _get_osfhandle(file_descriptor) };
        Some(value as usize as NativePtr)
    }

    fn format_message_w(
        &self,
        flags: u32,
        message_id: u32,
        language_id: u32,
        buffer: &mut [u16],
    ) -> u32 {
        unsafe {
            FormatMessageW(
                flags,
                null(),
                message_id,
                language_id,
                buffer.as_mut_ptr(),
                buffer.len() as u32,
                null(),
            )
        }
    }

    fn create_pipe(
        &self,
        read_handle: &mut NativeAllocation,
        write_handle: &mut NativeAllocation,
        size: u32,
    ) -> i32 {
        let mut read = null_mut();
        let mut write = null_mut();
        // The oracle passes NULL security attributes, then explicitly enables
        // inheritance only on the ends selected for the child.
        let result = unsafe { CreatePipe(&mut read, &mut write, null(), size) };
        if result != 0 {
            read_handle.write_ptr(as_native(read));
            write_handle.write_ptr(as_native(write));
        }
        result
    }

    fn set_handle_information(&self, handle: NativePtr, mask: u32, flags: u32) -> i32 {
        unsafe { SetHandleInformation(as_handle(handle), mask, flags) }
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
        let application = application_name.map(wide);
        let mut command = wide(command_line);
        let cwd = current_directory.map(wide);
        let startup = startup_record(startup_info);
        let mut created = PROCESS_INFORMATION::default();
        // lpEnvironment remains NULL: the sandbox mutates its own environment
        // before spawning, and an explicit block trips ERROR_INVALID_PARAMETER
        // on the restricted-token path (the oracle's verified behavior).
        let result = unsafe {
            CreateProcessAsUserW(
                as_handle(token),
                application.as_ref().map_or(null(), |value| value.as_ptr()),
                command.as_mut_ptr(),
                null(),
                null(),
                inherit_handles,
                creation_flags,
                null(),
                cwd.as_ref().map_or(null(), |value| value.as_ptr()),
                &startup,
                &mut created,
            )
        };
        store_process_info(process_info, &created);
        result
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
        let application = application_name.map(wide);
        let mut command = wide(command_line);
        let cwd = current_directory.map(wide);
        let startup = startup_record(startup_info);
        let mut created = PROCESS_INFORMATION::default();
        let result = unsafe {
            CreateProcessW(
                application.as_ref().map_or(null(), |value| value.as_ptr()),
                command.as_mut_ptr(),
                null(),
                null(),
                inherit_handles,
                creation_flags,
                environment.map_or(null(), |value| value.as_ptr().cast()),
                cwd.as_ref().map_or(null(), |value| value.as_ptr()),
                &startup,
                &mut created,
            )
        };
        store_process_info(process_info, &created);
        result
    }

    fn read_file(
        &self,
        file: NativePtr,
        buffer: &mut [u8],
        bytes_read: &mut NativeAllocation,
    ) -> i32 {
        let mut read = 0u32;
        let result = unsafe {
            ReadFile(
                as_handle(file),
                buffer.as_mut_ptr(),
                buffer.len() as u32,
                &mut read,
                null_mut(),
            )
        };
        bytes_read.write_u32(read);
        result
    }

    fn peek_named_pipe(&self, pipe: NativePtr, total_avail: &mut NativeAllocation) -> i32 {
        let mut available = 0u32;
        let result = unsafe {
            PeekNamedPipe(
                as_handle(pipe),
                null_mut(),
                0,
                null_mut(),
                &mut available,
                null_mut(),
            )
        };
        total_avail.write_u32(available);
        result
    }

    fn wait_for_single_object(&self, handle: NativePtr, milliseconds: u32) -> u32 {
        unsafe { WaitForSingleObject(as_handle(handle), milliseconds) }
    }

    fn get_exit_code_process(&self, process: NativePtr, exit_code: &mut NativeAllocation) -> i32 {
        let mut code = 0u32;
        let result = unsafe { GetExitCodeProcess(as_handle(process), &mut code) };
        exit_code.write_u32(code);
        result
    }

    fn create_job_object_w(&self) -> NativePtr {
        as_native(unsafe { CreateJobObjectW(null(), null()) })
    }

    fn set_information_job_object(&self, job: NativePtr, class: u32, information: &[u8]) -> i32 {
        unsafe {
            SetInformationJobObject(
                as_handle(job),
                class as i32,
                information.as_ptr().cast(),
                information.len() as u32,
            )
        }
    }

    fn query_information_job_object(
        &self,
        job: NativePtr,
        class: u32,
        information: &mut [u8],
    ) -> i32 {
        unsafe {
            QueryInformationJobObject(
                as_handle(job),
                class as i32,
                information.as_mut_ptr().cast(),
                information.len() as u32,
                null_mut(),
            )
        }
    }

    fn assign_process_to_job_object(&self, job: NativePtr, process: NativePtr) -> i32 {
        unsafe { AssignProcessToJobObject(as_handle(job), as_handle(process)) }
    }

    fn resume_thread(&self, thread: NativePtr) -> u32 {
        unsafe { ResumeThread(as_handle(thread)) }
    }

    fn terminate_process(&self, process: NativePtr, exit_code: u32) -> i32 {
        unsafe { TerminateProcess(as_handle(process), exit_code) }
    }

    fn terminate_job_object(&self, job: NativePtr, exit_code: u32) -> i32 {
        unsafe { TerminateJobObject(as_handle(job), exit_code) }
    }

    fn get_std_handle(&self, std_handle: i32) -> NativePtr {
        // The oracle passes negative selectors through a signed Koffi int;
        // two's-complement conversion is the exact Win32 DWORD representation.
        as_native(unsafe { GetStdHandle(std_handle as u32) })
    }
}
