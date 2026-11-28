//! Behavioral tests for the native provider orchestration.

use std::sync::{Arc, Mutex};

use dsh_prelude::async_trait;
use dsh_prelude::futures::future::BoxFuture;

use crate::units::u037a::cancel::CancellationToken;
use crate::units::u037a::config::Config;
use crate::units::u037a::errors::OfficeKitError;
use crate::units::u037a::identity::office_source_key;
use crate::units::u037a::provider::{
    EngineFileReport, EngineImageFile, EngineImagesReport, EngineRenderResult, OfficeConverter,
    OfficeConverterFactory, OfficeKit,
};
use crate::units::u037a::types::{
    OfficeConversionFormat, OfficeConversionRequest, OfficeDocumentExtension,
    OfficeImageInputExtension, OfficeImagesRequest, OfficeKitPriority, OfficeKitRequest,
    OfficeKitSource, OfficeOutputTarget, OfficeSourceRead,
};

const PNG: [u8; 10] = [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 1, 2];
const PDF: &[u8] = b"%PDF-1.7\nconverted\n%%EOF\n";
const XLSX: [u8; 5] = [80, 75, 3, 4, 9];

struct FakeConverter {
    image_requests: Mutex<Vec<(u64, u64, u64)>>,
}

impl FakeConverter {
    fn new() -> Self {
        Self {
            image_requests: Mutex::new(Vec::new()),
        }
    }
}

#[async_trait]
impl OfficeConverter for FakeConverter {
    async fn render(
        &self,
        _input_path: &str,
        output_path: &str,
        _signal: CancellationToken,
    ) -> Result<EngineRenderResult, OfficeKitError> {
        std::fs::write(output_path, PDF).unwrap();
        Ok(EngineRenderResult {
            missing_fonts: vec!["Missing Serif".to_owned()],
        })
    }

    async fn convert(
        &self,
        _input_path: &str,
        output_path: &str,
        _sheet: Option<String>,
        _signal: CancellationToken,
    ) -> Result<EngineFileReport, OfficeKitError> {
        std::fs::write(output_path, XLSX).unwrap();
        Ok(EngineFileReport {
            page_count: None,
            missing_fonts: vec![],
        })
    }

    async fn recalculate(
        &self,
        _input_path: &str,
        output_path: &str,
        _signal: CancellationToken,
    ) -> Result<EngineFileReport, OfficeKitError> {
        std::fs::write(output_path, XLSX).unwrap();
        Ok(EngineFileReport {
            page_count: Some(2),
            missing_fonts: vec!["Calc Font".to_owned()],
        })
    }

    async fn render_images(
        &self,
        _input_path: &str,
        output_dir: &str,
        _pages: Option<Vec<u32>>,
        _sheet: Option<String>,
        _range: Option<String>,
        dpi: Option<u32>,
        max_pages: u64,
        max_pixels: u64,
        max_dimension: u64,
        _signal: CancellationToken,
    ) -> Result<EngineImagesReport, OfficeKitError> {
        self.image_requests
            .lock()
            .unwrap()
            .push((max_pages, max_pixels, max_dimension));
        std::fs::create_dir_all(output_dir).unwrap();
        let mut images = Vec::new();
        for index in [1, 0] {
            let path = format!("{output_dir}/image-{index}.png");
            std::fs::write(&path, PNG).unwrap();
            images.push(EngineImageFile {
                path,
                index,
                byte_length: PNG.len() as u64,
                width: 10 + index,
                height: 20,
                page: (index == 1).then_some(3),
                sheet: (index == 0).then(|| "Data".to_owned()),
                range: (index == 0).then(|| "A1:B2".to_owned()),
            });
        }
        Ok(EngineImagesReport {
            images,
            page_count: 3,
            dpi: dpi.unwrap_or(144),
            missing_fonts: vec!["Missing Sans".to_owned()],
        })
    }

    async fn dispose(&self) -> Result<(), OfficeKitError> {
        Ok(())
    }
}

