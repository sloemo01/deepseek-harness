//! High-level write-restricted sandbox instance orchestration.

use super::super::u108a::runner::AclMode;
use super::super::u108a::win32_abi as abi;
use super::super::u108a::{NativePtr, assert_private_temp_disjoint};
use super::super::u108b::{
    AclError, AclResult, Win32Bindings, create_restricted_token, find_logon_sid, grant_write,
    is_null_ptr, make_well_known_sid, open_current_process_token, restrict_token_integrity,
    revoke_write, set_token_default_dacl_grant, throw_last_error, throw_last_error_value,
};
use super::spawn::{
    RestrictedProcessSpawner, RestrictedSpawnOptions, SpawnedInherited, SpawnedNative,
};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

/// TypeScript's tri-state `tempDir?: string | null`: absent, explicitly null
/// (temp writes disabled), or an existing private directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TempDirOption {
    Unspecified,
    Disabled,
    Directory(String),
}

impl Default for TempDirOption {
    fn default() -> Self {
        Self::Unspecified
    }
}

/// Construction options: workspace/temp allowlists and distinct SID identities.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AclSandboxOptions {
    pub writable_dirs: Vec<String>,
    pub temp_dir: TempDirOption,
    pub write_sid: Option<String>,
    pub temp_write_sid: Option<String>,
    pub mode: AclMode,
    pub manage_dacls: Option<bool>,
}

/// Per-spawn stdio shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AclStdio {
    Pipe,
    Inherit,
}

/// Per-spawn options: program, argv/cwd, and stdio shape.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AclSandboxSpawnOptions {
    pub command: String,
    pub args: Vec<String>,
    pub cwd: Option<String>,
    pub stdio: AclStdio,
    pub control_file_descriptor: Option<u8>,
}

impl AclSandboxSpawnOptions {
    pub fn new(command: impl Into<String>) -> Self {
        Self {
            command: command.into(),
            args: Vec::new(),
            cwd: None,
            stdio: AclStdio::Pipe,
            control_file_descriptor: None,
        }
    }
}

/// A settled confined child: captured stdio and the direct exit code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AclSandboxChildResult {
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub exit_code: u32,
}

fn lexical_absolute(path: &str) -> PathBuf {
    let input = Path::new(path);
    let absolute = if input.is_absolute() {
        input.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(input)
    };
    let mut normalized = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            other => normalized.push(other.as_os_str()),
        }
    }
    normalized
}

fn is_existing_directory(path: &Path) -> bool {
    std::fs::metadata(path)
        .map(|meta| meta.is_dir())
        .unwrap_or(false)
}

fn free_sid_best_effort<B: Win32Bindings>(
    api: &B,
    sid_ptr: Option<NativePtr>,
    label: &str,
    failures: &mut Vec<String>,
) {
    let Some(sid_ptr) = sid_ptr else { return };
    let freed = api.local_free(sid_ptr);
    if !is_null_ptr(freed) {
        failures.push(throw_last_error_value(api, "LocalFree", Some(label)).to_string());
    }
}

#[derive(Default)]
struct InitState {
    current_token: Option<NativePtr>,
    restricted_token: Option<NativePtr>,
    write_sid_ptr: Option<NativePtr>,
    temp_write_sid_ptr: Option<NativePtr>,
    sid_allocations: Vec<NativePtr>,
    granted_paths: Vec<(String, NativePtr)>,
    temp_dir_resolved: Option<Option<String>>,
}

/// One write-restricted sandbox instance: token + write-SID grants + spawn.
/// The backend is injected once so integration can supply the native Windows
/// owner while tests exercise exact fail-closed sequencing off Windows.
pub struct AclSandbox<B> {
    pub writable_dirs: Vec<String>,
    pub write_sid: Option<String>,
    pub temp_write_sid: Option<String>,
    pub mode: AclMode,
    temp_dir_option: TempDirOption,
    manage_dacls: bool,
    temp_dir_resolved: Option<Option<String>>,
    api: Arc<B>,
    token: Option<NativePtr>,
    write_sid_ptr: Option<NativePtr>,
    temp_write_sid_ptr: Option<NativePtr>,
    sid_allocations: Vec<NativePtr>,
    granted_paths: Vec<(String, NativePtr)>,
    initialized: bool,
}

