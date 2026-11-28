//! Original-byte transfer, platform save selection, and pasteable image encoding.

use std::io::Cursor;
use std::rc::Rc;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use dsh_prelude::futures::future::LocalBoxFuture;
use url::Url;

use crate::units::u166a::naming::export_name;
use crate::units::u166a::types::{
    Cancellation, ClipboardImageSink, DesktopFileActions, DownloadSink, FileActionError,
    FileActionSource, FileSaveResult, NativeSaveContent, NativeSaveRequest, SaveMode, SourceBytes,
    SourceTransport, normalize_blob_type,
};

fn media_type_without_parameters(value: &str) -> String {
    normalize_blob_type(value.split(';').next().unwrap_or("").trim())
}

pub fn decode_data_url(url: &str) -> Result<SourceBytes, FileActionError> {
    let body = url
        .strip_prefix("data:")
        .ok_or(FileActionError::UnsupportedSource)?;
    let (metadata, data) = body
        .split_once(',')
        .ok_or(FileActionError::UnsupportedSource)?;
    let base64_encoded = metadata
        .split(';')
        .any(|part| part.eq_ignore_ascii_case("base64"));
    let media_type = media_type_without_parameters(
        metadata
            .split(';')
            .next()
            .filter(|value| !value.is_empty())
            .unwrap_or("text/plain"),
    );
    let mut bytes = Vec::with_capacity(data.len());
    let encoded = data.as_bytes();
    let mut index = 0;
    while index < encoded.len() {
        if encoded[index] == b'%' {
            if index + 2 >= encoded.len() {
                return Err(FileActionError::OriginalUnavailable);
            }
            let hex = std::str::from_utf8(&encoded[index + 1..index + 3])
                .map_err(|_| FileActionError::OriginalUnavailable)?;
            let byte =
                u8::from_str_radix(hex, 16).map_err(|_| FileActionError::OriginalUnavailable)?;
            bytes.push(byte);
            index += 3;
        } else {
            bytes.push(encoded[index]);
            index += 1;
        }
    }
    let bytes = if base64_encoded {
        let bytes = bytes
            .into_iter()
            .filter(|byte| !byte.is_ascii_whitespace())
            .collect::<Vec<_>>();
        BASE64
            .decode(bytes)
            .map_err(|_| FileActionError::OriginalUnavailable)?
    } else {
        bytes
    };
    Ok(SourceBytes::new(bytes, media_type))
}

/// Public HTTP transport with the oracle's no-referrer and successful-status behavior.
///
/// Workspace `dsh-app:` resources and browser `blob:` object URLs are intentionally
/// left to the composition transport because only those owners can authorize them.
pub struct ReqwestSourceTransport {
    client: reqwest::Client,
}

impl Default for ReqwestSourceTransport {
    fn default() -> Self {
        Self {
            client: reqwest::Client::builder()
                .referer(false)
                .build()
                .expect("reqwest client builder defaults are valid"),
        }
    }
}

impl SourceTransport for ReqwestSourceTransport {
    fn fetch<'a>(
        &'a self,
        url: &'a str,
        cancellation: Cancellation,
    ) -> LocalBoxFuture<'a, Result<SourceBytes, FileActionError>> {
        Box::pin(async move {
            if cancellation.is_cancelled() {
                return Err(FileActionError::Cancelled);
            }
            let send = self.client.get(url).send();
            let response = dsh_prelude::tokio::select! {
                response = send => response.map_err(|error| FileActionError::message(error.to_string()))?,
                () = cancellation.cancelled() => return Err(FileActionError::Cancelled),
            };
            if !response.status().is_success() {
                return Err(FileActionError::OriginalUnavailable);
            }
            let media_type = response
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|value| value.to_str().ok())
                .map_or_else(String::new, media_type_without_parameters);
            let read = response.bytes();
            let bytes = dsh_prelude::tokio::select! {
                bytes = read => bytes.map_err(|error| FileActionError::message(error.to_string()))?,
                () = cancellation.cancelled() => return Err(FileActionError::Cancelled),
            };
            Ok(SourceBytes::new(bytes.to_vec(), media_type))
        })
    }
}

