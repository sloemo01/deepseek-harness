// GENERATED MIGRATION SKELETON — complete exact behavior from IR.
#![allow(dead_code)]


// source: packages/experimental/webworker-runtime/src/client/client.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct BootPayload {
    pub injections: Vec<IndexInjection>,
}


// source: packages/experimental/webworker-runtime/src/client/client.ts
pub type TunnelFetch = InputURLStringInitRequestInitPromise;


// source: packages/experimental/webworker-runtime/src/client/client.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct PendingUnary {

}


// source: packages/experimental/webworker-runtime/src/client/client.ts
pub type LogicalStreamFrame = TunnelStreamItemFrameTunnelStreamEndFrameTunnelStreamErrorFrame;


// source: packages/experimental/webworker-runtime/src/client/client.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct UplinkPump {
    pub done: (),
}


// source: packages/experimental/webworker-runtime/src/client/client.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct LogicalStream {
    pub inbox: LogicalStreamInbox,
    pub pump: Option<UplinkPump>,
}


// source: packages/experimental/webworker-runtime/src/client/client.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct TunnelStreamFailureMarker {
    pub kind: String,
    pub code: Option<String>,
    pub details: Option<serde_json::Value>,
}


// source: packages/experimental/webworker-runtime/src/compile/transform.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct Node {
    pub type: String,
    pub start: f64,
    pub end: f64,
}


// source: packages/experimental/webworker-runtime/src/compile/transform.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct Edit {
    pub start: f64,
    pub end: f64,
    pub render: InnerFromNumberToNumberStringString,
}


// source: packages/experimental/webworker-runtime/src/compile/transform.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct Binding {
    pub exported: String,
    pub local: String,
}


// source: packages/experimental/webworker-runtime/src/compile/transform.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ImportedBinding {
    pub held: String,
    pub kind: String,
    pub imported: String,
}


// source: packages/experimental/webworker-runtime/src/compile/transform.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ImportCandidate {
    pub node: Node,
    pub parent: Node,
    pub key: Option<String>,
    #[serde(rename = "statementStart")]
    pub statement_start: Option<f64>,
    pub binding: ImportedBinding,
}


// source: packages/experimental/webworker-runtime/src/compile/transform.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct TransformedModule {
    pub code: String,
    #[serde(rename = "moduleRequests")]
    pub module_requests: Vec<String>,
    #[serde(rename = "metaResolveRequests")]
    pub meta_resolve_requests: Vec<String>,
}


// source: packages/experimental/webworker-runtime/src/compile/transform.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct LoweredModule {
    pub code: String,
    pub lowered: bool,
    #[serde(rename = "moduleRequests")]
    pub module_requests: Vec<String>,
    #[serde(rename = "metaResolveRequests")]
    pub meta_resolve_requests: Vec<String>,
}


// source: packages/experimental/webworker-runtime/src/shell/interpret.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ShellRunOptions {
    pub cwd: String,
    pub env: std::collections::HashMap<String, String>,
    pub stdin: Option<String>,
    pub signal: Option<AbortSignal>,
    pub fs: Option<ShellFileSystem>,
    #[serde(rename = "onOutput")]
    pub on_output: Option<StreamStdoutStderrTextStringVoid>,
}


// source: packages/experimental/webworker-runtime/src/shell/interpret.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct Sink {
    pub write: TextStringVoid,
}


// source: packages/experimental/webworker-runtime/src/storage/types.ts
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
pub enum VfsEncoding {
    #[serde(rename = "utf8")]
    Utf8,
    #[serde(rename = "utf-8")]
    Utf8,
}


// source: packages/experimental/webworker-runtime/src/storage/types.ts
pub type VfsReadOptions = Option<VfsEncodingEncodingVfsEncodingNull>;


// source: packages/experimental/webworker-runtime/src/storage/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct VfsError {
    pub code: String,
    pub path: String,
    pub syscall: String,
}


