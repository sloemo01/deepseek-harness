//! Host LibreOffice conversion provider orchestration.
//!
//! The engine itself is isolated behind [`OfficeConverter`]; queueing, scratch-file lifecycle,
//! output validation, result caching, output-store retention, and converter-slot reuse are native
//! Rust behavior in this module.

use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use dsh_prelude::async_trait;
use dsh_prelude::futures::future::BoxFuture;
use dsh_prelude::tokio::fs;
use dsh_prelude::uuid::Uuid;

use crate::units::u037a::cancel::CancellationToken;
use crate::units::u037a::config::Config;
use crate::units::u037a::errors::{OfficeKitError, OfficeKitErrorCode};
use crate::units::u037a::identity::{OfficeKitGeneration, office_kit_generation};
use crate::units::u037a::output::{read_output, read_pdf, read_png};
use crate::units::u037a::outputs::{OutputStore, OutputStoreOptions};
use crate::units::u037a::queue::{
    ConversionQueue, EngineRequest, OfficeOperation, OfficeOperationOutput, QueueRequest,
};
use crate::units::u037a::remote::{
    OfficeFileAccess, OfficeRenderError, WorkspaceFileScope, render_workspace_file,
};
use crate::units::u037a::types::{
    OfficeConversionRequest, OfficeFileResult, OfficeImagesRequest, OfficeImagesResult,
    OfficeKitPriority, OfficeKitRequest, OfficeKitResult, OfficeOutputTarget,
    OfficeRecalculationRequest, RenderedDocumentBytes,
};

/// Successful PDF render reported by the engine.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EngineRenderResult {
    pub missing_fonts: Vec<String>,
}

/// Successful conversion or recalculation reported by the engine.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EngineFileReport {
    pub page_count: Option<u64>,
    pub missing_fonts: Vec<String>,
}

/// One image file reported by the engine.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EngineImageFile {
    pub path: String,
    pub index: u64,
    pub byte_length: u64,
    pub width: u64,
    pub height: u64,
    pub page: Option<u32>,
    pub sheet: Option<String>,
    pub range: Option<String>,
}

/// Successful engine image render before files are bounded and copied.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EngineImagesReport {
    pub images: Vec<EngineImageFile>,
    pub page_count: u64,
    pub dpi: u32,
    pub missing_fonts: Vec<String>,
}

/// Native converter seam equivalent to the LibreOffice Kit `Converter` lifecycle.
#[async_trait]
pub trait OfficeConverter: Send + Sync {
    /// Render `input_path` as a complete PDF at `output_path`.
    async fn render(
        &self,
        input_path: &str,
        output_path: &str,
        signal: CancellationToken,
    ) -> Result<EngineRenderResult, OfficeKitError>;

    /// Convert `input_path` into the output format encoded in `output_path`.
    async fn convert(
        &self,
        input_path: &str,
        output_path: &str,
        sheet: Option<String>,
        signal: CancellationToken,
    ) -> Result<EngineFileReport, OfficeKitError>;

    /// Recalculate `input_path` into the workbook format encoded in `output_path`.
    async fn recalculate(
        &self,
        input_path: &str,
        output_path: &str,
        signal: CancellationToken,
    ) -> Result<EngineFileReport, OfficeKitError>;

    /// Render selected document locations as PNG files under `output_dir`.
    async fn render_images(
        &self,
        input_path: &str,
        output_dir: &str,
        pages: Option<Vec<u32>>,
        sheet: Option<String>,
        range: Option<String>,
        dpi: Option<u32>,
        max_pages: u64,
        max_pixels: u64,
        max_dimension: u64,
        signal: CancellationToken,
    ) -> Result<EngineImagesReport, OfficeKitError>;

    /// Release engine resources. Disposal errors are aggregated by the provider owner.
    async fn dispose(&self) -> Result<(), OfficeKitError>;
}

/// Factory for one converter instance. A production integration anchors this at the loaded Kit.
pub type OfficeConverterFactory = Arc<
    dyn Fn() -> BoxFuture<'static, Result<Arc<dyn OfficeConverter>, OfficeKitError>> + Send + Sync,
>;

