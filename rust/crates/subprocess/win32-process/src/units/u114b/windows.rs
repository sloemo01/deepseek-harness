use super::quote_wide;
use std::{
    collections::BTreeMap,
    ffi::{OsStr, OsString},
    fs::File,
    io,
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::Path,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{HANDLE, HANDLE_FLAG_INHERIT, SetHandleInformation, WAIT_OBJECT_0, WAIT_TIMEOUT},
    Security::SECURITY_ATTRIBUTES,
    System::{JobObjects::*, Pipes::CreatePipe, Threading::*},
};

pub struct JobProcess {
    job: OwnedHandle,
    process: OwnedHandle,
    pub pid: u32,
    pub stdin: File,
    pub stdout: File,
    pub stderr: File,
}

impl JobProcess {
    pub fn poll_exit(&self) -> io::Result<Option<u32>> {
        self.wait_for(0)
    }
    pub fn wait_exit(&self) -> io::Result<u32> {
        self.wait_for(INFINITE)?
            .ok_or_else(|| io::Error::other("process wait timed out"))
    }
    fn wait_for(&self, milliseconds: u32) -> io::Result<Option<u32>> {
        // The process handle remains owned for the wait and status query.
        unsafe {
            match WaitForSingleObject(raw(&self.process), milliseconds) {
                WAIT_OBJECT_0 => {
                    let mut code = 0;
                    checked(GetExitCodeProcess(raw(&self.process), &mut code))?;
                    Ok(Some(code))
                }
                WAIT_TIMEOUT => Ok(None),
                _ => Err(io::Error::last_os_error()),
            }
        }
    }
    pub fn is_job_empty(&self) -> io::Result<bool> {
        let mut info = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
        // The result points to an initialized accounting structure of the required size.
        unsafe {
            checked(QueryInformationJobObject(
                raw(&self.job),
                JobObjectBasicAccountingInformation,
                (&mut info as *mut JOBOBJECT_BASIC_ACCOUNTING_INFORMATION).cast(),
                size_of_val(&info) as u32,
                null_mut(),
            ))?;
        }
        Ok(info.ActiveProcesses == 0)
    }
    pub fn terminate(&self, code: u32) -> io::Result<()> {
        // The job handle remains valid for this call.
        unsafe { checked(TerminateJobObject(raw(&self.job), code)) }
    }
}