fn source(bytes: &'static [u8]) -> OfficeKitSource {
    OfficeKitSource::new(
        office_source_key("source"),
        "v1",
        Some(bytes.len() as u64),
        Arc::new(move |_signal, _max| {
            Box::pin(async move {
                Ok(OfficeSourceRead {
                    bytes: bytes.to_vec(),
                    version: "v1".to_owned(),
                })
            }) as BoxFuture<'static, Result<OfficeSourceRead, OfficeKitError>>
        }),
    )
}

fn factory(converter: Arc<FakeConverter>) -> OfficeConverterFactory {
    Arc::new(move || {
        let converter = converter.clone();
        Box::pin(async move { Ok(converter as Arc<dyn OfficeConverter>) })
            as BoxFuture<'static, Result<Arc<dyn OfficeConverter>, OfficeKitError>>
    })
}

fn block_on<F: std::future::Future>(future: F) -> F::Output {
    dsh_prelude::tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(future)
}

fn test_config() -> Config {
    let mut config = Config::default();
    config.output_directory = std::env::temp_dir()
        .join(format!(
            "office-kit-provider-test-{}",
            dsh_prelude::uuid::Uuid::new_v4()
        ))
        .to_string_lossy()
        .into_owned();
    config
}

#[test]
fn provider_converts_pdf_and_reuses_converter_cache() {
    block_on(async {
        let converter = Arc::new(FakeConverter::new());
        let provider = OfficeKit::new(test_config(), factory(converter)).unwrap();
        let request = || OfficeKitRequest {
            extension: crate::units::u037a::types::OfficeExtension::Docx,
            priority: OfficeKitPriority::Foreground,
            source: source(b"input"),
        };
        let first = provider.convert(request(), None).await.unwrap();
        let mut second = provider.convert(request(), None).await.unwrap();
        assert_eq!(first.pdf, PDF);
        assert_eq!(first.missing_fonts, vec!["Missing Serif"]);
        assert_eq!(second.cache_key, first.cache_key);
        second.pdf[0] = b'X';
        let third = provider.convert(request(), None).await.unwrap();
        assert_eq!(third.pdf, PDF);
        provider.dispose().await.unwrap();
    });
}

#[test]
fn provider_renders_images_in_document_order_and_bounds_files() {
    block_on(async {
        let converter = Arc::new(FakeConverter::new());
        let provider = OfficeKit::new(test_config(), factory(Arc::clone(&converter))).unwrap();
        let result = provider
            .render_images(
                OfficeImagesRequest {
                    extension: OfficeImageInputExtension::Pptx,
                    source: source(b"input"),
                    pages: Some(vec![3, 1]),
                    sheet: None,
                    range: None,
                    dpi: Some(96),
                    max_images: 4,
                    max_pixels: 1_000_000,
                    max_dimension: 4096,
                    max_bytes: 1024,
                },
                None,
            )
            .await
            .unwrap();
        assert_eq!(result.images.len(), 2);
        assert_eq!(result.images[0].sheet.as_deref(), Some("Data"));
        assert_eq!(result.images[1].page, Some(3));
        assert_eq!(result.dpi, 96);
        assert_eq!(
            converter.image_requests.lock().unwrap().as_slice(),
            &[(4, 1_000_000, 4096)]
        );
        provider.dispose().await.unwrap();
    });
}

#[test]
fn provider_saves_independent_cached_file_outputs() {
    block_on(async {
        let converter = Arc::new(FakeConverter::new());
        let provider = OfficeKit::new(test_config(), factory(converter)).unwrap();
        let request = || OfficeConversionRequest {
            extension: OfficeDocumentExtension::Xlsx,
            format: OfficeConversionFormat::Csv,
            sheet: Some("Data".to_owned()),
            source: source(b"input"),
            output: OfficeOutputTarget {
                owner: "session".to_owned(),
                name: "book.csv".to_owned(),
            },
        };
        let first = provider.convert_to(request(), None).await.unwrap();
        let second = provider.convert_to(request(), None).await.unwrap();
        assert_ne!(first.path, second.path);
        assert_eq!(std::fs::read(&first.path).unwrap(), XLSX);
        assert_eq!(std::fs::read(&second.path).unwrap(), XLSX);
        provider.release_outputs("session").await;
        assert!(std::fs::metadata(&first.path).is_err());
        assert!(std::fs::metadata(&second.path).is_err());
        provider.dispose().await.unwrap();
    });
}