struct Slot {
    busy: bool,
    converter: Option<Arc<dyn OfficeConverter>>,
}

struct EngineRunner {
    config: Config,
    factory: OfficeConverterFactory,
    slots: Mutex<Vec<Slot>>,
}

impl EngineRunner {
    fn take_slot(&self) -> usize {
        let mut slots = self.slots.lock().expect("converter slots poisoned");
        if let Some(index) = slots.iter().position(|slot| !slot.busy) {
            slots[index].busy = true;
            return index;
        }
        slots.push(Slot {
            busy: true,
            converter: None,
        });
        slots.len() - 1
    }

    fn release_slot(&self, index: usize) {
        if let Some(slot) = self
            .slots
            .lock()
            .expect("converter slots poisoned")
            .get_mut(index)
        {
            slot.busy = false;
        }
    }

    fn existing_converter(&self, index: usize) -> Option<Arc<dyn OfficeConverter>> {
        self.slots
            .lock()
            .expect("converter slots poisoned")
            .get(index)
            .and_then(|slot| slot.converter.clone())
    }

    fn install_converter(&self, index: usize, converter: Arc<dyn OfficeConverter>) {
        if let Some(slot) = self
            .slots
            .lock()
            .expect("converter slots poisoned")
            .get_mut(index)
        {
            slot.converter = Some(converter);
        }
    }

    fn clear_converter(&self, index: usize) {
        if let Some(slot) = self
            .slots
            .lock()
            .expect("converter slots poisoned")
            .get_mut(index)
        {
            slot.converter = None;
        }
    }

    async fn converter(&self, index: usize) -> Result<Arc<dyn OfficeConverter>, OfficeKitError> {
        if let Some(converter) = self.existing_converter(index) {
            return Ok(converter);
        }
        match (self.factory)().await {
            Ok(converter) => {
                self.install_converter(index, Arc::clone(&converter));
                Ok(converter)
            }
            Err(error) => {
                self.clear_converter(index);
                Err(error)
            }
        }
    }

    async fn run_operation(
        self: Arc<Self>,
        bytes: Vec<u8>,
        request: EngineRequest,
        signal: CancellationToken,
    ) -> Result<OfficeOperationOutput, OfficeKitError> {
        signal.throw_if_cancelled()?;
        let slot_index = self.take_slot();
        let mut directory: Option<PathBuf> = None;
        let result = async {
            let converter = self.converter(slot_index).await?;
            signal.throw_if_cancelled()?;
            let scratch = std::env::temp_dir().join(format!("dsh-office-kit-{}", Uuid::new_v4()));
            create_private_directory(&scratch).await.map_err(|error| {
                OfficeKitError::with_cause(
                    OfficeKitErrorCode::Failed,
                    "LibreOffice conversion failed.",
                    error,
                )
            })?;
            directory = Some(scratch.clone());
            let input_path = scratch.join(format!("source.{}", request.extension));
            write_private_file(&input_path, &bytes)
                .await
                .map_err(|error| {
                    OfficeKitError::with_cause(
                        OfficeKitErrorCode::Failed,
                        "LibreOffice conversion failed.",
                        error,
                    )
                })?;
            signal.throw_if_cancelled()?;
            let output = self
                .run_engine(
                    converter,
                    input_path.to_string_lossy().as_ref(),
                    &scratch,
                    &request.operation,
                    signal.clone(),
                )
                .await?;
            signal.throw_if_cancelled()?;
            Ok::<OfficeOperationOutput, OfficeKitError>(output)
        }
        .await;
        if let Some(scratch) = directory {
            let _ = fs::remove_dir_all(scratch).await;
        }
        self.release_slot(slot_index);
        result
    }