pub fn spawn_piped_process(
    program: &OsStr,
    args: &[OsString],
    cwd: &Path,
    env: &BTreeMap<OsString, OsString>,
) -> io::Result<JobProcess> {
    if !Path::new(program).is_absolute() || !cwd.is_absolute() {
        return Err(invalid(
            "Windows process creation requires absolute executable and working directory paths",
        ));
    }
    let mut command = Vec::new();
    for arg in std::iter::once(program).chain(args.iter().map(OsString::as_os_str)) {
        if !command.is_empty() {
            command.push(b' ' as u16);
        }
        quote_wide(&units(arg)?, &mut command);
    }
    command.push(0);
    let program = terminated(program)?;
    let cwd = terminated(cwd.as_os_str())?;
    let env = environment(env)?;
    // All CreateProcess inputs and inherited handles are kept alive through the call.
    unsafe {
        let job = owned(CreateJobObjectW(null(), null()))?;
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        checked(SetInformationJobObject(
            raw(&job),
            JobObjectExtendedLimitInformation,
            (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
            size_of_val(&limits) as u32,
        ))?;
        let (child_in, stdin) = pipe(true)?;
        let (stdout, child_out) = pipe(false)?;
        let (stderr, child_err) = pipe(false)?;
        let inherit = [raw(&child_in), raw(&child_out), raw(&child_err)];
        let attrs = Attributes::new(&inherit)?;
        let mut startup = STARTUPINFOEXW::default();
        startup.StartupInfo.cb = size_of_val(&startup) as u32;
        startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        startup.StartupInfo.hStdInput = inherit[0];
        startup.StartupInfo.hStdOutput = inherit[1];
        startup.StartupInfo.hStdError = inherit[2];
        startup.lpAttributeList = attrs.list;
        let mut created = PROCESS_INFORMATION::default();
        checked(CreateProcessW(
            program.as_ptr(),
            command.as_mut_ptr(),
            null(),
            null(),
            1,
            CREATE_SUSPENDED
                | EXTENDED_STARTUPINFO_PRESENT
                | CREATE_UNICODE_ENVIRONMENT
                | CREATE_NO_WINDOW,
            env.as_ptr().cast(),
            cwd.as_ptr(),
            &startup.StartupInfo,
            &mut created,
        ))?;
        let process = owned(created.hProcess)?;
        let thread = owned(created.hThread)?;
        let attached = checked(AssignProcessToJobObject(raw(&job), raw(&process)));
        let ready = attached.and_then(|()| {
            if ResumeThread(raw(&thread)) == u32::MAX {
                Err(io::Error::last_os_error())
            } else {
                Ok(())
            }
        });
        if let Err(error) = ready {
            if TerminateProcess(raw(&process), 1) != 0 {
                WaitForSingleObject(raw(&process), INFINITE);
            } else if WaitForSingleObject(raw(&process), 0) != WAIT_OBJECT_0 {
                return Err(io::Error::other(format!(
                    "Windows process setup failed ({error}); teardown could not be confirmed"
                )));
            }
            return Err(error);
        }
        Ok(JobProcess {
            job,
            process,
            pid: created.dwProcessId,
            stdin: stdin.into(),
            stdout: stdout.into(),
            stderr: stderr.into(),
        })
    }
}

fn raw(handle: &OwnedHandle) -> HANDLE {
    handle.as_raw_handle()
}

unsafe fn owned(handle: HANDLE) -> io::Result<OwnedHandle> {
    if handle.is_null() {
        return Err(io::Error::last_os_error());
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
        checked(CreatePipe(&mut read, &mut write, &attributes, 0))?;
        let read = owned(read)?;
        let write = owned(write)?;
        checked(SetHandleInformation(
            if child_reads { raw(&write) } else { raw(&read) },
            HANDLE_FLAG_INHERIT,
            0,
        ))?;
        Ok((read, write))
    }
}

struct Attributes {
    list: LPPROC_THREAD_ATTRIBUTE_LIST,
    _storage: Vec<usize>,
}
impl Attributes {
    unsafe fn new(handles: &[HANDLE; 3]) -> io::Result<Self> {
        let mut size = 0;
        // The initial null call returns the byte capacity; pointer-aligned storage stays live in Self.
        unsafe {
            InitializeProcThreadAttributeList(null_mut(), 1, 0, &mut size);
            if size == 0 {
                return Err(io::Error::last_os_error());
            }
            let mut storage = vec![0usize; size.div_ceil(size_of::<usize>())];
            let list = storage.as_mut_ptr().cast();
            checked(InitializeProcThreadAttributeList(list, 1, 0, &mut size))?;
            let attrs = Self {
                list,
                _storage: storage,
            };
            checked(UpdateProcThreadAttribute(
                list,
                0,
                PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
                handles.as_ptr().cast(),
                size_of_val(handles),
                null_mut(),
                null(),
            ))?;
            Ok(attrs)
        }
    }
}
impl Drop for Attributes {
    fn drop(&mut self) {
        // Drop the initialized list before reclaiming its backing allocation.
        unsafe {
            DeleteProcThreadAttributeList(self.list);
        }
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
fn environment(env: &BTreeMap<OsString, OsString>) -> io::Result<Vec<u16>> {
    let mut sorted = BTreeMap::new();
    for (key, value) in env {
        let key_units = units(key)?;
        if key_units.is_empty() || key_units.contains(&(b'=' as u16)) {
            return Err(invalid("invalid Windows environment key"));
        }
        sorted.insert(
            key.to_string_lossy().to_uppercase(),
            (key_units, units(value)?),
        );
    }
    let mut output = Vec::new();
    for (key, value) in sorted.into_values() {
        output.extend(key);
        output.push(b'=' as u16);
        output.extend(value);
        output.push(0);
    }
    if output.is_empty() {
        output.push(0);
    }
    output.push(0);
    Ok(output)
}
fn invalid(detail: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, detail)
}
fn checked(result: i32) -> io::Result<()> {
    if result == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}