// source: packages/experimental/webworker-runtime/src/storage/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct VfsStats {
    pub size: f64,
    pub ino: f64,
    #[serde(rename = "mtimeMs")]
    pub mtime_ms: f64,
    #[serde(rename = "ctimeMs")]
    pub ctime_ms: f64,
    #[serde(rename = "atimeMs")]
    pub atime_ms: f64,
    #[serde(rename = "birthtimeMs")]
    pub birthtime_ms: f64,
    pub mtime: Date,
    pub mode: f64,
}


// source: packages/experimental/webworker-runtime/src/storage/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct VfsBigIntStats {
    pub size: Bigint,
    pub mode: Bigint,
    pub dev: Bigint,
    pub ino: Bigint,
    pub nlink: Bigint,
    #[serde(rename = "mtimeMs")]
    pub mtime_ms: Bigint,
    #[serde(rename = "mtimeNs")]
    pub mtime_ns: Bigint,
    #[serde(rename = "ctimeMs")]
    pub ctime_ms: Bigint,
    #[serde(rename = "ctimeNs")]
    pub ctime_ns: Bigint,
    #[serde(rename = "atimeMs")]
    pub atime_ms: Bigint,
    #[serde(rename = "atimeNs")]
    pub atime_ns: Bigint,
    #[serde(rename = "birthtimeMs")]
    pub birthtime_ms: Bigint,
    #[serde(rename = "birthtimeNs")]
    pub birthtime_ns: Bigint,
    pub mtime: Date,
    pub ctime: Date,
    pub atime: Date,
    pub birthtime: Date,
}


// source: packages/experimental/webworker-runtime/src/storage/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct VfsStatOptions {
    pub bigint: Option<bool>,
}


// source: packages/experimental/webworker-runtime/src/storage/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct VfsWriteOptions {
    pub encoding: Option<VfsEncoding>,
    pub mode: Option<f64>,
    pub flag: Option<String>,
}


// source: packages/experimental/webworker-runtime/src/storage/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct VfsSeedOptions {
    pub mode: Option<f64>,
    #[serde(rename = "mtimeMs")]
    pub mtime_ms: Option<f64>,
}


// source: packages/experimental/webworker-runtime/src/storage/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct VfsDirent {
    pub name: String,
    #[serde(rename = "parentPath")]
    pub parent_path: String,
}


// source: packages/experimental/webworker-runtime/src/storage/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct VfsDir {
    pub path: String,
}


// source: packages/experimental/webworker-runtime/src/storage/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct VfsFileHandle {

}


// source: packages/experimental/webworker-runtime/src/storage/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct VfsOpenFile {
    pub readable: bool,
    pub writable: bool,
    pub append: bool,
}


// source: packages/experimental/webworker-runtime/src/storage/types.ts
pub type VfsMutation = ReadonlyKindWriteReadonlyPathStringReadonlyBytesUint8ArrayReadonlyModeNumberReadonlyEntryChangedBooleanReadonlyAppendedFromNumberReadonlyKindMkdirReadonlyPathStringReadonlyModeNumberReadonlyKindRemoveReadonlyPathStringReadonlyKindChmodReadonlyPathStringReadonlyModeNumber;


// source: packages/experimental/webworker-runtime/src/storage/types.ts
pub type VfsMutationListener = MutationVfsMutationVoid;


// source: packages/experimental/webworker-runtime/src/storage/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct VfsDeferredFile {
    pub path: String,
    pub size: f64,
}


// source: packages/experimental/webworker-runtime/src/storage/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct VfsDeferredArchive {
    pub name: String,
    pub root: String,
    pub files: Vec<VfsDeferredFile>,
}


// source: packages/experimental/webworker-runtime/src/storage/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct VfsMutationSink {

}


// source: packages/experimental/webworker-runtime/src/storage/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct Vfs {
    pub promises: serde_json::Value,
}
