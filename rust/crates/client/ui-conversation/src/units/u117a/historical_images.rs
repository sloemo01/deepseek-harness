//! Session-scoped durable image cache shared by conversation targets.
//!
//! The browser implementation used object URLs because it rendered through a
//! DOM. Native GPUI owns bytes directly; this facade preserves the externally
//! visible lifecycle (deduplicated reads, seeded previews, canonical durable
//! bytes, scoped invalidation) and publishes canonical images as data URLs.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use dsh_prelude::async_trait;
use dsh_prelude::tokio::{self, sync::watch};

/// Durable reference to one stored image attachment.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ImageAttachmentRef {
    pub attachment_id: String,
    pub media_type: String,
}

/// Attachment bytes read by the session object layer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AttachmentBytes {
    pub media_type: String,
    pub data: Vec<u8>,
}

/// Read failure surfaced by the owning session binding.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{code}: {message}")]
pub struct AttachmentReadFailure {
    pub code: String,
    pub message: String,
}

/// Narrow object-layer seam required by the historical image cache.
#[async_trait]
pub trait HistoricalAttachmentReader: Send + Sync {
    async fn read_image(
        &self,
        session_id: &str,
        attachment: &ImageAttachmentRef,
    ) -> Result<AttachmentBytes, AttachmentReadFailure>;
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum HistoricalImageError {
    #[error("ui-conversation image cache is disposed")]
    Disposed,
    #[error("ui-conversation: unknown session \"{0}\"")]
    UnknownSession(String),
    #[error("ui-conversation image scope was released before loading completed")]
    ScopeReleased,
    #[error("ui-conversation image attachment is already cached")]
    AlreadyCached,
    #[error("{0}")]
    Read(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum LoadState {
    Pending,
    Ready(String),
    Failed(String),
}

struct ImageEntry {
    generation: u64,
    current: Option<String>,
    receiver: watch::Receiver<LoadState>,
}

type CacheKey = (String, String);

struct CacheInner {
    entries: HashMap<CacheKey, ImageEntry>,
    disposed: bool,
    next_generation: u64,
}

/// Resolve durable conversation images and release them with session scope.
pub struct HistoricalImageCache<R> {
    reader: Arc<R>,
    inner: Arc<Mutex<CacheInner>>,
}

impl<R> Clone for HistoricalImageCache<R> {
    fn clone(&self) -> Self {
        Self {
            reader: Arc::clone(&self.reader),
            inner: Arc::clone(&self.inner),
        }
    }
}

impl<R> HistoricalImageCache<R>
where
    R: HistoricalAttachmentReader + 'static,
{
    pub fn new(reader: Arc<R>) -> Self {
        Self {
            reader,
            inner: Arc::new(Mutex::new(CacheInner {
                entries: HashMap::new(),
                disposed: false,
                next_generation: 0,
            })),
        }
    }

    /// Resolve and cache one stored image URL, deduplicating in-flight reads.
    pub async fn resolve(
        &self,
        session_id: &str,
        attachment: &ImageAttachmentRef,
    ) -> Result<String, HistoricalImageError> {
        let receiver = self.begin(session_id, attachment, None)?;
        wait_for_load(receiver).await
    }

    /// Return an already-displayable preview or canonical URL without starting a read.
    pub fn peek(&self, session_id: &str, attachment: &ImageAttachmentRef) -> Option<String> {
        self.inner
            .lock()
            .expect("historical image cache lock")
            .entries
            .get(&(session_id.to_owned(), attachment.attachment_id.clone()))
            .and_then(|entry| entry.current.clone())
    }

    /// Adopt a submission preview while fetching durable admitted bytes.
    /// Returns false when the attachment already has a cache entry or the cache is disposed.
    pub fn seed(
        &self,
        session_id: &str,
        attachment: &ImageAttachmentRef,
        preview_url: &str,
    ) -> Result<bool, HistoricalImageError> {
        self.begin(session_id, attachment, Some(preview_url.to_owned()))
            .map(|_| true)
            .or_else(|error| match error {
                HistoricalImageError::AlreadyCached => Ok(false),
                error => Err(error),
            })
    }

    /// Release every image owned by one session binding. In-flight completions
    /// are generation-checked and cannot repopulate the released scope.
    pub fn release_session(&self, session_id: &str) {
        let mut inner = self.inner.lock().expect("historical image cache lock");
        inner.entries.retain(|(owner, _), _| owner != session_id);
    }

    /// Dispose the whole cache. Already returned data URLs remain plain values;
    /// no further reads are accepted and pending readers complete as released.
    pub fn dispose(&self) {
        let mut inner = self.inner.lock().expect("historical image cache lock");
        inner.disposed = true;
        inner.entries.clear();
    }

    fn begin(
        &self,
        session_id: &str,
        attachment: &ImageAttachmentRef,
        seeded: Option<String>,
    ) -> Result<watch::Receiver<LoadState>, HistoricalImageError> {
        let key = (session_id.to_owned(), attachment.attachment_id.clone());
        let mut inner = self.inner.lock().expect("historical image cache lock");
        if inner.disposed {
            return Err(HistoricalImageError::Disposed);
        }
        if let Some(entry) = inner.entries.get(&key) {
            if seeded.is_some() {
                return Err(HistoricalImageError::AlreadyCached);
            }
            return Ok(entry.receiver.clone());
        }
        inner.next_generation += 1;
        let generation = inner.next_generation;
        let (sender, receiver) = watch::channel(LoadState::Pending);
        inner.entries.insert(
            key.clone(),
            ImageEntry {
                generation,
                current: seeded.clone(),
                receiver: receiver.clone(),
            },
        );

        let reader = Arc::clone(&self.reader);
        let inner_handle = Arc::clone(&self.inner);
        let session = session_id.to_owned();
        let attachment_copy = attachment.clone();
        tokio::spawn(async move {
            let result = reader.read_image(&session, &attachment_copy).await;
            let mut inner = inner_handle.lock().expect("historical image cache lock");
            let live = inner
                .entries
                .get(&key)
                .is_some_and(|entry| entry.generation == generation);
            if !live || inner.disposed {
                let _ = sender.send(LoadState::Failed(
                    HistoricalImageError::ScopeReleased.to_string(),
                ));
                return;
            }
            match result {
                Ok(bytes) => {
                    let url = format!(
                        "data:{};base64,{}",
                        bytes.media_type,
                        base64_encode(&bytes.data)
                    );
                    if let Some(entry) = inner.entries.get_mut(&key) {
                        entry.current = Some(url.clone());
                    }
                    let _ = sender.send(LoadState::Ready(url));
                }
                Err(error) => {
                    let failure = format!("{}: {}", error.code, error.message);
                    let remove_entry = inner.entries.get(&key).is_some_and(|entry| {
                        entry.current.is_none()
                            || seeded
                                .as_deref()
                                .is_some_and(|seed| entry.current.as_deref() == Some(seed))
                    });
                    if remove_entry {
                        inner.entries.remove(&key);
                    }
                    let _ = sender.send(LoadState::Failed(failure));
                }
            }
        });
        Ok(receiver)
    }
}

async fn wait_for_load(
    mut receiver: watch::Receiver<LoadState>,
) -> Result<String, HistoricalImageError> {
    loop {
        let state = { receiver.borrow().clone() };
        match state {
            LoadState::Ready(url) => return Ok(url),
            LoadState::Failed(message) => return Err(HistoricalImageError::Read(message)),
            LoadState::Pending => {
                receiver
                    .changed()
                    .await
                    .map_err(|_| HistoricalImageError::ScopeReleased)?;
            }
        }
    }
}

/// Compact standard base64 encoder; keeping this local avoids widening the
/// shared workspace dependency surface during parallel migration.
fn base64_encode(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let a = chunk[0] as u32;
        let b = chunk.get(1).copied().unwrap_or(0) as u32;
        let c = chunk.get(2).copied().unwrap_or(0) as u32;
        let value = (a << 16) | (b << 8) | c;
        out.push(ALPHABET[(value >> 18) as usize & 63] as char);
        out.push(ALPHABET[(value >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            ALPHABET[(value >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            ALPHABET[value as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Reader;
    struct FailingReader;

    #[async_trait]
    impl HistoricalAttachmentReader for FailingReader {
        async fn read_image(
            &self,
            _session_id: &str,
            _attachment: &ImageAttachmentRef,
        ) -> Result<AttachmentBytes, AttachmentReadFailure> {
            Err(AttachmentReadFailure {
                code: "missing".into(),
                message: "not found".into(),
            })
        }
    }

    #[async_trait]
    impl HistoricalAttachmentReader for Reader {
        async fn read_image(
            &self,
            _session_id: &str,
            _attachment: &ImageAttachmentRef,
        ) -> Result<AttachmentBytes, AttachmentReadFailure> {
            Ok(AttachmentBytes {
                media_type: "image/png".into(),
                data: b"png".to_vec(),
            })
        }
    }

    fn attachment() -> ImageAttachmentRef {
        ImageAttachmentRef {
            attachment_id: "a".into(),
            media_type: "image/png".into(),
        }
    }

    #[test]
    fn base64_matches_standard_vectors() {
        assert_eq!(base64_encode(b""), "");
        assert_eq!(base64_encode(b"f"), "Zg==");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert_eq!(base64_encode(b"foo"), "Zm9v");
    }

    #[tokio::test]
    async fn resolve_returns_data_url_and_peek_reuses_it() {
        let cache = HistoricalImageCache::new(Arc::new(Reader));
        let url = cache.resolve("s", &attachment()).await.unwrap();
        assert_eq!(url, "data:image/png;base64,cG5n");
        assert_eq!(
            cache.peek("s", &attachment()).as_deref(),
            Some(url.as_str())
        );
    }

    #[tokio::test]
    async fn seeded_preview_is_synchronous_then_canonical_replaces_it() {
        let cache = HistoricalImageCache::new(Arc::new(Reader));
        assert!(cache.seed("s", &attachment(), "preview").unwrap());
        assert_eq!(cache.peek("s", &attachment()).as_deref(), Some("preview"));
        let url = cache.resolve("s", &attachment()).await.unwrap();
        assert_eq!(url, "data:image/png;base64,cG5n");
        assert!(!cache.seed("s", &attachment(), "again").unwrap());
    }

    #[tokio::test]
    async fn seeded_preview_is_released_when_canonical_read_fails() {
        let cache = HistoricalImageCache::new(Arc::new(FailingReader));
        assert!(cache.seed("s", &attachment(), "preview").unwrap());
        let error = cache.resolve("s", &attachment()).await.unwrap_err();
        assert!(matches!(error, HistoricalImageError::Read(_)));
        assert_eq!(cache.peek("s", &attachment()), None);
        assert!(cache.seed("s", &attachment(), "retry-preview").unwrap());
    }
}
