use base64::{Engine, engine::general_purpose::STANDARD};
use dsh_fs_fs::{
    DirEntry, EditOutcome, EditRequest, EntryKind, FileSystem, FsError, FsErrorCode, FsInfo,
    FsResult, FsTarget, FsVersion, WriteIntent, WriteOutcome,
};
use dsh_sandbox_sandbox::units::u110b::Policy;
use dsh_ssh_ssh_helper_runtime::units::u106c::Transport;
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{path::Path, sync::Arc};

pub struct RemoteFileSystem {
    transport: Arc<dyn Transport>,
    policy: Policy,
}

impl RemoteFileSystem {
    pub fn new(transport: Arc<dyn Transport>, policy: Policy) -> Self {
        Self { transport, policy }
    }

    fn request<T: DeserializeOwned>(&self, method: &'static str, payload: Value) -> FsResult<T> {
        let reply = self.transport.request(method, payload).map_err(|error| {
            use FsErrorCode::*;
            let codes = [
                NotFound,
                NotDirectory,
                NotText,
                NotRegularFile,
                TooLarge,
                PermissionDenied,
                SandboxDenied,
                StaleVersion,
                NotObserved,
                AmbiguousEdit,
                EditNotFound,
            ];
            let code = codes
                .into_iter()
                .find(|code| Some(code.as_str()) == error.code.as_deref())
                .unwrap_or(IoError);
            FsError::new(code, error.message)
        })?;
        serde_json::from_value(reply).map_err(|error| protocol(method, error))
    }

    fn policy(&self) -> FsResult<Value> {
        let workspace = path(&self.policy.workspace_root)?;
        let roots = self
            .policy
            .additional_writable_roots
            .iter()
            .map(|value| path(value))
            .collect::<FsResult<Vec<_>>>()?;
        Ok(
            json!({"mode":self.policy.mode.as_str(),"workspaceRoot":workspace,"additionalWritableRoots":roots}),
        )
    }
}

impl FileSystem for RemoteFileSystem {
    fn resolve(&self, input: &Path) -> FsResult<FsTarget> {
        self.request::<Target>("fs.resolve", json!({"path":path(input)?}))?
            .into_target()
    }
    fn stat(&self, target: &FsTarget) -> FsResult<Option<FsInfo>> {
        Ok(self
            .request::<Option<Info>>("fs.stat", json!({"target":wire_target(target)?}))?
            .map(Info::into_info))
    }
    fn lstat(&self, input: &Path) -> FsResult<Option<FsInfo>> {
        Ok(self
            .request::<Option<Info>>("fs.lstat", json!({"path":path(input)?}))?
            .map(Info::into_info))
    }
    fn list_dir(&self, target: &FsTarget) -> FsResult<Vec<DirEntry>> {
        self.request::<Vec<Entry>>("fs.list", json!({"target":wire_target(target)?}))?
            .into_iter()
            .map(|entry| {
                let info = entry.version.map(|version| FsInfo {
                    version: FsVersion(version),
                    kind: entry.kind.into_kind(),
                    size: entry.size.unwrap_or(0),
                });
                Ok(DirEntry {
                    name: entry.name.into(),
                    target: entry.target.into_target()?,
                    info,
                })
            })
            .collect()
    }
    fn read_text(&self, target: &FsTarget) -> FsResult<String> {
        self.request("fs.readText", json!({"target":wire_target(target)?}))
    }
    fn read_bytes(&self, target: &FsTarget, max_bytes: u64) -> FsResult<Vec<u8>> {
        let encoded: String = self.request(
            "fs.readBytes",
            json!({"target":wire_target(target)?,"maxBytes":max_bytes}),
        )?;
        let max_encoded = max_bytes.div_ceil(3).saturating_mul(4);
        if encoded.len() as u64 > max_encoded {
            return Err(FsError::new(
                FsErrorCode::TooLarge,
                "remote read exceeded the byte limit",
            ));
        }
        let bytes = STANDARD
            .decode(encoded)
            .map_err(|error| protocol("fs.readBytes", error))?;
        if bytes.len() as u64 > max_bytes {
            return Err(FsError::new(
                FsErrorCode::TooLarge,
                "remote read exceeded the byte limit",
            ));
        }
        Ok(bytes)
    }
    fn write_text(
        &self,
        target: &FsTarget,
        text: &str,
        intent: Option<WriteIntent<'_>>,
    ) -> FsResult<WriteOutcome> {
        let mut payload =
            json!({"target":wire_target(target)?,"content":text,"policy":self.policy()?});
        if let Some(intent) = intent {
            payload["expected"] = match intent {
                WriteIntent::CreateIfAbsent => json!({"kind":"createIfAbsent"}),
                WriteIntent::ReplaceIfVersion(version) => {
                    json!({"kind":"replaceIfVersion","version":version.0})
                }
            };
        }
        let result: WriteResult = self.request("fs.write", payload)?;
        Ok(WriteOutcome {
            created: matches!(result.operation, Operation::Create),
            version: FsVersion(result.version),
            before: result.before,
            after: result.after,
        })
    }
    fn edit_text(
        &self,
        target: &FsTarget,
        edit: EditRequest<'_>,
        expected: Option<&FsVersion>,
    ) -> FsResult<EditOutcome> {
        let mut payload = json!({"target":wire_target(target)?,"edit":{"oldString":edit.old,"newString":edit.new,"replaceAll":edit.replace_all},"policy":self.policy()?});
        if let Some(expected) = expected {
            payload["expected"] = json!({"version":expected.0});
        }
        let result: EditResult = self.request("fs.edit", payload)?;
        Ok(EditOutcome {
            version: FsVersion(result.version),
            before: result.before,
            after: result.after,
        })
    }
}