impl<B> AclSandbox<B>
where
    B: Win32Bindings + RestrictedProcessSpawner + Send + Sync + 'static,
{
    /// Validate options exactly at the constructor boundary; no Win32 call or
    /// grant occurs before `init`.
    pub fn new(options: AclSandboxOptions, api: B) -> AclResult<Self> {
        let mut writable_dirs = Vec::new();
        for directory in &options.writable_dirs {
            let absolute = lexical_absolute(directory);
            if !is_existing_directory(&absolute) {
                return Err(AclError::message(format!(
                    "AclSandbox writable dir does not exist or is not a directory: {}",
                    absolute.display()
                )));
            }
            writable_dirs.push(absolute.to_string_lossy().into_owned());
        }

        let mode = options.mode;
        let write_sid = options.write_sid;
        let temp_write_sid = options.temp_write_sid;
        let temp_dir_option = options.temp_dir;
        if mode == AclMode::WorkspaceWrite && write_sid.is_none() {
            return Err(AclError::message(
                "AclSandbox workspace-write requires a write SID — derive it from the workspace via workspaceWriteSid()",
            ));
        }
        if mode == AclMode::WorkspaceWrite && temp_dir_option == TempDirOption::Unspecified {
            return Err(AclError::message(
                "AclSandbox workspace-write requires an explicit private temp directory or null",
            ));
        }
        if mode == AclMode::ReadOnly && matches!(temp_dir_option, TempDirOption::Directory(_)) {
            return Err(AclError::message(
                "AclSandbox read-only does not accept a temp directory",
            ));
        }
        if mode == AclMode::ReadOnly && (write_sid.is_some() || temp_write_sid.is_some()) {
            return Err(AclError::message(
                "AclSandbox read-only does not accept write SIDs",
            ));
        }
        if mode == AclMode::WorkspaceWrite
            && temp_dir_option != TempDirOption::Disabled
            && temp_write_sid.is_none()
        {
            return Err(AclError::message(
                "AclSandbox workspace-write with temp requires a temp write SID — derive it via tempWriteSid()",
            ));
        }
        if temp_dir_option == TempDirOption::Disabled && temp_write_sid.is_some() {
            return Err(AclError::message(
                "AclSandbox temp write SID requires a temp directory",
            ));
        }
        if write_sid.is_some() && temp_write_sid == write_sid {
            return Err(AclError::message(
                "AclSandbox workspace and temp write SIDs must be distinct",
            ));
        }

        Ok(Self {
            writable_dirs,
            write_sid,
            temp_write_sid,
            mode,
            temp_dir_option,
            manage_dacls: options.manage_dacls.unwrap_or(true),
            temp_dir_resolved: None,
            api: Arc::new(api),
            token: None,
            write_sid_ptr: None,
            temp_write_sid_ptr: None,
            sid_allocations: Vec::new(),
            granted_paths: Vec::new(),
            initialized: false,
        })
    }

    /// Backend supplying Win32 ACL/token and process operations.
    pub fn backend(&self) -> &B {
        self.api.as_ref()
    }

    /// Resolved temp directory after init; `Some(None)` means explicitly disabled.
    pub fn temp_dir(&self) -> Option<Option<&str>> {
        self.temp_dir_resolved
            .as_ref()
            .map(|value| value.as_deref())
    }

    /// Create the restricted token and apply capability-SID grants. This is
    /// intentionally once-per-instance, mirroring the oracle's idempotent-
    /// unsafe lifecycle contract.
    pub fn init(&mut self) -> AclResult<()> {
        if self.initialized {
            return Err(AclError::message("AclSandbox is already initialized"));
        }
        let api: &B = self.api.as_ref();
        let writable_dirs = self.writable_dirs.clone();
        let mode = self.mode;
        let manage_dacls = self.manage_dacls;
        let write_sid_string = self.write_sid.clone();
        let temp_write_sid_string = self.temp_write_sid.clone();
        let temp_dir_option = self.temp_dir_option.clone();
        let mut state = InitState::default();

        let result = (|| -> AclResult<()> {
            let current = open_current_process_token(api)?;
            state.current_token = Some(current);
            let parse_sid = |sid: &str| -> AclResult<NativePtr> {
                let mut sid_slot = 0;
                if api.convert_string_sid_to_sid_w(sid, &mut sid_slot) == 0 {
                    return throw_last_error(api, "ConvertStringSidToSidW", Some(sid));
                }
                if sid_slot == 0 {
                    return Err(super::super::u108b::win32_error(
                        api,
                        "ConvertStringSidToSidW",
                        api.get_last_error(),
                        Some(sid.to_owned()),
                    )
                    .into());
                }
                Ok(sid_slot)
            };
            state.write_sid_ptr = write_sid_string.as_deref().map(parse_sid).transpose()?;
            state.temp_write_sid_ptr = temp_write_sid_string
                .as_deref()
                .map(parse_sid)
                .transpose()?;

            let temp_dir =
                if mode == AclMode::ReadOnly || temp_dir_option == TempDirOption::Disabled {
                    None
                } else {
                    match temp_dir_option {
                        TempDirOption::Directory(path) => Some(path),
                        // Constructor validation makes this unreachable; fail loudly
                        // rather than silently widening the boundary.
                        TempDirOption::Unspecified | TempDirOption::Disabled => {
                            return Err(AclError::message(
                                "AclSandbox workspace-write temp directory was not resolved",
                            ));
                        }
                    }
                };
            if let Some(path) = &temp_dir {
                let temp_path = Path::new(path);
                if !is_existing_directory(temp_path) {
                    return Err(AclError::message(format!(
                        "AclSandbox temp dir does not exist or is not a directory: {path}"
                    )));
                }
                assert_private_temp_disjoint(&writable_dirs, temp_path)
                    .map_err(AclError::message)?;
            }
            state.temp_dir_resolved = Some(temp_dir.clone());

            let low_label_sid = make_well_known_sid(api, abi::WIN_LOW_LABEL_SID)?;
            let world_sid = make_well_known_sid(api, abi::WIN_WORLD_SID)?;
            state.sid_allocations.extend([low_label_sid, world_sid]);

            if manage_dacls {
                if let Some(write_ptr) = state.write_sid_ptr {
                    for path in &writable_dirs {
                        grant_write(api, path, write_ptr, low_label_sid, world_sid)?;
                    }
                    if let (Some(temp), Some(temp_ptr)) = (&temp_dir, state.temp_write_sid_ptr) {
                        // Record before granting: even a post-apply LocalFree
                        // failure must leave the path eligible for revocation.
                        state.granted_paths.push((temp.clone(), temp_ptr));
                        grant_write(api, temp, temp_ptr, low_label_sid, world_sid)?;
                    }
                }
            }

            let logon_sid = find_logon_sid(api, current)?;
            state.sid_allocations.push(logon_sid);
            let mut write_sids = Vec::new();
            if let Some(ptr) = state.write_sid_ptr {
                write_sids.push(ptr);
            }
            if let Some(ptr) = state.temp_write_sid_ptr {
                write_sids.push(ptr);
            }
            let restricted = create_restricted_token(
                api,
                current,
                logon_sid,
                &write_sids,
                super::super::u108b::RestrictingSidSet { world: world_sid },
                mode,
            )?;
            state.restricted_token = Some(restricted);
            restrict_token_integrity(api, restricted, low_label_sid)?;
            set_token_default_dacl_grant(
                api,
                restricted,
                state
                    .temp_write_sid_ptr
                    .or(state.write_sid_ptr)
                    .unwrap_or(world_sid),
            )?;
            if api.close_handle(current) == 0 {
                return throw_last_error(api, "CloseHandle", Some("current process token"));
            }
            state.current_token = None;
            Ok(())
        })();

        if let Err(error) = result {
            let mut cleanup_failures = Vec::new();
            if let Some(current) = state.current_token {
                if api.close_handle(current) == 0 {
                    cleanup_failures.push(
                        throw_last_error_value(
                            api,
                            "CloseHandle",
                            Some("current process token after init failure"),
                        )
                        .to_string(),
                    );
                }
            }
            if let Some(restricted) = state.restricted_token {
                if api.close_handle(restricted) == 0 {
                    cleanup_failures.push(
                        throw_last_error_value(
                            api,
                            "CloseHandle",
                            Some("restricted token after init failure"),
                        )
                        .to_string(),
                    );
                }
            }
            for (path, sid_ptr) in &state.granted_paths {
                if let Err(cleanup_error) = revoke_write(api, path, *sid_ptr) {
                    cleanup_failures.push(cleanup_error.to_string());
                }
            }
            free_sid_best_effort(
                api,
                state.write_sid_ptr,
                "workspace write SID",
                &mut cleanup_failures,
            );
            free_sid_best_effort(
                api,
                state.temp_write_sid_ptr,
                "temp write SID",
                &mut cleanup_failures,
            );
            for sid_ptr in state.sid_allocations.drain(..) {
                free_sid_best_effort(
                    api,
                    Some(sid_ptr),
                    "init SID allocation",
                    &mut cleanup_failures,
                );
            }
            if cleanup_failures.is_empty() {
                return Err(error);
            }
            let mut failures = vec![error.to_string()];
            failures.extend(cleanup_failures.iter().cloned());
            return Err(AclError::Aggregate {
                message: format!(
                    "AclSandbox init failed and {} cleanup operation(s) also failed",
                    cleanup_failures.len()
                ),
                failures,
            });
        }

        self.temp_dir_resolved = state.temp_dir_resolved;
        self.write_sid_ptr = state.write_sid_ptr;
        self.temp_write_sid_ptr = state.temp_write_sid_ptr;
        self.sid_allocations = state.sid_allocations;
        self.granted_paths = state.granted_paths;
        self.token = state.restricted_token;
        self.initialized = true;
        Ok(())
    }

    /// Spawn a process under the restricted token. The child is never created
    /// unrestricted: every token/grant/Win32 failure occurs before this point.
    pub fn spawn(&mut self, options: AclSandboxSpawnOptions) -> AclResult<AclSandboxChild<B>> {
        if !self.initialized || self.token.is_none() {
            return Err(AclError::message(
                "AclSandbox is not initialized: call init() first",
            ));
        }
        if options.control_file_descriptor.is_some() && options.stdio != AclStdio::Inherit {
            return Err(AclError::message("control pipe requires inherited stdio"));
        }
        let cwd = options.cwd.clone().unwrap_or_else(|| {
            std::env::current_dir()
                .map(|path| path.to_string_lossy().into_owned())
                .unwrap_or_else(|_| ".".into())
        });
        let spawn_options = RestrictedSpawnOptions {
            command: options.command,
            args: options.args,
            cwd,
            control_file_descriptor: options.control_file_descriptor,
        };
        let token = self.token.expect("checked above");
        let kind = if options.stdio == AclStdio::Inherit {
            ChildKind::Inherited(self.api.spawn_sandboxed_inherited(token, &spawn_options)?)
        } else {
            ChildKind::Piped(self.api.spawn_sandboxed(token, &spawn_options)?)
        };
        let child = match kind {
            ChildKind::Piped(native) => {
                // The oracle starts both drain promises at spawn time, not at
                // wait time. Owning Arc clones lets those threads run for the
                // child's whole lifetime without borrowing this sandbox.
                let stdout_api = Arc::clone(&self.api);
                let stderr_api = Arc::clone(&self.api);
                let stdout_handle = native.stdout_read;
                let stderr_handle = native.stderr_read;
                let stdout_drain = std::thread::spawn(move || stdout_api.drain_pipe(stdout_handle));
                let stderr_drain = std::thread::spawn(move || stderr_api.drain_pipe(stderr_handle));
                AclSandboxChild {
                    api: Arc::clone(&self.api),
                    kind: ChildKind::Piped(native),
                    stdout_drain: Some(stdout_drain),
                    stderr_drain: Some(stderr_drain),
                    settled: None,
                }
            }
            ChildKind::Inherited(native) => AclSandboxChild {
                api: Arc::clone(&self.api),
                kind: ChildKind::Inherited(native),
                stdout_drain: None,
                stderr_drain: None,
                settled: None,
            },
        };
        Ok(child)
    }

    /// Revoke revocable temp grants, free SIDs, close the restricted token;
    /// standing workspace ACEs deliberately remain as the reuse cache.
    pub fn dispose(&mut self) -> AclResult<()> {
        if !self.initialized {
            return Ok(());
        }
        let mut failures = Vec::new();
        if self.manage_dacls {
            for (path, sid_ptr) in self.granted_paths.clone() {
                if let Err(error) = revoke_write(self.api.as_ref(), &path, sid_ptr) {
                    failures.push(error.to_string());
                }
            }
        }
        free_sid_best_effort(
            self.api.as_ref(),
            self.write_sid_ptr,
            "workspace write SID",
            &mut failures,
        );
        free_sid_best_effort(
            self.api.as_ref(),
            self.temp_write_sid_ptr,
            "temp write SID",
            &mut failures,
        );
        if let Some(token) = self.token {
            if self.api.close_handle(token) == 0 {
                failures.push(
                    throw_last_error_value(
                        self.api.as_ref(),
                        "CloseHandle",
                        Some("restricted token"),
                    )
                    .to_string(),
                );
            }
        }
        for sid_ptr in self.sid_allocations.drain(..) {
            free_sid_best_effort(
                self.api.as_ref(),
                Some(sid_ptr),
                "init SID allocation",
                &mut failures,
            );
        }
        self.token = None;
        self.write_sid_ptr = None;
        self.temp_write_sid_ptr = None;
        self.granted_paths.clear();
        self.initialized = false;
        if failures.is_empty() {
            Ok(())
        } else {
            Err(AclError::Aggregate {
                message: format!(
                    "AclSandbox dispose completed with {} cleanup failure(s)",
                    failures.len()
                ),
                failures,
            })
        }
    }
}

