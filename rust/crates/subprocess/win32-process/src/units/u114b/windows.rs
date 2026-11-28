use super::{
    CRT_FDEV, CRT_FOPEN, CRT_FPIPE, Win32Error, encode_crt_descriptor_table,
    encode_environment_block, quote_wide,
};
use std::{
    ffi::{OsStr, OsString},
    fs::File,
    io::{self, Read},
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle, IntoRawHandle, OwnedHandle},
    },
    path::Path,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{
        CloseHandle, HANDLE, HANDLE_FLAG_INHERIT, SetHandleInformation, WAIT_OBJECT_0, WAIT_TIMEOUT,
    },
    Security::SECURITY_ATTRIBUTES,
    Storage::FileSystem::{FILE_TYPE_CHAR, FILE_TYPE_PIPE, GetFileType},
    System::{
        Console::{GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE},
        JobObjects::*,
        Pipes::CreatePipe,
        Threading::*,
    },
};

fn wait_for_exit(process: &OwnedHandle, milliseconds: u32) -> io::Result<Option<u32>> {
    // The process handle remains owned for the wait and status query.
    unsafe {
        match WaitForSingleObject(raw(process), milliseconds) {
            WAIT_OBJECT_0 => {
                let mut code = 0;
                checked(
                    "GetExitCodeProcess",
                    GetExitCodeProcess(raw(process), &mut code),
                    None,
                )?;
                Ok(Some(code))
            }
            WAIT_TIMEOUT => Ok(None),
            _ => Err(last_error("WaitForSingleObject", None)),
        }
    }
}

/// Caller-owned process handle closed by [`ProcessHandle::wait_exit`] or drop.
pub struct ProcessHandle {
    process: OwnedHandle,
    /// Direct child process id.
    pub pid: u32,
}

impl ProcessHandle {
    /// Poll one process handle without blocking.
    pub fn poll_exit(&self) -> io::Result<Option<u32>> {
        wait_for_exit(&self.process, 0)
    }
    /// Wait for the process, return its direct exit code, and close the handle.
    pub fn wait_exit(self) -> io::Result<u32> {
        wait_for_exit(&self.process, INFINITE)?
            .ok_or_else(|| io::Error::other("process wait timed out"))
    }
}

/// Suspended-create child assigned to one caller-owned kill-on-close Job before resume.
pub struct JobProcess {
    job: OwnedHandle,
    process: OwnedHandle,
    /// Direct child process id.
    pub pid: u32,
}

impl JobProcess {
    /// Poll one process handle without blocking.
    pub fn poll_exit(&self) -> io::Result<Option<u32>> {
        wait_for_exit(&self.process, 0)
    }
    /// Wait for the direct process exit and return its exit code.
    pub fn wait_exit(&self) -> io::Result<u32> {
        wait_for_exit(&self.process, INFINITE)?
            .ok_or_else(|| io::Error::other("process wait timed out"))
    }
    /// Return whether the Job reports zero active processes.
    pub fn is_job_empty(&self) -> io::Result<bool> {
        let mut info = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
        // The result points to an initialized accounting structure of the required size.
        unsafe {
            checked(
                "QueryInformationJobObject",
                QueryInformationJobObject(
                    raw(&self.job),
                    JobObjectBasicAccountingInformation,
                    (&mut info as *mut JOBOBJECT_BASIC_ACCOUNTING_INFORMATION).cast(),
                    size_of_val(&info) as u32,
                    null_mut(),
                ),
                Some("active process count".to_string()),
            )?;
        }
        Ok(info.ActiveProcesses == 0)
    }
    /// Terminate every process in the Job with the given exit code.
    pub fn terminate(&self, code: u32) -> io::Result<()> {
        // The job handle remains valid for this call.
        unsafe {
            checked(
                "TerminateJobObject",
                TerminateJobObject(raw(&self.job), code),
                None,
            )
        }
    }
}

/// Current-token piped child resources whose process and pipe ends remain caller-owned.
pub struct PipedProcess {
    /// Process and Job handles with their lifecycle operations.
    pub process: JobProcess,
    /// Parent write end of the child stdin pipe; drop it to signal immediate EOF.
    pub stdin: File,
    /// Parent read end of the child stdout pipe.
    pub stdout: File,
    /// Parent read end of the child stderr pipe.
    pub stderr: File,
}

/// Restricted-token piped child resources whose process and read handles remain caller-owned.
pub struct SpawnedPipedProcess {
    /// Process handle closed by `wait_exit` or drop.
    pub process: ProcessHandle,
    /// Parent read end of the child stdout pipe.
    pub stdout: File,
    /// Parent read end of the child stderr pipe.
    pub stderr: File,
}

