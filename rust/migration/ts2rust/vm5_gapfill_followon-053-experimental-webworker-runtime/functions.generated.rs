// GENERATED MIGRATION SKELETON — complete exact behavior from IR.
#![allow(dead_code, unused_variables)]


// source: packages/experimental/webworker-runtime/src/node/builtin_modules/implemented/fs.ts
pub fn read_file_sync(path: PathArg, options: EncodingOption) -> BufferString {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/experimental/webworker-runtime/src/node/builtin_modules/implemented/fs.ts
pub fn write_file_sync(path: PathArg, data: StringUint8Array, options: VfsWriteOptions) -> () {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/experimental/webworker-runtime/src/node/builtin_modules/implemented/fs.ts
pub fn append_file_sync(path: PathArg, data: StringUint8Array) -> () {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/experimental/webworker-runtime/src/node/builtin_modules/implemented/fs.ts
pub fn exists_sync(path: PathArg) -> bool {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/experimental/webworker-runtime/src/node/builtin_modules/implemented/fs.ts
pub fn stat_sync(path: PathArg, options: VfsStatOptions) -> VfsStatsVfsBigIntStats {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/experimental/webworker-runtime/src/node/builtin_modules/implemented/fs.ts
pub fn stat(path: PathArg, options_or_callback: VfsStatOptionsErrorNodeJSErrnoExceptionNullStatsVfsStatsVfsBigIntStatsVoid, maybe_callback: ErrorNodeJSErrnoExceptionNullStatsVfsStatsVfsBigIntStatsVoid) -> () {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/experimental/webworker-runtime/src/node/builtin_modules/implemented/fs.ts
pub fn chmod_sync(path: PathArg, mode: NumberString) -> () {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/experimental/webworker-runtime/src/node/builtin_modules/implemented/fs.ts
pub fn lstat_sync(path: PathArg, options: VfsStatOptions) -> VfsStatsVfsBigIntStats {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/experimental/webworker-runtime/src/node/builtin_modules/implemented/fs.ts
pub fn lstat(path: PathArg, options_or_callback: VfsStatOptionsErrorNodeJSErrnoExceptionNullStatsVfsStatsVfsBigIntStatsVoid, maybe_callback: ErrorNodeJSErrnoExceptionNullStatsVfsStatsVfsBigIntStatsVoid) -> () {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/experimental/webworker-runtime/src/node/builtin_modules/implemented/fs.ts
pub fn realpath_sync(path: PathArg) -> String {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/experimental/webworker-runtime/src/node/builtin_modules/implemented/fs.ts
pub fn realpath(path: PathArg, callback: ErrorNodeJSErrnoExceptionNullPathStringVoid) -> () {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/experimental/webworker-runtime/src/node/builtin_modules/implemented/fs.ts
pub fn readdir_sync(path: PathArg, options: Option<serde_json::Value>) -> Vec<StringDirent> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/experimental/webworker-runtime/src/node/builtin_modules/implemented/fs.ts
pub fn mkdir_sync(path: PathArg, options: serde_json::Value) -> Option<String> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/experimental/webworker-runtime/src/node/builtin_modules/implemented/fs.ts
pub fn mkdtemp_sync(prefix: String) -> String {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/experimental/webworker-runtime/src/node/builtin_modules/implemented/fs.ts
pub fn rm_sync(path: PathArg, options: serde_json::Value) -> () {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/experimental/webworker-runtime/src/node/builtin_modules/implemented/fs.ts
pub fn unlink_sync(path: PathArg) -> () {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/experimental/webworker-runtime/src/node/builtin_modules/implemented/fs.ts
pub fn rename_sync(from: PathArg, to: PathArg) -> () {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/experimental/webworker-runtime/src/node/builtin_modules/implemented/fs.ts
pub fn access_sync(path: PathArg) -> () {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/experimental/webworker-runtime/src/node/builtin_modules/implemented/fs.ts
pub fn open_sync(path: PathArg, flags: serde_json::Value, mode: f64) -> f64 {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/experimental/webworker-runtime/src/node/builtin_modules/implemented/fs.ts
pub fn read_sync(fd: f64, buffer: Uint8Array, offset: serde_json::Value, length: serde_json::Value, position: Option<f64>) -> f64 {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/experimental/webworker-runtime/src/node/builtin_modules/implemented/fs.ts
pub fn write_sync(fd: f64, data: StringUint8Array) -> f64 {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/experimental/webworker-runtime/src/node/builtin_modules/implemented/fs.ts
pub fn close_sync(fd: f64) -> () {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/experimental/webworker-runtime/src/node/builtin_modules/implemented/fs.ts
pub fn link_sync(from: PathArg, to: PathArg) -> () {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/experimental/webworker-runtime/src/node/builtin_modules/implemented/fs.ts
pub fn open_handle_sync(path: PathArg, flags: serde_json::Value, mode: f64) -> FileHandle {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/experimental/webworker-runtime/src/node/builtin_modules/implemented/fs.ts
pub fn destroy_file_stream(stream: FileStreamState, signal: Option<AbortSignal>, on_abort: Option<Void>, error: Option<Error>, callback: ErrorErrorNullVoid) -> () {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/experimental/webworker-runtime/src/node/builtin_modules/implemented/fs.ts
pub fn close_file_stream(stream: ClosableFileStream, callback: ErrorNodeJSErrnoExceptionNullVoid) -> () {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/experimental/webworker-runtime/src/node/builtin_modules/implemented/fs.ts
pub fn open_read_descriptor(stream: ReadDescriptorTarget, path: String, flags: String, callback: ErrorErrorNullVoid) -> () {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/experimental/webworker-runtime/src/node/builtin_modules/implemented/fs.ts
pub fn create_read_stream(path: PathArg, options: ReadStreamOptionsBufferEncoding) -> ReadStream {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/experimental/webworker-runtime/src/node/builtin_modules/implemented/fs.ts
pub fn create_write_stream(path: PathArg, options: WriteStreamOptionsBufferEncoding) -> WriteStream {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/experimental/webworker-runtime/src/node/builtin_modules/implemented/fs.ts
pub fn opendir_sync(path: PathArg) -> Dir {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/experimental/webworker-runtime/src/storage/memory.ts
pub fn fail(code: String, syscall: String, path: String, detail: String) -> Never {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/experimental/webworker-runtime/src/storage/memory.ts
pub fn encoding_of(options: VfsReadOptions) -> Option<VfsEncoding> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/experimental/webworker-runtime/src/storage/memory.ts
pub fn stats_of(size: f64, mtime_ms: f64, directory: bool, ino: Bigint, mode: f64) -> VfsStats {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/experimental/webworker-runtime/src/storage/memory.ts
pub fn big_int_stats_of(size: f64, mtime_ms: f64, directory: bool, ino: Bigint, mode: f64, nlink: serde_json::Value) -> VfsBigIntStats {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/experimental/webworker-runtime/src/storage/memory.ts
pub fn open_mode(flags: String) -> OpenMode {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/experimental/webworker-runtime/src/storage/memory.ts
pub fn resize(bytes: Uint8Array, length: f64) -> Uint8Array {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/experimental/webworker-runtime/src/storage/memory.ts
pub fn load_vfs_image(image: Uint8Array, root: serde_json::Value, vfs: serde_json::Value) -> MemoryVfs {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/experimental/webworker-runtime/src/storage/memory.ts
pub fn load_vfs_overlay(image: Uint8Array, root: String, vfs: MemoryVfs) -> MemoryVfs {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/experimental/webworker-runtime/src/transport/tunnel.ts
pub fn describe_failure(reason: serde_json::Value) -> String {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/experimental/webworker-runtime/src/transport/tunnel.ts
pub fn to_transferable(bytes: Uint8Array) -> ArrayBuffer {
    todo!("port exact TypeScript body from migration IR")
}