enum ChildKind {
    Piped(SpawnedNative),
    Inherited(SpawnedInherited),
}

/// A running confined child. `wait` is idempotent like the oracle's promise:
/// once settled, the same result is returned again.
pub struct AclSandboxChild<B> {
    api: Arc<B>,
    kind: ChildKind,
    stdout_drain: Option<std::thread::JoinHandle<AclResult<Vec<u8>>>>,
    stderr_drain: Option<std::thread::JoinHandle<AclResult<Vec<u8>>>>,
    settled: Option<AclResult<AclSandboxChildResult>>,
}

impl<B> AclSandboxChild<B>
where
    B: Win32Bindings + RestrictedProcessSpawner + Send + Sync + 'static,
{
    pub fn pid(&self) -> u32 {
        match &self.kind {
            ChildKind::Piped(child) => child.pid,
            ChildKind::Inherited(child) => child.pid,
        }
    }

    pub fn wait(&mut self) -> AclResult<AclSandboxChildResult> {
        if let Some(result) = &self.settled {
            return result.clone();
        }
        let result = (|| {
            match self.kind {
                ChildKind::Piped(native) => {
                    // Drains were started by spawn; wait only joins them here.
                    // Waiting before draining would deadlock a full pipe.
                    let stdout_join = self
                        .stdout_drain
                        .take()
                        .expect("piped child has a stdout drain");
                    let stderr_join = self
                        .stderr_drain
                        .take()
                        .expect("piped child has a stderr drain");
                    let stdout = stdout_join
                        .join()
                        .map_err(|_| AclError::message("stdout drain thread panicked"))??;
                    let stderr = stderr_join
                        .join()
                        .map_err(|_| AclError::message("stderr drain thread panicked"))??;
                    let exit_code = self.api.wait_for_exit(native.process)?;
                    Ok(AclSandboxChildResult {
                        stdout,
                        stderr,
                        exit_code,
                    })
                }
                ChildKind::Inherited(native) => {
                    let exit_code = self.api.wait_for_exit(native.process)?;
                    if self.api.close_handle(native.job) == 0 {
                        return throw_last_error(
                            self.api.as_ref(),
                            "CloseHandle",
                            Some("kill-on-close job"),
                        );
                    }
                    Ok(AclSandboxChildResult {
                        stdout: Vec::new(),
                        stderr: Vec::new(),
                        exit_code,
                    })
                }
            }
        })();
        self.settled = Some(result.clone());
        result
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::u108b::Win32Error;
    use super::*;

    struct StubBackend;

    impl Win32Bindings for StubBackend {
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
        fn local_alloc(&self, _flags: u32, _bytes: usize) -> NativePtr {
            0
        }
        fn local_free(&self, _memory: NativePtr) -> NativePtr {
            0
        }
        fn read_memory(&self, _ptr: NativePtr, _offset: usize, _len: usize) -> Option<Vec<u8>> {
            None
        }
        fn convert_string_sid_to_sid_w(&self, _string_sid: &str, _sid: &mut NativePtr) -> i32 {
            0
        }
        fn create_well_known_sid(&self, _kind: u32, _sid: NativePtr, _size: &mut u32) -> i32 {
            0
        }
        fn is_valid_sid(&self, _sid: NativePtr) -> i32 {
            0
        }
        fn get_length_sid(&self, _sid: NativePtr) -> u32 {
            0
        }
        fn copy_sid(&self, _length: u32, _destination: NativePtr, _source: NativePtr) -> i32 {
            0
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
            _count: u32,
            _entries: &[u8],
            _old_acl: Option<NativePtr>,
            _new_acl: &mut NativePtr,
        ) -> u32 {
            0
        }
        fn initialize_acl(&self, _acl: NativePtr, _length: u32, _revision: u32) -> i32 {
            0
        }
        fn add_mandatory_ace(
            &self,
            _acl: NativePtr,
            _revision: u32,
            _ace_flags: u32,
            _policy: u32,
            _sid: NativePtr,
        ) -> i32 {
            0
        }
        fn set_named_security_info_w(
            &self,
            _path: &str,
            _object_type: u32,
            _information: u32,
            _dacl: Option<NativePtr>,
            _sacl: Option<NativePtr>,
        ) -> u32 {
            0
        }
        fn get_named_security_info_w(
            &self,
            _path: &str,
            _object_type: u32,
            _information: u32,
            _owner: &mut NativePtr,
            _group: &mut NativePtr,
            _dacl: &mut NativePtr,
            _sacl: &mut NativePtr,
            _descriptor: &mut NativePtr,
        ) -> u32 {
            0
        }
        fn get_temp_path_w(&self, buffer: &mut [u16]) -> u32 {
            let temp = std::env::temp_dir()
                .to_string_lossy()
                .encode_utf16()
                .collect::<Vec<_>>();
            let copy = temp.len().min(buffer.len());
            buffer[..copy].copy_from_slice(&temp[..copy]);
            copy as u32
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
            0
        }
        fn lock_file_ex(
            &self,
            _file: NativePtr,
            _flags: u32,
            _bytes_low: u32,
            _bytes_high: u32,
            _overlapped: &[u8; 32],
        ) -> i32 {
            0
        }
        fn unlock_file_ex(
            &self,
            _file: NativePtr,
            _bytes_low: u32,
            _bytes_high: u32,
            _overlapped: &[u8; 32],
        ) -> i32 {
            0
        }
    }

    impl RestrictedProcessSpawner for StubBackend {
        fn spawn_sandboxed(
            &self,
            _token: NativePtr,
            _options: &RestrictedSpawnOptions,
        ) -> AclResult<SpawnedNative> {
            Err(AclError::Win32(Win32Error::new("unimplemented", 0, None)))
        }
        fn spawn_sandboxed_inherited(
            &self,
            _token: NativePtr,
            _options: &RestrictedSpawnOptions,
        ) -> AclResult<SpawnedInherited> {
            Err(AclError::Win32(Win32Error::new("unimplemented", 0, None)))
        }
        fn drain_pipe(&self, _handle: NativePtr) -> AclResult<Vec<u8>> {
            Ok(Vec::new())
        }
        fn wait_for_exit(&self, _process: NativePtr) -> AclResult<u32> {
            Ok(0)
        }
    }

    fn construction_error<T>(result: Result<T, AclError>) -> AclError {
        match result {
            Ok(_) => panic!("constructor unexpectedly succeeded"),
            Err(error) => error,
        }
    }

    fn scratch_dirs() -> (String, String) {
        let root = std::env::temp_dir().join(format!("dsh-acl-test-{}", std::process::id()));
        let workspace = root.join("workspace");
        let temp = root.join("temp");
        std::fs::create_dir_all(&workspace).unwrap();
        std::fs::create_dir_all(&temp).unwrap();
        (
            workspace.to_string_lossy().into_owned(),
            temp.to_string_lossy().into_owned(),
        )
    }

    #[test]
    fn constructor_validation_messages_match_oracle() {
        let (workspace, temp) = scratch_dirs();
        let missing_sid = construction_error(AclSandbox::new(
            AclSandboxOptions {
                writable_dirs: vec![workspace.clone()],
                temp_dir: TempDirOption::Directory(temp.clone()),
                write_sid: None,
                temp_write_sid: Some("S-1-4-1-2-1".into()),
                mode: AclMode::WorkspaceWrite,
                manage_dacls: None,
            },
            StubBackend,
        ));
        assert_eq!(
            missing_sid.to_string(),
            "AclSandbox workspace-write requires a write SID — derive it from the workspace via workspaceWriteSid()"
        );

        let duplicate = construction_error(AclSandbox::new(
            AclSandboxOptions {
                writable_dirs: vec![workspace.clone()],
                temp_dir: TempDirOption::Directory(temp),
                write_sid: Some("S-1-4-1-2".into()),
                temp_write_sid: Some("S-1-4-1-2".into()),
                mode: AclMode::WorkspaceWrite,
                manage_dacls: None,
            },
            StubBackend,
        ));
        assert_eq!(
            duplicate.to_string(),
            "AclSandbox workspace and temp write SIDs must be distinct"
        );
    }

    #[test]
    fn constructor_rejects_read_only_grants_and_missing_directories() {
        let (workspace, temp) = scratch_dirs();
        let read_only = construction_error(AclSandbox::new(
            AclSandboxOptions {
                writable_dirs: Vec::new(),
                temp_dir: TempDirOption::Directory(temp),
                write_sid: None,
                temp_write_sid: None,
                mode: AclMode::ReadOnly,
                manage_dacls: None,
            },
            StubBackend,
        ));
        assert_eq!(
            read_only.to_string(),
            "AclSandbox read-only does not accept a temp directory"
        );

        let missing = construction_error(AclSandbox::new(
            AclSandboxOptions {
                writable_dirs: vec![format!("{workspace}-missing")],
                temp_dir: TempDirOption::Disabled,
                write_sid: Some("S-1-4-1-2".into()),
                temp_write_sid: None,
                mode: AclMode::WorkspaceWrite,
                manage_dacls: None,
            },
            StubBackend,
        ));
        assert!(
            missing
                .to_string()
                .contains("AclSandbox writable dir does not exist or is not a directory:")
        );
    }
    #[test]
    fn spawn_rejects_control_pipe_before_process_creation() {
        let mut sandbox = AclSandbox::new(
            AclSandboxOptions {
                writable_dirs: Vec::new(),
                temp_dir: TempDirOption::Disabled,
                write_sid: None,
                temp_write_sid: None,
                mode: AclMode::ReadOnly,
                manage_dacls: None,
            },
            StubBackend,
        )
        .unwrap();
        sandbox.initialized = true;
        sandbox.token = Some(42);
        let mut options = AclSandboxSpawnOptions::new("probe.exe");
        options.control_file_descriptor = Some(7);
        assert_eq!(
            construction_error(sandbox.spawn(options)).to_string(),
            "control pipe requires inherited stdio"
        );
    }

    #[test]
    fn piped_child_joins_spawn_time_drains_and_wait_is_idempotent() {
        let api = Arc::new(StubBackend);
        let stdout_api = Arc::clone(&api);
        let stderr_api = Arc::clone(&api);
        let mut child = AclSandboxChild {
            api,
            kind: ChildKind::Piped(SpawnedNative {
                pid: 1234,
                process: 50,
                stdout_read: 51,
                stderr_read: 52,
            }),
            stdout_drain: Some(std::thread::spawn(move || stdout_api.drain_pipe(51))),
            stderr_drain: Some(std::thread::spawn(move || stderr_api.drain_pipe(52))),
            settled: None,
        };
        let first = child.wait().unwrap();
        assert_eq!(first.exit_code, 0);
        assert!(first.stdout.is_empty());
        assert!(first.stderr.is_empty());
        assert_eq!(child.wait().unwrap(), first);
    }

    #[test]
    fn inherited_child_closes_job_and_returns_empty_stdio() {
        let mut child = AclSandboxChild {
            api: Arc::new(StubBackend),
            kind: ChildKind::Inherited(SpawnedInherited {
                pid: 1234,
                process: 50,
                job: 60,
            }),
            stdout_drain: None,
            stderr_drain: None,
            settled: None,
        };
        let result = child.wait().unwrap();
        assert_eq!(result.exit_code, 0);
        assert!(result.stdout.is_empty());
        assert!(result.stderr.is_empty());
    }
}