/// Drain one anonymous pipe until the writer closes it, then close the handle.
///
/// Blocking `read_to_end` observes the same byte stream as the poll-and-read
/// draining loop: the complete bytes written before EOF.
pub fn drain_pipe(mut pipe: File) -> io::Result<Vec<u8>> {
    let mut output = Vec::new();
    pipe.read_to_end(&mut output)?;
    Ok(output)
}

/// Close a caller-owned handle and report a labelled Win32 failure.
pub fn close_handle_checked(handle: OwnedHandle, detail: &str) -> io::Result<()> {
    let raw = handle.into_raw_handle();
    // The caller transfers ownership; the handle is closed exactly once here.
    unsafe { checked("CloseHandle", CloseHandle(raw), Some(detail.to_string())) }
}

/// Verify that an unnamed kill-on-close Job can be created and released now.
pub fn probe_job_support() -> io::Result<()> {
    close_handle_checked(
        create_kill_on_close_job()?,
        "current-token Job capability probe",
    )
}

fn create_kill_on_close_job() -> io::Result<OwnedHandle> {
    // The job handle is owned by the caller from creation.
    unsafe {
        let job = owned(CreateJobObjectW(null(), null()), "CreateJobObjectW")?;
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        checked(
            "SetInformationJobObject",
            SetInformationJobObject(
                raw(&job),
                JobObjectExtendedLimitInformation,
                (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                size_of_val(&limits) as u32,
            ),
            None,
        )?;
        Ok(job)
    }
}

struct CreatedProcess {
    process: OwnedHandle,
    thread: OwnedHandle,
    pid: u32,
}

#[expect(clippy::too_many_arguments)]
unsafe fn create_process(
    token: Option<HANDLE>,
    application: Option<&[u16]>,
    command: &mut [u16],
    cwd: &[u16],
    env: Option<&[u16]>,
    inherited: &[HANDLE],
    flags: u32,
    control_table: Option<&[u8]>,
    failure_detail: String,
) -> io::Result<CreatedProcess> {
    // All CreateProcess inputs, the CRT descriptor table, and inherited handles
    // are kept alive by the caller through the call.
    unsafe {
        let mut startup = STARTUPINFOW::default();
        startup.cb = size_of_val(&startup) as u32;
        startup.dwFlags = STARTF_USESTDHANDLES | STARTF_USESHOWWINDOW;
        // SW_HIDE: zero wShowWindow hides new console windows.
        startup.wShowWindow = 0;
        startup.hStdInput = inherited[0];
        startup.hStdOutput = inherited[1];
        startup.hStdError = inherited[2];
        if let Some(table) = control_table {
            startup.cbReserved2 = table.len() as u16;
            startup.lpReserved2 = table.as_ptr() as *mut u8;
        }
        let mut created = PROCESS_INFORMATION::default();
        let result = match token {
            Some(token) => CreateProcessAsUserW(
                token,
                application.map_or(null(), |application| application.as_ptr()),
                command.as_mut_ptr(),
                null(),
                null(),
                1,
                flags,
                env.map_or(null(), |env| env.as_ptr().cast()),
                cwd.as_ptr(),
                &startup,
                &mut created,
            ),
            None => CreateProcessW(
                application.map_or(null(), |application| application.as_ptr()),
                command.as_mut_ptr(),
                null(),
                null(),
                1,
                flags,
                env.map_or(null(), |env| env.as_ptr().cast()),
                cwd.as_ptr(),
                &startup,
                &mut created,
            ),
        };
        let api = if token.is_some() {
            "CreateProcessAsUserW"
        } else {
            "CreateProcessW"
        };
        checked(api, result, Some(failure_detail))?;
        if created.hProcess.is_null() || created.hThread.is_null() {
            if !created.hProcess.is_null() {
                TerminateProcess(created.hProcess, 1);
                CloseHandle(created.hProcess);
            }
            if !created.hThread.is_null() {
                CloseHandle(created.hThread);
            }
            return Err(io::Error::other(format!(
                "{api} succeeded but returned null process/thread handles (pid {})",
                created.dwProcessId
            )));
        }
        // The caller takes ownership of both successfully created handles.
        let process = OwnedHandle::from_raw_handle(created.hProcess);
        let thread = OwnedHandle::from_raw_handle(created.hThread);
        Ok(CreatedProcess {
            process,
            thread,
            pid: created.dwProcessId,
        })
    }
}

/// Shared suspended-create, Job-assignment, and resume lifecycle.
unsafe fn finish_job_spawn(job: OwnedHandle, created: CreatedProcess) -> io::Result<JobProcess> {
    // The created process and thread handles stay owned through assignment and resume.
    unsafe {
        let attached = checked(
            "AssignProcessToJobObject",
            AssignProcessToJobObject(raw(&job), raw(&created.process)),
            Some(format!("pid {}", created.pid)),
        );
        let ready = attached.and_then(|()| {
            if ResumeThread(raw(&created.thread)) == u32::MAX {
                Err(last_error(
                    "ResumeThread",
                    Some(format!("pid {}", created.pid)),
                ))
            } else {
                Ok(())
            }
        });
        if let Err(error) = ready {
            if TerminateProcess(raw(&created.process), 1) != 0 {
                WaitForSingleObject(raw(&created.process), INFINITE);
            } else if WaitForSingleObject(raw(&created.process), 0) != WAIT_OBJECT_0 {
                return Err(io::Error::other(format!(
                    "Windows process setup failed ({error}); teardown could not be confirmed"
                )));
            }
            return Err(error);
        }
        Ok(JobProcess {
            job,
            process: created.process,
            pid: created.pid,
        })
    }
}

const SUSPENDED_UNICODE_ENVIRONMENT: u32 = CREATE_SUSPENDED | CREATE_UNICODE_ENVIRONMENT;

/// Spawn a current-token process with anonymous-pipe stdin, stdout, and stderr.
///
/// The child starts suspended, joins a kill-on-close Job, and then resumes.
/// New console windows start hidden without changing console inheritance.
/// Only the three child pipe ends are inherited. The caller owns I/O draining;
/// dropping `stdin` delivers immediate EOF to the child.
pub fn spawn_piped_job_process(
    program: &OsStr,
    args: &[OsString],
    cwd: &Path,
    env: &[(OsString, OsString)],
) -> io::Result<PipedProcess> {
    if !Path::new(program).is_absolute() || !cwd.is_absolute() {
        return Err(invalid(
            "Windows process creation requires absolute executable and working directory paths",
        ));
    }
    let mut command = command_line(program, args)?;
    let application = terminated(program)?;
    let cwd_terminated = terminated(cwd.as_os_str())?;
    let env = environment(env)?;
    // All CreateProcess inputs and inherited handles are kept alive through the call.
    unsafe {
        let (child_in, stdin) = pipe(true)?;
        let (stdout, child_out) = pipe(false)?;
        let (stderr, child_err) = pipe(false)?;
        let inherited = [raw(&child_in), raw(&child_out), raw(&child_err)];
        let job = create_kill_on_close_job()?;
        let created = create_process(
            None,
            Some(&application),
            &mut command,
            &cwd_terminated,
            Some(&env),
            &inherited,
            SUSPENDED_UNICODE_ENVIRONMENT,
            None,
            format!(
                "command: {}, cwd: {}",
                program.to_string_lossy(),
                cwd.display()
            ),
        )?;
        let spawned = finish_job_spawn(job, created)?;
        Ok(PipedProcess {
            process: spawned,
            stdin: stdin.into(),
            stdout: stdout.into(),
            stderr: stderr.into(),
        })
    }
}

/// Spawn an ordinary current-token process suspended with hidden initial
/// windows over caller-supplied standard handles, assign its Job, then resume.
///
/// Mirrors `spawnCurrentTokenJobProcess`: `application` is the resolved
/// executable passed separately from the preserved `command` argv entry, the
/// complete target environment is passed without mutating the runner, and the
/// inherit bits of every passed handle are temporarily enabled and restored
/// afterwards. `extra_inherited` lists any additional inheritable handles, such
/// as a provider control pipe; only the listed handles reach the child.
pub fn spawn_current_token_job_process(
    application: &OsStr,
    command: &OsStr,
    args: &[OsString],
    cwd: &Path,
    env: &[(OsString, OsString)],
    stdio: [HANDLE; 3],
    control: Option<HANDLE>,
) -> io::Result<JobProcess> {
    let mut command_line = command_line(command, args)?;
    let application = terminated(application)?;
    let cwd_terminated = terminated(cwd.as_os_str())?;
    let env = environment(env)?;
    let extra: Vec<HANDLE> = control.into_iter().collect();
    with_inherit_bits(stdio, &extra, |inherited| {
        let control_table = control
            .map(|control| control_descriptor_table(stdio, control))
            .transpose()?;
        let table = control_table.as_deref();
        unsafe {
            let job = create_kill_on_close_job()?;
            let created = create_process(
                None,
                Some(&application),
                &mut command_line,
                &cwd_terminated,
                Some(&env),
                inherited,
                SUSPENDED_UNICODE_ENVIRONMENT,
                table,
                format!(
                    "command: {}, cwd: {}",
                    command.to_string_lossy(),
                    cwd.display()
                ),
            )?;
            finish_job_spawn(job, created)
        }
    })
}

/// Spawn a restricted-token process suspended with hidden initial windows over
/// the runner's own standard handles, assign its Job, then resume it.
///
/// Mirrors `spawnInheritedJobProcess`: the target environment is inherited
/// because the sandbox mutates its process environment before the call, and
/// `control` selects an optional control pipe inherited as CRT descriptor 7 in
/// the payload. Restoring the inherit bits afterwards is best-effort: failure
/// must not replace the already-created child's outcome.
pub fn spawn_inherited_job_process(
    token: HANDLE,
    command: &OsStr,
    args: &[OsString],
    cwd: &Path,
    control: Option<HANDLE>,
) -> io::Result<JobProcess> {
    let stdio = inherited_standard_handles()?;
    let mut command_line = command_line(command, args)?;
    let cwd_terminated = terminated(cwd.as_os_str())?;
    let extra: Vec<HANDLE> = control.into_iter().collect();
    with_inherit_bits(stdio, &extra, |inherited| {
        let control_table = control
            .map(|control| control_descriptor_table(stdio, control))
            .transpose()?;
        let table = control_table.as_deref();
        unsafe {
            let job = create_kill_on_close_job()?;
            let created = create_process(
                Some(token),
                None,
                &mut command_line,
                &cwd_terminated,
                None,
                inherited,
                CREATE_SUSPENDED,
                table,
                format!(
                    "command: {}, cwd: {}",
                    command.to_string_lossy(),
                    cwd.display()
                ),
            )?;
            finish_job_spawn(job, created)
        }
    })
}

/// Spawn a restricted-token process with anonymous-pipe stdout/stderr and
/// immediate stdin EOF. New console windows start hidden without changing
/// console inheritance.
///
/// Mirrors `spawnPipedProcess`: the child is not suspended and joins no Job;
/// both stdin pipe ends close in the parent so the child reads EOF.
pub fn spawn_piped_process(
    token: HANDLE,
    command: &OsStr,
    args: &[OsString],
    cwd: &Path,
) -> io::Result<SpawnedPipedProcess> {
    let mut command_line = command_line(command, args)?;
    let cwd_terminated = terminated(cwd.as_os_str())?;
    // All CreateProcess inputs and inherited handles are kept alive through the call.
    unsafe {
        let (child_in, stdin_write) = pipe(true)?;
        let (stdout_read, child_out) = pipe(false)?;
        let (stderr_read, child_err) = pipe(false)?;
        let inherited = [raw(&child_in), raw(&child_out), raw(&child_err)];
        let created = create_process(
            Some(token),
            None,
            &mut command_line,
            &cwd_terminated,
            None,
            &inherited,
            0,
            None,
            format!(
                "command: {}, cwd: {}",
                command.to_string_lossy(),
                cwd.display()
            ),
        )?;
        // Both stdin ends close in the parent so the child reads immediate EOF.
        drop(child_in);
        drop(stdin_write);
        drop(child_out);
        drop(child_err);
        drop(created.thread);
        Ok(SpawnedPipedProcess {
            process: ProcessHandle {
                process: created.process,
                pid: created.pid,
            },
            stdout: stdout_read.into(),
            stderr: stderr_read.into(),
        })
    }
}

fn inherited_standard_handles() -> io::Result<[HANDLE; 3]> {
    // The runner's standard handles stay valid for the whole call.
    unsafe {
        let get = |selector: u32, label: &str| -> io::Result<HANDLE> {
            let handle = GetStdHandle(selector);
            if !handle.is_null() {
                return Ok(handle);
            }
            Err(last_error(
                "GetStdHandle",
                Some(format!("null {label} handle")),
            ))
        };
        Ok([
            get(STD_INPUT_HANDLE, "stdin")?,
            get(STD_OUTPUT_HANDLE, "stdout")?,
            get(STD_ERROR_HANDLE, "stderr")?,
        ])
    }
}

fn control_descriptor_table(stdio: [HANDLE; 3], control: HANDLE) -> io::Result<Vec<u8>> {
    const CONTROL_FD: u32 = 7;
    // The handles stay alive through the caller for the whole call.
    unsafe {
        if GetFileType(control) != FILE_TYPE_PIPE {
            return Err(io::Error::other(
                "subprocess control descriptor is not a Windows pipe",
            ));
        }
        let flags = |handle: HANDLE| {
            CRT_FOPEN
                | match GetFileType(handle) {
                    FILE_TYPE_PIPE => CRT_FPIPE,
                    FILE_TYPE_CHAR => CRT_FDEV,
                    _ => 0,
                }
        };
        let value = |handle: HANDLE| handle as usize as u64;
        Ok(encode_crt_descriptor_table(
            CONTROL_FD + 1,
            &[
                (0, value(stdio[0]), flags(stdio[0])),
                (1, value(stdio[1]), flags(stdio[1])),
                (2, value(stdio[2]), flags(stdio[2])),
                (CONTROL_FD, value(control), flags(control)),
            ],
        ))
    }
}

/// Enable the inherit bit on every passed handle for the duration of `spawn`,
/// then restore the bits afterwards exactly like the source lifecycle.
fn with_inherit_bits<T>(
    stdio: [HANDLE; 3],
    extra: &[HANDLE],
    spawn: impl FnOnce(&[HANDLE]) -> io::Result<T>,
) -> io::Result<T> {
    let inherited: Vec<HANDLE> = stdio.into_iter().chain(extra.iter().copied()).collect();
    let mut enabled = Vec::new();
    let outcome = (|| {
        for &handle in &inherited {
            // The handle stays alive through the caller for the whole call.
            unsafe {
                checked(
                    "SetHandleInformation",
                    SetHandleInformation(handle, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT),
                    None,
                )?;
            }
            enabled.push(handle);
        }
        spawn(&inherited)
    })();
    for handle in enabled {
        // The runner spawns nothing else; cleanup failure must not mask the child.
        unsafe {
            SetHandleInformation(handle, HANDLE_FLAG_INHERIT, 0);
        }
    }
    outcome
}

fn command_line(program: &OsStr, args: &[OsString]) -> io::Result<Vec<u16>> {
    let mut command = Vec::new();
    for arg in std::iter::once(program).chain(args.iter().map(OsString::as_os_str)) {
        if !command.is_empty() {
            command.push(b' ' as u16);
        }
        quote_wide(&units(arg)?, &mut command);
    }
    command.push(0);
    Ok(command)
}

fn raw(handle: &OwnedHandle) -> HANDLE {
    handle.as_raw_handle()
}

unsafe fn owned(handle: HANDLE, api: &'static str) -> io::Result<OwnedHandle> {
    if handle.is_null() {
        return Err(last_error(api, None));
    }
    // The caller transfers ownership of a newly created Win32 handle.
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}

unsafe fn pipe(child_reads: bool) -> io::Result<(OwnedHandle, OwnedHandle)> {
    let attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: null_mut(),
        bInheritHandle: 1,
    };
    let mut read = null_mut();
    let mut write = null_mut();
    // CreatePipe initializes both handles on success; clear inheritance on the parent end.
    unsafe {
        checked(
            "CreatePipe",
            CreatePipe(&mut read, &mut write, &attributes, 0),
            None,
        )?;
        if read.is_null() || write.is_null() {
            if !read.is_null() {
                CloseHandle(read);
            }
            if !write.is_null() {
                CloseHandle(write);
            }
            return Err(last_error(
                "CreatePipe",
                Some("null pipe handle".to_string()),
            ));
        }
        // The caller takes ownership of both successfully created pipe ends.
        let read = OwnedHandle::from_raw_handle(read);
        let write = OwnedHandle::from_raw_handle(write);
        checked(
            "SetHandleInformation",
            SetHandleInformation(
                if child_reads { raw(&write) } else { raw(&read) },
                HANDLE_FLAG_INHERIT,
                0,
            ),
            None,
        )?;
        Ok((read, write))
    }
}

fn units(text: &OsStr) -> io::Result<Vec<u16>> {
    let units: Vec<_> = text.encode_wide().collect();
    if units.contains(&0) {
        return Err(invalid("Windows process input contains NUL"));
    }
    Ok(units)
}
fn terminated(text: &OsStr) -> io::Result<Vec<u16>> {
    let mut units = units(text)?;
    units.push(0);
    Ok(units)
}
fn environment(env: &[(OsString, OsString)]) -> io::Result<Vec<u16>> {
    let mut entries = Vec::new();
    for (key, value) in env {
        entries.push((units(key)?, units(value)?));
    }
    Ok(encode_environment_block(entries))
}
fn invalid(detail: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, detail)
}
fn last_error(api: &'static str, detail: Option<String>) -> io::Error {
    let code = io::Error::last_os_error().raw_os_error().unwrap_or(0) as u32;
    io::Error::new(io::ErrorKind::Other, Win32Error { api, code, detail })
}
fn checked(api: &'static str, result: i32, detail: Option<String>) -> io::Result<()> {
    if result == 0 {
        Err(last_error(api, detail))
    } else {
        Ok(())
    }
}