    async fn run_engine(
        &self,
        converter: Arc<dyn OfficeConverter>,
        input_path: &str,
        directory: &Path,
        operation: &OfficeOperation,
        signal: CancellationToken,
    ) -> Result<OfficeOperationOutput, OfficeKitError> {
        match operation {
            OfficeOperation::Pdf => {
                let output_path = directory.join("converted.pdf");
                let output = output_path.to_string_lossy().into_owned();
                let result = converter
                    .render(input_path, &output, signal.clone())
                    .await?;
                let pdf = self.read_file(&output_path, true, signal).await?;
                Ok(OfficeOperationOutput::Pdf {
                    pdf,
                    missing_fonts: result.missing_fonts,
                })
            }
            OfficeOperation::Convert { format, sheet } => {
                let output_path = directory.join(format!("output.{}", format.as_str()));
                let output = output_path.to_string_lossy().into_owned();
                let result = converter
                    .convert(input_path, &output, sheet.clone(), signal.clone())
                    .await?;
                let data = self.read_file(&output_path, false, signal).await?;
                Ok(OfficeOperationOutput::File {
                    data,
                    page_count: result.page_count,
                    missing_fonts: result.missing_fonts,
                })
            }
            OfficeOperation::Recalculate { format } => {
                let output_path = directory.join(format!("output.{}", format.as_str()));
                let output = output_path.to_string_lossy().into_owned();
                let result = converter
                    .recalculate(input_path, &output, signal.clone())
                    .await?;
                let data = self.read_file(&output_path, false, signal).await?;
                Ok(OfficeOperationOutput::File {
                    data,
                    page_count: result.page_count,
                    missing_fonts: result.missing_fonts,
                })
            }
            OfficeOperation::Images { .. } => {
                self.render_png(converter, input_path, directory, operation, signal)
                    .await
            }
        }
    }

    async fn read_file(
        &self,
        path: &Path,
        pdf: bool,
        signal: CancellationToken,
    ) -> Result<Vec<u8>, OfficeKitError> {
        if pdf {
            read_pdf(path, self.config.max_output_bytes, signal).await
        } else {
            read_output(path, self.config.max_output_bytes, signal).await
        }
    }

    async fn render_png(
        &self,
        converter: Arc<dyn OfficeConverter>,
        input_path: &str,
        directory: &Path,
        operation: &OfficeOperation,
        signal: CancellationToken,
    ) -> Result<OfficeOperationOutput, OfficeKitError> {
        let OfficeOperation::Images {
            pages,
            sheet,
            range,
            dpi,
            max_images,
            max_pixels,
            max_dimension,
            max_bytes,
        } = operation.clone()
        else {
            return Err(OfficeKitError::new(
                OfficeKitErrorCode::Failed,
                "Unexpected Office operation.",
            ));
        };
        let output_dir = directory.join("images");
        let output_dir_string = output_dir.to_string_lossy().into_owned();
        let result = converter
            .render_images(
                input_path,
                &output_dir_string,
                pages,
                sheet,
                range,
                dpi,
                max_images,
                max_pixels,
                max_dimension,
                signal.clone(),
            )
            .await?;
        let declared: u64 = result.images.iter().map(|image| image.byte_length).sum();
        if declared > max_bytes {
            return Err(OfficeKitError::new(
                OfficeKitErrorCode::OutputTooLarge,
                format!(
                    "The rendered images total {} bytes, above the {}-byte limit.",
                    declared, max_bytes
                ),
            ));
        }
        let mut images = Vec::new();
        let mut remaining = max_bytes;
        let mut ordered = result.images;
        ordered.sort_by_key(|image| image.index);
        for image in ordered {
            let image_path = normalize_path(Path::new(&image.path));
            let normalized_output_dir = normalize_path(&output_dir);
            let within = image_path
                .strip_prefix(&normalized_output_dir)
                .map_err(|_| {
                    OfficeKitError::new(
                        OfficeKitErrorCode::InvalidOutput,
                        "The converter reported an image outside its output directory.",
                    )
                })?;
            if within.as_os_str().is_empty()
                || within.is_absolute()
                || within
                    .components()
                    .any(|component| matches!(component, Component::ParentDir))
            {
                return Err(OfficeKitError::new(
                    OfficeKitErrorCode::InvalidOutput,
                    "The converter reported an image outside its output directory.",
                ));
            }
            let png = read_png(&image_path, remaining, signal.clone()).await?;
            remaining = remaining.saturating_sub(png.len() as u64);
            images.push(crate::units::u037a::types::OfficeImage {
                png,
                width: image.width,
                height: image.height,
                page: image.page,
                sheet: image.sheet,
                range: image.range,
            });
        }
        Ok(OfficeOperationOutput::Images {
            images,
            page_count: result.page_count,
            dpi: result.dpi,
            missing_fonts: result.missing_fonts,
        })
    }
}