fn origin_key(url: &Url) -> Option<(String, String, Option<u16>)> {
    matches!(url.scheme(), "http" | "https").then(|| {
        (
            url.scheme().to_owned(),
            url.host_str().unwrap_or("").to_ascii_lowercase(),
            url.port(),
        )
    })
}

/// UI-independent Client file-action contract.
///
/// `copy_image` takes GPUI's clipboard context explicitly because native Rust has
/// no browser-global clipboard object. The operation ordering and failure behavior
/// remain the oracle contract.
pub trait FileActions {
    fn can_save_as(&self) -> bool;
    fn save<'a>(
        &'a self,
        source: &'a FileActionSource,
        mode: SaveMode,
    ) -> LocalBoxFuture<'a, Result<FileSaveResult, FileActionError>>;
    fn copy_image<'a>(
        &'a self,
        source: &'a FileActionSource,
        clipboard: &'a mut dyn ClipboardImageSink,
    ) -> LocalBoxFuture<'a, Result<(), FileActionError>>;
}

/// Browser/DOM oracle file-action owner. Download requests never imply a saved path.
pub struct BrowserFileActions {
    transport: Rc<dyn SourceTransport>,
    downloads: Rc<dyn DownloadSink>,
    desktop: Option<Rc<dyn DesktopFileActions>>,
    local_origin: Option<(String, String, Option<u16>)>,
    lifetime: Cancellation,
}

impl Clone for BrowserFileActions {
    fn clone(&self) -> Self {
        Self {
            transport: self.transport.clone(),
            downloads: self.downloads.clone(),
            desktop: self.desktop.clone(),
            local_origin: self.local_origin.clone(),
            lifetime: self.lifetime.clone(),
        }
    }
}

impl BrowserFileActions {
    /// Select platform capabilities once for a plugin activation. `local_origin`
    /// is the application origin used for the cross-origin credentialess bridge.
    pub fn new(
        transport: Rc<dyn SourceTransport>,
        downloads: Rc<dyn DownloadSink>,
        local_origin: Url,
        desktop: Option<Rc<dyn DesktopFileActions>>,
    ) -> Self {
        Self {
            transport,
            downloads,
            desktop,
            local_origin: origin_key(&local_origin),
            lifetime: Cancellation::default(),
        }
    }

    /// Whether the desktop adapter can offer an explicit save picker.
    pub fn can_save_as(&self) -> bool {
        self.desktop.is_some()
    }

    /// Cancellation token backing the oracle's plugin-lifetime abort signal.
    pub fn cancellation(&self) -> Cancellation {
        self.lifetime.clone()
    }

    fn assert_open(&self) -> Result<(), FileActionError> {
        if self.lifetime.is_cancelled() {
            Err(FileActionError::Disposed)
        } else {
            Ok(())
        }
    }

    async fn read(&self, source: &FileActionSource) -> Result<SourceBytes, FileActionError> {
        self.assert_open()?;
        if let Some(read) = &source.read {
            return read(self.lifetime.clone()).await;
        }
        let url = Url::parse(&source.url).map_err(|_| FileActionError::UnsupportedSource)?;
        if !matches!(url.scheme(), "http" | "https" | "blob" | "data" | "dsh-app") {
            return Err(FileActionError::UnsupportedSource);
        }
        if url.scheme() == "data" {
            return decode_data_url(&source.url);
        }
        if let Some(desktop) = &self.desktop
            && matches!(url.scheme(), "http" | "https")
            && origin_key(&url).is_some()
            && origin_key(&url) != self.local_origin
        {
            let mut content = desktop.read_clipboard_image(url.to_string()).await?;
            self.assert_open()?;
            if content.media_type.is_empty() {
                content.media_type = source
                    .media_type
                    .as_deref()
                    .map_or_else(String::new, normalize_blob_type);
            }
            return Ok(content);
        }
        self.transport
            .fetch(&source.url, self.lifetime.clone())
            .await
    }

