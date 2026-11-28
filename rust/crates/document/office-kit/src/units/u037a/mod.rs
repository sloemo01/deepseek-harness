//! Migration unit `u037a`: native Office conversion provider behavior.
//!
//! This unit ports `packages/document/office-kit`: branded identities, classified errors,
//! validated output reads, bounded output retention, source-admission and conversion sharing,
//! Kit package location helpers, and the engine-backed provider lifecycle.

pub mod cancel;
pub mod config;
pub mod errors;
pub mod identity;
pub mod locate;
pub mod output;
pub mod outputs;
pub mod provider;
pub mod queue;
pub mod remote;
mod sha256;
pub mod types;

#[cfg(test)]
mod provider_tests;

pub use cancel::CancellationToken;
pub use config::Config;
pub use errors::{OfficeKitError, OfficeKitErrorCode};
pub use identity::{
    OfficeKitGeneration, OfficeKitKey, OfficeSourceKey, office_kit_generation, office_kit_key,
    office_source_key,
};
pub use locate::{
    EnginePackageError, EnginePackageResolver, KitEntryLookup, KitModuleResolution,
    create_engine_package_resolver, resolve_kit_module, unpacked_path,
};
pub use output::{read_output, read_pdf, read_png};
pub use outputs::{OutputStore, OutputStoreOptions, generated_directories, owner_directory};
pub use provider::{
    EngineFileReport, EngineImageFile, EngineImagesReport, EngineRenderResult, OfficeConverter,
    OfficeConverterFactory, OfficeKit,
};
pub use queue::{
    ConversionQueue, EngineRequest, OfficeOperation, OfficeOperationOutput, QueueRequest,
    QueueResult, StoredOutput, output_bytes,
};
pub use remote::{
    FileSystem, FsInfo, FsInfoKind, FsTarget, OfficeAccessError, OfficeFileAccess,
    OfficeRenderError, WorkspaceFileBytes, WorkspaceFileRange, WorkspaceFileScope,
    WorkspaceFileStat, WorkspaceFiles, render_workspace_file,
};
pub use types::*;