async fn create_private_directory(path: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        let mut builder = std::fs::DirBuilder::new();
        builder.mode(0o700);
        builder.create(path)
    }
    #[cfg(not(unix))]
    fs::create_dir(path).await
}

async fn write_private_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let file = options.open(path)?;
    let mut file = fs::File::from_std(file);
    dsh_prelude::tokio::io::AsyncWriteExt::write_all(&mut file, bytes).await?;
    dsh_prelude::tokio::io::AsyncWriteExt::flush(&mut file).await
}

#[derive(Debug)]
struct RemoteRequestSet {
    count: AtomicUsize,
    sender: dsh_prelude::tokio::sync::watch::Sender<usize>,
    // Keeping one receiver alive makes zero-count delivery independent of waiter timing.
    _receiver: dsh_prelude::tokio::sync::watch::Receiver<usize>,
}

impl RemoteRequestSet {
    fn new() -> Self {
        let (sender, receiver) = dsh_prelude::tokio::sync::watch::channel(0);
        Self {
            count: AtomicUsize::new(0),
            sender,
            _receiver: receiver,
        }
    }

    fn enter(&self) {
        let count = self.count.fetch_add(1, Ordering::SeqCst) + 1;
        self.sender.send_replace(count);
    }

    fn leave(&self) {
        let count = self.count.fetch_sub(1, Ordering::SeqCst) - 1;
        self.sender.send_replace(count);
    }

    async fn wait(&self) {
        let mut receiver = self.sender.subscribe();
        while self.count.load(Ordering::SeqCst) != 0 {
            if receiver.changed().await.is_err() {
                return;
            }
        }
    }
}

/// A provider lifetime owns all converters, queued calls, temporary files, and output files.
pub struct OfficeKit {
    /// Changes whenever engine, font, or conversion configuration is replaced.
    generation: OfficeKitGeneration,
    /// Absolute Host directory holding converted and recalculated files.
    output_directory: String,
    queue: ConversionQueue,
    outputs: OutputStore,
    runner: Arc<EngineRunner>,
    file_access: Mutex<Option<OfficeFileAccess>>,
    remote_lifetime: CancellationToken,
    remote_requests: RemoteRequestSet,
}

impl OfficeKit {
    /// Construct a provider using a converter factory anchored at the loaded engine Kit.
    pub fn new(config: Config, factory: OfficeConverterFactory) -> Result<Self, String> {
        config.validate()?;
        let generation = office_kit_generation(Uuid::new_v4().to_string());
        let runner = Arc::new(EngineRunner {
            config: config.clone(),
            factory,
            slots: Mutex::new(Vec::new()),
        });
        let queue_runner = Arc::clone(&runner);
        let convert = Arc::new(move |bytes, request, signal| {
            let runner = Arc::clone(&queue_runner);
            Box::pin(async move { runner.run_operation(bytes, request, signal).await })
                as BoxFuture<'static, Result<OfficeOperationOutput, OfficeKitError>>
        });
        let queue = ConversionQueue::new(config.clone(), generation.clone(), convert);
        let outputs = OutputStore::new(
            OutputStoreOptions {
                root: config.output_directory.clone(),
                retention_ms: config.output_retention_ms,
                max_bytes: config.max_output_store_bytes,
            },
            Arc::new(|message| dsh_prelude::tracing::warn!("{message}")),
        );
        Ok(Self {
            generation,
            output_directory: config.output_directory.clone(),
            queue,
            outputs,
            runner,
            file_access: Mutex::new(None),
            remote_lifetime: CancellationToken::new(),
            remote_requests: RemoteRequestSet::new(),
        })
    }

    /// Converter generation for cache validation.
    pub fn generation(&self) -> OfficeKitGeneration {
        self.generation.clone()
    }

    /// Absolute output-store directory.
    pub fn output_directory(&self) -> &str {
        &self.output_directory
    }