fn path(value: &Path) -> FsResult<&str> {
    value
        .to_str()
        .filter(|value| !value.contains('\0'))
        .ok_or_else(|| protocol("path", "expected a UTF-8 path without NUL"))
}
fn wire_target(value: &FsTarget) -> FsResult<Value> {
    let key = path(&value.key)?;
    if !key.starts_with('/') {
        return Err(protocol("target", "expected an absolute POSIX path"));
    }
    Ok(json!({"targetKey":key,"displayPath":path(&value.display_path)?}))
}
fn protocol(method: &str, detail: impl std::fmt::Display) -> FsError {
    FsError::new(
        FsErrorCode::IoError,
        format!("invalid SSH filesystem response for {method}: {detail}"),
    )
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Target {
    target_key: String,
    display_path: String,
}
impl Target {
    fn into_target(self) -> FsResult<FsTarget> {
        if !self.target_key.starts_with('/') || self.target_key.contains('\0') {
            return Err(protocol("target", "expected an absolute POSIX path"));
        }
        Ok(FsTarget {
            key: self.target_key.into(),
            display_path: self.display_path.into(),
        })
    }
}
#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Kind {
    File,
    Directory,
    Symlink,
    Other,
}
impl Kind {
    fn into_kind(self) -> EntryKind {
        match self {
            Self::File => EntryKind::File,
            Self::Directory => EntryKind::Directory,
            Self::Symlink => EntryKind::Symlink,
            Self::Other => EntryKind::Other,
        }
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Info {
    version: String,
    #[serde(rename = "type")]
    kind: Kind,
    size: Option<u64>,
}
impl Info {
    fn into_info(self) -> FsInfo {
        FsInfo {
            version: FsVersion(self.version),
            kind: self.kind.into_kind(),
            size: self.size.unwrap_or(0),
        }
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    name: String,
    target: Target,
    #[serde(rename = "type")]
    kind: Kind,
    version: Option<String>,
    size: Option<u64>,
}
#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Operation {
    Create,
    Update,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WriteResult {
    operation: Operation,
    version: String,
    before: Option<String>,
    after: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EditResult {
    version: String,
    before: String,
    after: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_sandbox_sandbox::units::u110b::SandboxMode;
    use dsh_ssh_ssh_helper_runtime::units::u106c::RemoteError;
    use dsh_subprocess_subprocess::{RunningProcess, SpawnSpec, units::u111c::InteractiveChild};
    use std::io;

    struct Fixture;
    impl Transport for Fixture {
        fn request(&self, method: &'static str, params: Value) -> Result<Value, RemoteError> {
            match method {
                "fs.resolve" => Ok(json!({"targetKey":"/remote/file","displayPath":"/work/file"})),
                "fs.stat" => Ok(Value::Null),
                "fs.readBytes" => Ok(json!("YWJj")),
                "fs.write" => {
                    assert_eq!(params["target"]["targetKey"], "/remote/file");
                    assert_eq!(params["expected"]["version"], "old");
                    assert_eq!(params["policy"]["mode"], "workspace-write");
                    Err(RemoteError {
                        code: Some("FS_STALE_VERSION".into()),
                        message: "remote changed".into(),
                    })
                }
                _ => panic!("unexpected operation"),
            }
        }
        fn spawn(&self, _: SpawnSpec) -> io::Result<Box<dyn RunningProcess>> {
            unreachable!()
        }
        fn spawn_interactive(&self, _: SpawnSpec) -> io::Result<InteractiveChild> {
            unreachable!()
        }
    }

    #[test]
    fn preserves_remote_identity_and_guards_and_rejects_oversized_reads() {
        let fs = RemoteFileSystem::new(
            Arc::new(Fixture),
            Policy {
                mode: SandboxMode::WorkspaceWrite,
                workspace_root: "/work".into(),
                additional_writable_roots: Vec::new(),
            },
        );
        let target = fs.resolve(Path::new("file")).unwrap();
        assert_eq!(target.display_path, Path::new("/work/file"));
        assert!(fs.stat(&target).unwrap().is_none());
        assert_eq!(fs.read_bytes(&target, 3).unwrap(), b"abc");
        assert_eq!(
            fs.read_bytes(&target, 2).unwrap_err().code,
            FsErrorCode::TooLarge
        );
        let error = fs
            .write_text(
                &target,
                "new",
                Some(WriteIntent::ReplaceIfVersion(&FsVersion("old".into()))),
            )
            .unwrap_err();
        assert_eq!(error.code, FsErrorCode::StaleVersion);
        assert_eq!(error.to_string(), "remote changed");
    }
}
