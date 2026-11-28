// GENERATED MIGRATION SKELETON — complete exact behavior from IR.
#![allow(dead_code)]


// source: packages/experimental/webworker-runtime/src/node/builtin_modules/implemented/fs.ts
pub type PathArg = StringURLUint8Array;


// source: packages/experimental/webworker-runtime/src/node/builtin_modules/implemented/fs.ts
pub type EncodingOption = Option<BufferEncodingEncodingBufferEncodingNull>;


// source: packages/experimental/webworker-runtime/src/node/builtin_modules/implemented/fs.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct OpenFile {
    pub file: VfsOpenFile,
    pub position: f64,
}


// source: packages/experimental/webworker-runtime/src/node/builtin_modules/implemented/fs.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct FileHandle {
    pub fd: f64,
}


// source: packages/experimental/webworker-runtime/src/node/builtin_modules/implemented/fs.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ReadStreamOptions {
    pub flags: Option<String>,
    pub encoding: Option<BufferEncoding>,
    #[serde(rename = "autoClose")]
    pub auto_close: Option<bool>,
    #[serde(rename = "emitClose")]
    pub emit_close: Option<bool>,
    pub start: Option<f64>,
    pub end: Option<f64>,
    #[serde(rename = "highWaterMark")]
    pub high_water_mark: Option<f64>,
    pub signal: Option<AbortSignal>,
}


// source: packages/experimental/webworker-runtime/src/node/builtin_modules/implemented/fs.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct WriteStreamOptions {
    pub flags: Option<String>,
    pub encoding: Option<BufferEncoding>,
    pub mode: Option<f64>,
    #[serde(rename = "autoClose")]
    pub auto_close: Option<bool>,
    #[serde(rename = "emitClose")]
    pub emit_close: Option<bool>,
    pub start: Option<f64>,
    #[serde(rename = "highWaterMark")]
    pub high_water_mark: Option<f64>,
    pub signal: Option<AbortSignal>,
}


// source: packages/experimental/webworker-runtime/src/node/builtin_modules/implemented/fs.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct FileStreamState {
    pub fd: Option<f64>,
    pub pending: bool,
}


// source: packages/experimental/webworker-runtime/src/node/builtin_modules/implemented/fs.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ClosableFileStream {

}


// source: packages/experimental/webworker-runtime/src/node/builtin_modules/implemented/fs.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ReadDescriptorTarget {
    pub fd: Option<f64>,
    pub pending: bool,
}


// source: packages/experimental/webworker-runtime/src/node/builtin_modules/implemented/fs.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct Dir {
    pub path: String,
}


// source: packages/experimental/webworker-runtime/src/node/builtin_modules/implemented/fs.ts
pub type OwnSignature = ConstantsPromisesDirentFSWatcherStatWatcherReadStreamWriteStreamReadFileSyncWriteFileSyncAppendFileSyncStatSyncLstatSyncRealpathSyncRealpathReaddirSyncMkdirSyncMkdtempSyncRmSyncOpendirSyncOpenSyncReadSyncWriteSyncStatLstatWatchWatchFileUnwatchFileCreateReadStreamCreateWriteStream;


// source: packages/experimental/webworker-runtime/src/node/builtin_modules/implemented/fs.ts
pub type NodeFace = Partial;


// source: packages/experimental/webworker-runtime/src/storage/memory.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct FileNode {
    pub bytes: Uint8Array,
    #[serde(rename = "mtimeMs")]
    pub mtime_ms: f64,
    pub mode: f64,
    pub identity: Option<Bigint>,
    pub paths: Option<StringSet>,
}


// source: packages/experimental/webworker-runtime/src/storage/memory.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct DeferredArchiveState {
    pub name: String,
    pub root: String,
    pub load: Promise,
    pub files: ReadonlyMap,
    pub fetching: (),
}


// source: packages/experimental/webworker-runtime/src/storage/memory.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct DeferredFile {
    pub size: f64,
    pub mode: f64,
    #[serde(rename = "mtimeMs")]
    pub mtime_ms: f64,
    pub archive: DeferredArchiveState,
}


// source: packages/experimental/webworker-runtime/src/storage/memory.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct OpenMode {
    pub readable: bool,
    pub writable: bool,
    pub append: bool,
    pub create: bool,
    pub truncate: bool,
    pub exclusive: bool,
}


// source: packages/experimental/webworker-runtime/src/storage/memory.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct MemoryVfsOptions {
    pub sink: Option<VfsMutationSink>,
}


// source: packages/experimental/webworker-runtime/src/transport/tunnel.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct TunnelPort {

}


// source: packages/experimental/webworker-runtime/src/transport/tunnel.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct TunnelSeams {
    #[serde(rename = "directFetch")]
    pub direct_fetch: RequestRequestPromise,
    #[serde(rename = "bootPayload")]
    pub boot_payload: Unknown,
    #[serde(rename = "packageAssets")]
    pub package_assets: Uint8Array,
    #[serde(rename = "openStream")]
    pub open_stream: EndpointStringPayloadUnknownUplinkAsyncIterable,
    #[serde(rename = "streamFailure")]
    pub stream_failure: ErrorUnknownReadonlyCodeStringReadonlyMessageStringReadonlyDetailsObject,
}


// source: packages/experimental/webworker-runtime/src/transport/tunnel.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct TunnelServerOptions {
    pub port: TunnelPort,
    #[serde(rename = "requestListener")]
    pub request_listener: Promise,
    #[serde(rename = "privilegedMethods")]
    pub privileged_methods: Option<ReadonlySet>,
    #[serde(rename = "unaryApiLane")]
    pub unary_api_lane: Option<String>,
}


// source: packages/experimental/webworker-runtime/src/transport/tunnel.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct InFlight {

}


// source: packages/experimental/webworker-runtime/src/transport/tunnel.ts
pub type QueuedFrame = TunnelRequestFrameTunnelStreamOpenFrame;