    /// Remote-shaped generation read; cancellation is observed before returning.
    pub fn get_generation(
        &self,
        signal: CancellationToken,
    ) -> Result<OfficeKitGeneration, OfficeKitError> {
        signal.throw_if_cancelled()?;
        Ok(self.generation())
    }

    /// Install the workspace-file and execution-filesystem seams used by authorized rendering.
    pub fn configure_file_access(&self, access: OfficeFileAccess) {
        *self.file_access.lock().expect("file access poisoned") = Some(access);
    }

    /// Delete every output owned by a disposed Session or equivalent owner.
    pub async fn release_outputs(&self, owner: &str) {
        self.outputs.release(owner).await;
    }

    /// Read and convert one Office file using ordinary workspace filesystem authorization.
    pub async fn render(
        &self,
        workspace_file_scope: WorkspaceFileScope,
        path: String,
        priority: OfficeKitPriority,
        signal: CancellationToken,
    ) -> Result<RenderedDocumentBytes, OfficeRenderError> {
        let access = self
            .file_access
            .lock()
            .expect("file access poisoned")
            .clone();
        let Some(access) = access else {
            if signal.is_cancelled() {
                return Err(OfficeRenderError::GatewayCancelled {
                    cause: "Office conversion cancelled".to_owned(),
                });
            }
            return Err(OfficeRenderError::DocumentRenderFailed {
                reason: OfficeKitErrorCode::Unavailable,
                cause: "Office file rendering requires workspaceFiles and fs.".to_owned(),
            });
        };
        let linked = linked_cancellation(&signal, &self.remote_lifetime);
        self.remote_requests.enter();
        let result = render_workspace_file(
            access,
            workspace_file_scope,
            path,
            priority,
            linked.clone(),
            |request, token| self.convert(request, Some(token)),
        )
        .await;
        self.remote_requests.leave();
        linked.cancel();
        result
    }

    /// Convert Office bytes to PDF without modifying the source.
    pub async fn convert(
        &self,
        request: OfficeKitRequest,
        signal: Option<CancellationToken>,
    ) -> Result<OfficeKitResult, OfficeKitError> {
        let result = self
            .queue
            .read(
                QueueRequest {
                    extension: request.extension.as_str().to_owned(),
                    priority: request.priority,
                    source: request.source,
                    operation: OfficeOperation::Pdf,
                },
                signal,
            )
            .await?;
        let OfficeOperationOutput::Pdf { pdf, missing_fonts } = result.output else {
            return Err(unexpected_output());
        };
        Ok(OfficeKitResult {
            pdf,
            missing_fonts,
            cache_key: result.cache_key,
            generation: result.generation,
        })
    }

    /// Render selected pages, slides, or worksheet areas of one document as PNG images.
    pub async fn render_images(
        &self,
        request: OfficeImagesRequest,
        signal: Option<CancellationToken>,
    ) -> Result<OfficeImagesResult, OfficeKitError> {
        let result = self
            .queue
            .read(
                QueueRequest {
                    extension: request.extension.as_str().to_owned(),
                    priority: crate::units::u037a::types::OfficeKitPriority::Foreground,
                    source: request.source,
                    operation: OfficeOperation::Images {
                        pages: request.pages,
                        sheet: request.sheet,
                        range: request.range,
                        dpi: request.dpi,
                        max_images: request.max_images,
                        max_pixels: request.max_pixels,
                        max_dimension: request.max_dimension,
                        max_bytes: request.max_bytes,
                    },
                },
                signal,
            )
            .await?;
        let OfficeOperationOutput::Images {
            images,
            page_count,
            dpi,
            missing_fonts,
        } = result.output
        else {
            return Err(unexpected_output());
        };
        Ok(OfficeImagesResult {
            images,
            page_count,
            dpi,
            missing_fonts,
        })
    }

    /// Convert one document to another format and save it in the provider's output store.
    pub async fn convert_to(
        &self,
        request: OfficeConversionRequest,
        signal: Option<CancellationToken>,
    ) -> Result<OfficeFileResult, OfficeKitError> {
        let result = self
            .queue
            .read(
                QueueRequest {
                    extension: request.extension.as_str().to_owned(),
                    priority: crate::units::u037a::types::OfficeKitPriority::Foreground,
                    source: request.source,
                    operation: OfficeOperation::Convert {
                        format: request.format,
                        sheet: request.sheet,
                    },
                },
                signal.clone(),
            )
            .await?;
        self.save_file(request.output, result.output, signal).await
    }