    /// Save original bytes to the selected destination.
    pub async fn save(
        &self,
        source: &FileActionSource,
        mode: SaveMode,
    ) -> Result<FileSaveResult, FileActionError> {
        self.assert_open()?;
        if let Some(desktop) = &self.desktop {
            let blob = match &source.read {
                Some(read) => Some(read(self.lifetime.clone()).await?),
                None => None,
            };
            self.assert_open()?;
            let media_type = blob
                .as_ref()
                .map(|blob| blob.media_type.as_str())
                .filter(|media_type| !media_type.is_empty())
                .map(str::to_owned)
                .or_else(|| {
                    source
                        .media_type
                        .as_deref()
                        .filter(|media_type| !media_type.is_empty())
                        .map(str::to_owned)
                });
            let content = blob.map_or_else(
                || NativeSaveContent::Url(source.url.clone()),
                NativeSaveContent::Bytes,
            );
            let result = desktop
                .save(NativeSaveRequest {
                    content,
                    name: source.name.clone(),
                    media_type,
                    mode,
                })
                .await?;
            self.assert_open()?;
            return Ok(result);
        }

        if mode == SaveMode::SaveAs {
            return Err(FileActionError::SaveAsRequiresDesktop);
        }
        let suggested = source.name.clone().or_else(|| {
            Url::parse(&source.url)
                .ok()
                .map(|url| url.path().split('/').next_back().unwrap_or("").to_owned())
        });
        let blob = self.read(source).await?;
        self.assert_open()?;
        let media_type = if blob.media_type.is_empty() {
            source.media_type.as_deref().unwrap_or("")
        } else {
            blob.media_type.as_str()
        };
        let name = export_name(suggested.as_deref(), media_type);
        self.downloads.request_download(name, blob).await?;
        Ok(FileSaveResult::Requested)
    }

    /// Read and decode the original, returning pasteable PNG bytes.
    pub async fn pasteable_png(
        &self,
        source: &FileActionSource,
    ) -> Result<SourceBytes, FileActionError> {
        self.assert_open()?;
        let blob = self.read(source).await?;
        self.assert_open()?;
        if blob.media_type == "image/png" {
            return Ok(blob);
        }
        convert_image_to_png(blob).await
    }

    /// Copy a decoded, pasteable PNG image through the platform clipboard adapter.
    ///
    /// Unlike the Web oracle, no user-activation-preserving promise can be put
    /// into a browser `ClipboardItem`; native clipboard writes are synchronous, so
    /// conversion completes first and the original image is written here.
    pub async fn copy_image(
        &self,
        source: &FileActionSource,
        clipboard: &mut dyn ClipboardImageSink,
    ) -> Result<(), FileActionError> {
        let png = self.pasteable_png(source).await?;
        self.assert_open()?;
        clipboard.write_png(png)
    }

    /// Cancel reads when the plugin unloads. In-flight native save calls mirror
    /// the oracle: they may settle in the shell, but their result is discarded.
    pub fn dispose(&self) {
        self.lifetime.cancel();
    }
}

impl FileActions for BrowserFileActions {
    fn can_save_as(&self) -> bool {
        BrowserFileActions::can_save_as(self)
    }

    fn save<'a>(
        &'a self,
        source: &'a FileActionSource,
        mode: SaveMode,
    ) -> LocalBoxFuture<'a, Result<FileSaveResult, FileActionError>> {
        Box::pin(BrowserFileActions::save(self, source, mode))
    }

    fn copy_image<'a>(
        &'a self,
        source: &'a FileActionSource,
        clipboard: &'a mut dyn ClipboardImageSink,
    ) -> LocalBoxFuture<'a, Result<(), FileActionError>> {
        Box::pin(BrowserFileActions::copy_image(self, source, clipboard))
    }
}

