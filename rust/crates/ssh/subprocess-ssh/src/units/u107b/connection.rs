use dsh_prelude::{
    async_trait,
    tokio::io::{AsyncRead, AsyncWrite},
};
use serde_json::Value;

use super::{AbortSignal, Error, StreamEndpoint};

/// One independent SSH byte channel. Concrete SSH transports adapt their
/// channel type to this object boundary; the subprocess implementation only
/// relies on ordered bytes and half-close behavior.
pub trait ByteDuplex: AsyncRead + AsyncWrite + Unpin + Send {}

impl<T> ByteDuplex for T where T: AsyncRead + AsyncWrite + Unpin + Send {}

/// SSH connection surface consumed by the subprocess provider.
///
/// This mirrors the private operations used from `SshConnection` in the
/// TypeScript implementation. `request` validates transport shape here; the
/// connection owner remains responsible for authentication, cancellation, and
/// never replaying ambiguous mutations.
#[async_trait]
pub trait SshConnection: Send + Sync {
    async fn request(
        &self,
        method: &'static str,
        params: Value,
        signal: Option<AbortSignal>,
        long_running: bool,
    ) -> Result<Value, Error>;

    async fn connect_stream(
        &self,
        endpoint: StreamEndpoint,
        signal: Option<AbortSignal>,
    ) -> Result<Box<dyn ByteDuplex>, Error>;

    async fn dispose(&self) -> Result<(), Error>;
}