    /// Recalculate every formula of one workbook and save it in the provider's output store.
    pub async fn recalculate(
        &self,
        request: OfficeRecalculationRequest,
        signal: Option<CancellationToken>,
    ) -> Result<OfficeFileResult, OfficeKitError> {
        let result = self
            .queue
            .read(
                QueueRequest {
                    extension: request.extension.as_str().to_owned(),
                    priority: crate::units::u037a::types::OfficeKitPriority::Foreground,
                    source: request.source,
                    operation: OfficeOperation::Recalculate {
                        format: request.format,
                    },
                },
                signal.clone(),
            )
            .await?;
        self.save_file(request.output, result.output, signal).await
    }

    async fn save_file(
        &self,
        output: OfficeOutputTarget,
        result: OfficeOperationOutput,
        signal: Option<CancellationToken>,
    ) -> Result<OfficeFileResult, OfficeKitError> {
        if let Some(signal) = signal {
            signal.throw_if_cancelled()?;
        }
        let OfficeOperationOutput::File {
            data,
            page_count,
            missing_fonts,
        } = result
        else {
            return Err(unexpected_output());
        };
        let bytes = data.len() as u64;
        let path = self
            .outputs
            .save(&output.owner, &output.name, &data)
            .await?;
        Ok(OfficeFileResult {
            path,
            bytes,
            page_count,
            missing_fonts,
        })
    }

    /// Cancel queued work, delete retained outputs, and dispose every converter created in this lifetime.
    pub async fn dispose(&self) -> Result<(), OfficeKitError> {
        self.remote_lifetime.cancel();
        self.queue.dispose().await;
        self.outputs.dispose().await;
        self.remote_requests.wait().await;
        let converters: Vec<Arc<dyn OfficeConverter>> = self
            .runner
            .slots
            .lock()
            .expect("converter slots poisoned")
            .iter_mut()
            .filter_map(|slot| slot.converter.take())
            .collect();
        let mut failures = Vec::new();
        for converter in converters {
            if let Err(error) = converter.dispose().await {
                failures.push(error.to_string());
            }
        }
        if failures.is_empty() {
            Ok(())
        } else {
            Err(OfficeKitError::with_cause(
                OfficeKitErrorCode::Failed,
                "LibreOffice converter disposal failed.",
                failures.join("; "),
            ))
        }
    }
}

fn normalize_path(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    let mut depth = 0usize;
    let mut anchored = false;
    for component in path.components() {
        match component {
            Component::Prefix(prefix) => {
                normalized.push(prefix.as_os_str());
                anchored = true;
            }
            Component::RootDir => {
                normalized.push(component.as_os_str());
                anchored = true;
            }
            Component::CurDir => {}
            Component::ParentDir => {
                if depth > 0 {
                    normalized.pop();
                    depth -= 1;
                } else if !anchored {
                    normalized.push(component.as_os_str());
                }
            }
            Component::Normal(part) => {
                normalized.push(part);
                depth += 1;
            }
        }
    }
    normalized
}

fn linked_cancellation(
    caller: &CancellationToken,
    lifetime: &CancellationToken,
) -> CancellationToken {
    let linked = CancellationToken::new();
    if caller.is_cancelled() || lifetime.is_cancelled() {
        linked.cancel();
        return linked;
    }
    let caller = caller.clone();
    let lifetime = lifetime.clone();
    let done = linked.clone();
    let watcher = linked.clone();
    dsh_prelude::tokio::spawn(async move {
        dsh_prelude::tokio::select! {
            _ = caller.cancelled() => {}
            _ = lifetime.cancelled() => {}
            _ = done.cancelled() => {}
        }
        watcher.cancel();
    });
    linked
}

fn unexpected_output() -> OfficeKitError {
    OfficeKitError::new(
        OfficeKitErrorCode::Failed,
        "The converter produced an output of the wrong kind.",
    )
}