/// Decode a browser-supported raster image and re-encode it as pasteable PNG.
pub async fn convert_image_to_png(blob: SourceBytes) -> Result<SourceBytes, FileActionError> {
    let bytes = blob.bytes.clone();
    let blob_media_type = blob.media_type.clone();
    let (sender, receiver) = dsh_prelude::futures::channel::oneshot::channel();
    std::thread::Builder::new()
        .name("file-actions-image-convert".to_owned())
        .spawn(move || {
            let result = (|| {
                if blob_media_type == "image/svg+xml" {
                    let mut options = usvg::Options::default();
                    options.fontdb_mut().load_system_fonts();
                    let tree = usvg::Tree::from_data(&bytes, &options)
                        .map_err(|error| FileActionError::message(error.to_string()))?;
                    let size = tree.size().to_int_size();
                    let mut pixmap = tiny_skia::Pixmap::new(size.width(), size.height())
                        .ok_or(FileActionError::ImageConversionFailed)?;
                    resvg::render(&tree, tiny_skia::Transform::default(), &mut pixmap.as_mut());
                    return pixmap
                        .encode_png()
                        .map_err(|_| FileActionError::ImageConversionFailed);
                }
                let image = image::load_from_memory(&bytes)
                    .map_err(|error| FileActionError::message(error.to_string()))?;
                let mut output = Vec::new();
                image
                    .write_to(&mut Cursor::new(&mut output), image::ImageFormat::Png)
                    .map_err(|_| FileActionError::ImageConversionFailed)?;
                Ok::<Vec<u8>, FileActionError>(output)
            })();
            let _ = sender.send(result);
        })
        .map_err(|_| FileActionError::ImageConversionUnavailable)?;
    let converted = receiver
        .await
        .map_err(|_| FileActionError::ImageConversionUnavailable)??;
    Ok(SourceBytes::new(converted, "image/png"))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    #[test]
    fn decodes_data_urls() {
        let text = decode_data_url("data:,hello%20world").unwrap();
        assert_eq!(text.bytes.as_ref(), b"hello world");
        assert_eq!(text.media_type, "text/plain");
        let png = decode_data_url("data:image/png;base64,aGVsbG8=").unwrap();
        assert_eq!(png.bytes.as_ref(), b"hello");
        assert_eq!(png.media_type, "image/png");
    }

    #[derive(Default)]
    struct Harness {
        saves: std::cell::RefCell<Vec<NativeSaveRequest>>,
        downloads: std::cell::RefCell<Vec<(String, SourceBytes)>>,
        clipboard_reads: std::cell::RefCell<Vec<String>>,
    }

    impl DesktopFileActions for Harness {
        fn save(
            &self,
            request: NativeSaveRequest,
        ) -> LocalBoxFuture<'static, Result<FileSaveResult, FileActionError>> {
            self.saves.borrow_mut().push(request);
            Box::pin(async {
                Ok(FileSaveResult::Saved {
                    path: "/downloads/original.png".to_owned(),
                })
            })
        }

        fn read_clipboard_image(
            &self,
            url: String,
        ) -> LocalBoxFuture<'static, Result<SourceBytes, FileActionError>> {
            self.clipboard_reads.borrow_mut().push(url);
            Box::pin(async {
                Ok(SourceBytes {
                    bytes: Arc::from(vec![1, 2, 3]),
                    media_type: String::new(),
                })
            })
        }
    }

    impl DownloadSink for Harness {
        fn request_download(
            &self,
            name: String,
            content: SourceBytes,
        ) -> LocalBoxFuture<'static, Result<(), FileActionError>> {
            self.downloads.borrow_mut().push((name, content));
            Box::pin(async { Ok(()) })
        }
    }

    struct NeverTransport;

    impl SourceTransport for NeverTransport {
        fn fetch<'a>(
            &'a self,
            _url: &'a str,
            _cancellation: Cancellation,
        ) -> LocalBoxFuture<'a, Result<SourceBytes, FileActionError>> {
            Box::pin(async { Err(FileActionError::OriginalUnavailable) })
        }
    }

    fn reader(
        bytes: &'static [u8],
        media_type: &'static str,
    ) -> crate::units::u166a::types::SourceReader {
        Arc::new(move |_| Box::pin(async move { Ok(SourceBytes::new(bytes.to_vec(), media_type)) }))
    }

    fn actions(harness: &Rc<Harness>, desktop: bool) -> BrowserFileActions {
        BrowserFileActions::new(
            Rc::new(NeverTransport),
            harness.clone(),
            Url::parse("https://app.example/").unwrap(),
            desktop.then(|| harness.clone() as Rc<dyn DesktopFileActions>),
        )
    }

    #[tokio::test(flavor = "current_thread")]
    async fn desktop_save_passes_url_only_sources_without_reading() {
        let harness = Rc::new(Harness::default());
        let actions = actions(&harness, true);
        let source = FileActionSource {
            url: "https://images.example/chart".to_owned(),
            read: None,
            name: Some("chart.png".to_owned()),
            media_type: Some("image/png".to_owned()),
        };
        let result = actions.save(&source, SaveMode::Download).await.unwrap();
        assert_eq!(
            result,
            FileSaveResult::Saved {
                path: "/downloads/original.png".to_owned()
            }
        );
        assert_eq!(
            harness.saves.borrow()[0],
            NativeSaveRequest {
                content: NativeSaveContent::Url(source.url.clone()),
                name: source.name.clone(),
                media_type: source.media_type.clone(),
                mode: SaveMode::Download,
            }
        );
        assert!(harness.clipboard_reads.borrow().is_empty());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn desktop_save_uses_authorized_bytes_and_their_type() {
        let harness = Rc::new(Harness::default());
        let actions = actions(&harness, true);
        let source = FileActionSource {
            url: "file-identity".to_owned(),
            read: Some(reader(&[0, 255], "image/gif")),
            name: Some("report.bin".to_owned()),
            media_type: None,
        };
        actions.save(&source, SaveMode::SaveAs).await.unwrap();
        let request = &harness.saves.borrow()[0];
        assert_eq!(request.media_type.as_deref(), Some("image/gif"));
        assert!(matches!(
            &request.content,
            NativeSaveContent::Bytes(bytes) if bytes.bytes.as_ref() == [0, 255]
        ));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn web_save_as_rejects_before_reading() {
        let harness = Rc::new(Harness::default());
        let actions = actions(&harness, false);
        assert!(!actions.can_save_as());
        let source = FileActionSource {
            url: "identity".to_owned(),
            read: Some(reader(&[], "")),
            name: Some("a.gif".to_owned()),
            media_type: None,
        };
        let error = actions.save(&source, SaveMode::SaveAs).await.unwrap_err();
        assert!(matches!(error, FileActionError::SaveAsRequiresDesktop));
        assert!(harness.downloads.borrow().is_empty());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn web_download_exports_original_bytes_without_a_saved_path() {
        let harness = Rc::new(Harness::default());
        let actions = actions(&harness, false);
        let source = FileActionSource {
            url: "authorized-resource".to_owned(),
            read: Some(reader(b"original", "image/gif")),
            name: None,
            media_type: Some("application/pdf".to_owned()),
        };
        let result = actions.save(&source, SaveMode::Download).await.unwrap();
        assert_eq!(result, FileSaveResult::Requested);
        let download = &harness.downloads.borrow()[0];
        assert_eq!(download.0, "image.gif");
        assert_eq!(download.1.bytes.as_ref(), b"original");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn cross_origin_clipboard_read_uses_desktop_and_suggested_type() {
        let harness = Rc::new(Harness::default());
        let actions = actions(&harness, true);
        let source = FileActionSource {
            url: "https://example.com/untyped-image".to_owned(),
            read: None,
            name: None,
            media_type: Some("image/png".to_owned()),
        };
        let png = actions.pasteable_png(&source).await.unwrap();
        assert_eq!(png.media_type, "image/png");
        assert_eq!(
            harness.clipboard_reads.borrow()[0],
            "https://example.com/untyped-image"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn unsupported_scheme_is_rejected() {
        let harness = Rc::new(Harness::default());
        let actions = actions(&harness, true);
        let source = FileActionSource {
            url: "file:///private/image.png".to_owned(),
            read: None,
            name: None,
            media_type: None,
        };
        let error = actions.pasteable_png(&source).await.unwrap_err();
        assert!(matches!(error, FileActionError::UnsupportedSource));
    }
}
