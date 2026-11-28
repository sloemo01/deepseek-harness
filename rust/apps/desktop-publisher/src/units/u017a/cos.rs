use std::collections::HashMap;
use std::sync::Arc;

use dsh_prelude::anyhow::{Result, anyhow};
use dsh_prelude::async_trait;
use dsh_prelude::futures::StreamExt;
use hmac::{Hmac, Mac as _};
use percent_encoding::{AsciiSet, CONTROLS, utf8_percent_encode};
use sha1::Sha1;
use sha2::Digest as _;

use crate::units::u017a::failure::{CodedOperationError, DesktopCosOperationError};
use crate::units::u017a::hash::{
    base64_encode, fingerprint_file_with_md5, hex_encode, sha512_base64,
};
use crate::units::u017a::publish::{
    DesktopPublishTransport, cos_operation, desktop_artifact_digest,
};
use crate::units::u017a::types::{
    DesktopCosCredentials, DesktopObjectDigest, DesktopRemoteObject, DesktopSingleUploadPlan,
    DesktopUploadArtifact, DesktopUploadPlan,
};

pub const DESKTOP_COS_REGION: &str = "ap-beijing";
pub const TRANSFER_TIMEOUT_MS: u64 = 900_000;

const PATH_ENCODE_SET: &AsciiSet = &CONTROLS
    .add(b' ')
    .add(b'"')
    .add(b'#')
    .add(b'%')
    .add(b'<')
    .add(b'>')
    .add(b'?')
    .add(b'`')
    .add(b'{')
    .add(b'}')
    .add(b'^')
    .add(b'[')
    .add(b']')
    .add(b'\\')
    .add(b'|');

#[derive(Clone, Debug)]
pub struct CosGetObjectResponse {
    pub bytes: Vec<u8>,
    pub content_disposition: Option<String>,
}

#[derive(Clone, Debug)]
pub struct CosPutObjectRequest<'a> {
    pub bucket: &'a str,
    pub region: &'a str,
    pub key: &'a str,
    pub artifact: &'a DesktopUploadArtifact,
    pub content_length: u64,
    pub content_md5: String,
    pub forbid_overwrite: bool,
}

/// Minimal object operations required by publication; construction performs no requests.
#[async_trait]
pub trait CosObjectClient: Send + Sync {
    async fn get_object(
        &self,
        bucket: &str,
        region: &str,
        key: &str,
    ) -> Result<CosGetObjectResponse>;
    async fn put_object(&self, request: CosPutObjectRequest<'_>) -> Result<()>;
}

type HmacSha1 = Hmac<Sha1>;

fn hmac_sha1_hex(key: &[u8], data: &[u8]) -> String {
    let mut mac =
        <HmacSha1 as hmac::Mac>::new_from_slice(key).expect("HMAC accepts any key length");
    mac.update(data);
    hex_encode(&mac.finalize().into_bytes())
}

fn sha1_hex(data: &[u8]) -> String {
    let mut hash = Sha1::new();
    hash.update(data);
    hex_encode(&hash.finalize())
}

fn encode_component(value: &str) -> String {
    utf8_percent_encode(value, PATH_ENCODE_SET).to_string()
}

fn encode_key(key: &str) -> String {
    key.split('/')
        .map(encode_component)
        .collect::<Vec<_>>()
        .join("/")
}

fn canonical_pairs(headers: &[(String, String)]) -> (String, String) {
    let mut pairs = headers
        .iter()
        .map(|(name, value)| {
            (
                encode_component(&name.to_ascii_lowercase()),
                encode_component(value.trim()),
                name.to_ascii_lowercase(),
            )
        })
        .collect::<Vec<_>>();
    pairs.sort();
    let parameter_string = pairs
        .iter()
        .map(|(name, value, _)| format!("{name}={value}"))
        .collect::<Vec<_>>()
        .join("&");
    let list = pairs
        .iter()
        .map(|(_, _, name)| name.clone())
        .collect::<Vec<_>>()
        .join(";");
    (parameter_string, list)
}

/// Native Tencent COS XML API client. Writes are single attempts; callers precompute
/// object bytes digests and `Content-MD5` exactly as the TypeScript SDK adapter does.
pub struct DesktopCos {
    credentials: DesktopCosCredentials,
    timeout_ms: u64,
    client: reqwest::Client,
    endpoint_override: Option<String>,
}

impl DesktopCos {
    pub fn new(credentials: DesktopCosCredentials, timeout_ms: u64) -> Self {
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self::with_client(credentials, timeout_ms, client)
    }

    pub fn with_client(
        credentials: DesktopCosCredentials,
        timeout_ms: u64,
        client: reqwest::Client,
    ) -> Self {
        Self {
            credentials,
            timeout_ms,
            client,
            endpoint_override: None,
        }
    }

    /// Test/local integration hook corresponding to the loopback host redirection seam.
    pub fn with_endpoint_override(mut self, endpoint: impl Into<String>) -> Self {
        self.endpoint_override = Some(endpoint.into());
        self
    }

    fn authorization(
        &self,
        method: &str,
        path: &str,
        headers: &[(String, String)],
        start: u64,
        end: u64,
    ) -> String {
        let key_time = format!("{start};{end}");
        let sign_key = hmac_sha1_hex(self.credentials.secret_key.as_bytes(), key_time.as_bytes());
        let (header_string, header_list) = canonical_pairs(headers);
        let http_string = format!(
            "{}\n{}\n\n{}\n",
            method.to_ascii_lowercase(),
            path,
            header_string
        );
        let string_to_sign = format!("sha1\n{key_time}\n{}\n", sha1_hex(http_string.as_bytes()));
        let signature = hmac_sha1_hex(sign_key.as_bytes(), string_to_sign.as_bytes());
        format!(
            "q-sign-algorithm=sha1&q-ak={}&q-sign-time={}&q-key-time={}&q-header-list={}&q-url-param-list=&q-signature={}",
            encode_component(&self.credentials.secret_id),
            key_time,
            key_time,
            header_list,
            signature
        )
    }

    fn object_url(&self, bucket: &str, region: &str, key: &str) -> (String, String, String) {
        let encoded_key = encode_key(key);
        let path = format!("/{encoded_key}");
        let base = if let Some(endpoint) = &self.endpoint_override {
            endpoint.trim_end_matches('/').to_string()
        } else {
            format!("https://{bucket}.cos.{region}.myqcloud.com")
        };
        let host = url::Url::parse(&base)
            .ok()
            .and_then(|url| url.host_str().map(str::to_string))
            .unwrap_or_else(|| format!("{bucket}.cos.{region}.myqcloud.com"));
        (format!("{base}{path}"), path, host)
    }

    async fn provider_error(response: reqwest::Response) -> dsh_prelude::anyhow::Error {
        let status = response.status().as_u16();
        let header_request_id = response
            .headers()
            .get("x-cos-request-id")
            .and_then(|value| value.to_str().ok())
            .map(str::to_string);
        let body = response.text().await.unwrap_or_default();
        let extract = |tag: &str| {
            let open = format!("<{tag}>");
            let close = format!("</{tag}>");
            body.find(&open).and_then(|start| {
                let rest = &body[start + open.len()..];
                rest.find(&close).map(|end| rest[..end].to_string())
            })
        };
        let code = extract("Code").unwrap_or_else(|| {
            if status == 404 {
                "NoSuchKey".to_string()
            } else {
                "operation-failed".to_string()
            }
        });
        let mut error = CodedOperationError::new(code).with_status(status);
        if let Some(request_id) = extract("RequestId").or(header_request_id) {
            error = error.with_request_id(request_id);
        }
        error.into()
    }
}

/// Create a COS client whose writes cannot be repeated by SDK machinery.
pub fn create_desktop_cos(credentials: DesktopCosCredentials, timeout_ms: u64) -> DesktopCos {
    DesktopCos::new(credentials, timeout_ms)
}

/// Create a client with the standard 15 minute transfer deadline.
pub fn create_desktop_cos_default(credentials: DesktopCosCredentials) -> DesktopCos {
    create_desktop_cos(credentials, TRANSFER_TIMEOUT_MS)
}

#[async_trait]
impl CosObjectClient for DesktopCos {
    async fn get_object(
        &self,
        bucket: &str,
        region: &str,
        key: &str,
    ) -> Result<CosGetObjectResponse> {
        let (url, path, host) = self.object_url(bucket, region, key);
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_secs();
        let signed_headers = vec![("host".to_string(), host)];
        let authorization = self.authorization(
            "GET",
            &path,
            &signed_headers,
            now.saturating_sub(60),
            now + self.timeout_ms / 1000 + 60,
        );
        let response = self
            .client
            .get(url)
            .header(reqwest::header::AUTHORIZATION, authorization)
            .timeout(std::time::Duration::from_millis(self.timeout_ms))
            .send()
            .await
            .map_err(|error| {
                CodedOperationError::new(if error.is_timeout() {
                    "TimeoutError"
                } else {
                    "ECONNRESET"
                })
            })?;
        if !response.status().is_success() {
            return Err(Self::provider_error(response).await);
        }
        let content_disposition = response
            .headers()
            .get("content-disposition")
            .and_then(|value| value.to_str().ok())
            .map(str::to_string);
        let mut stream = response.bytes_stream();
        let mut bytes = Vec::new();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|error| {
                CodedOperationError::new(if error.is_timeout() {
                    "TimeoutError"
                } else {
                    "ECONNRESET"
                })
            })?;
            bytes.extend_from_slice(&chunk);
        }
        Ok(CosGetObjectResponse {
            bytes,
            content_disposition,
        })
    }

    async fn put_object(&self, request: CosPutObjectRequest<'_>) -> Result<()> {
        let body = if let Some(contents) = &request.artifact.contents {
            reqwest::Body::from(contents.clone().into_bytes())
        } else {
            let file = dsh_prelude::tokio::fs::File::open(&request.artifact.path).await?;
            reqwest::Body::wrap_stream(tokio_util::io::ReaderStream::new(file))
        };
        self.put_object_body(
            request.bucket,
            request.region,
            request.key,
            request.artifact,
            request.content_length,
            request.content_md5,
            request.forbid_overwrite,
            body,
        )
        .await
    }
}

impl DesktopCos {
    /// Put one object using a caller-owned byte stream. This is the native equivalent of the
    /// TypeScript SDK call that streams bytes from an already opened installer handle.
    pub async fn put_object_body(
        &self,
        bucket: &str,
        region: &str,
        key: &str,
        artifact: &DesktopUploadArtifact,
        content_length: u64,
        content_md5: String,
        forbid_overwrite: bool,
        body: reqwest::Body,
    ) -> Result<()> {
        let request = CosPutObjectRequest {
            bucket,
            region,
            key,
            artifact,
            content_length,
            content_md5,
            forbid_overwrite,
        };
        let (url, path, host) = self.object_url(request.bucket, request.region, request.key);
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_secs();
        let mut signed_headers = vec![
            ("host".to_string(), host),
            (
                "content-type".to_string(),
                request.artifact.content_type.clone(),
            ),
            ("content-md5".to_string(), request.content_md5.clone()),
        ];
        if let Some(disposition) = &request.artifact.content_disposition {
            signed_headers.push(("content-disposition".to_string(), disposition.clone()));
        }
        if request.forbid_overwrite {
            signed_headers.push(("x-cos-forbid-overwrite".to_string(), "true".to_string()));
        }
        let authorization = self.authorization(
            "PUT",
            &path,
            &signed_headers,
            now.saturating_sub(60),
            now + self.timeout_ms / 1000 + 60,
        );
        let mut builder = self
            .client
            .put(url)
            .header(reqwest::header::AUTHORIZATION, authorization)
            .header(
                reqwest::header::CONTENT_TYPE,
                request.artifact.content_type.clone(),
            )
            .header("content-md5", request.content_md5)
            .header(reqwest::header::CONTENT_LENGTH, request.content_length)
            .timeout(std::time::Duration::from_millis(self.timeout_ms))
            .body(body);
        if let Some(disposition) = &request.artifact.content_disposition {
            builder = builder.header("content-disposition", disposition.clone());
        }
        if request.forbid_overwrite {
            builder = builder.header("x-cos-forbid-overwrite", "true");
        }
        let response = builder.send().await.map_err(|error| {
            CodedOperationError::new(if error.is_timeout() {
                "TimeoutError"
            } else {
                "ECONNRESET"
            })
        })?;
        if !response.status().is_success() {
            return Err(Self::provider_error(response).await);
        }
        Ok(())
    }
}

pub type CosClientFactory =
    Arc<dyn Fn(&DesktopCosCredentials) -> Arc<dyn CosObjectClient> + Send + Sync>;

/// COS transport restricted to the validated plan's object keys.
pub struct DesktopPublishCosTransport {
    keys: HashMap<String, bool>,
    bucket: String,
    credentials: DesktopCosCredentials,
    factory: CosClientFactory,
}

impl DesktopPublishCosTransport {
    pub fn new(
        plan: &DesktopUploadPlan,
        credentials: DesktopCosCredentials,
        factory: CosClientFactory,
    ) -> Self {
        Self {
            keys: plan
                .artifacts
                .iter()
                .map(|artifact| (artifact.key.clone(), artifact.channel_metadata))
                .collect(),
            bucket: plan.bucket.clone(),
            credentials,
            factory,
        }
    }

    pub fn new_single(
        plan: &DesktopSingleUploadPlan,
        credentials: DesktopCosCredentials,
        factory: CosClientFactory,
    ) -> Self {
        Self::new(&plan.as_upload_plan(), credentials, factory)
    }

    fn check_key(&self, key: &str) -> Result<bool> {
        self.keys
            .get(key)
            .copied()
            .ok_or_else(|| anyhow!("desktop publish: object is outside the selected plan"))
    }

    fn client(&self) -> Arc<dyn CosObjectClient> {
        (self.factory)(&self.credentials)
    }
}

pub fn default_cos_client_factory() -> CosClientFactory {
    Arc::new(|credentials| {
        Arc::new(create_desktop_cos(credentials.clone(), TRANSFER_TIMEOUT_MS))
            as Arc<dyn CosObjectClient>
    })
}

/// Create a bounded COS transport restricted to the validated plan's object keys.
pub fn desktop_publish_cos(
    plan: &DesktopUploadPlan,
    credentials: DesktopCosCredentials,
) -> DesktopPublishCosTransport {
    DesktopPublishCosTransport::new(plan, credentials, default_cos_client_factory())
}

pub fn desktop_publish_cos_with_factory(
    plan: &DesktopUploadPlan,
    credentials: DesktopCosCredentials,
    factory: CosClientFactory,
) -> DesktopPublishCosTransport {
    DesktopPublishCosTransport::new(plan, credentials, factory)
}

pub fn desktop_publish_cos_single(
    plan: &DesktopSingleUploadPlan,
    credentials: DesktopCosCredentials,
) -> DesktopPublishCosTransport {
    DesktopPublishCosTransport::new_single(plan, credentials, default_cos_client_factory())
}

#[async_trait]
impl DesktopPublishTransport for DesktopPublishCosTransport {
    async fn read(&self, key: &str, channel: bool) -> Result<Option<DesktopRemoteObject>> {
        let expected = self.check_key(key)?;
        if expected != channel {
            return Err(anyhow!("desktop publish: object role mismatch"));
        }
        let client = self.client();
        let bucket = self.bucket.clone();
        let key_owned = key.to_string();
        let result = cos_operation(TRANSFER_TIMEOUT_MS, async move {
            client
                .get_object(&bucket, DESKTOP_COS_REGION, &key_owned)
                .await
        })
        .await;
        let response = match result {
            Ok(response) => response,
            Err(error) => {
                if error
                    .downcast_ref::<CodedOperationError>()
                    .is_some_and(|coded| coded.code == "NoSuchKey")
                {
                    return Ok(None);
                }
                return Err(DesktopCosOperationError::new("GetObject", &error).into());
            }
        };
        let size = response.bytes.len() as u64;
        if channel && size > 1024 * 1024 {
            let cause = anyhow!("desktop publish: channel metadata exceeds 1 MiB");
            return Err(DesktopCosOperationError::new("GetObject", &cause).into());
        }
        Ok(Some(DesktopRemoteObject {
            size,
            sha512: sha512_base64(&response.bytes),
            content_disposition: response.content_disposition,
            contents: if channel {
                Some(String::from_utf8_lossy(&response.bytes).into_owned())
            } else {
                None
            },
        }))
    }

    async fn put(
        &self,
        artifact: &DesktopUploadArtifact,
        digest: &DesktopObjectDigest,
        forbid_overwrite: bool,
    ) -> Result<()> {
        let expected = self.check_key(&artifact.key)?;
        if expected != artifact.channel_metadata || forbid_overwrite == artifact.channel_metadata {
            return Err(anyhow!("desktop publish: object write policy mismatch"));
        }
        let actual = desktop_artifact_digest(artifact).await?;
        if actual.size != digest.size || actual.sha512 != digest.sha512 {
            return Err(anyhow!("desktop publish: local input changed"));
        }
        let content_md5 = if let Some(contents) = &artifact.contents {
            let mut hash = md5::Md5::new();
            md5::Digest::update(&mut hash, contents.as_bytes());
            base64_encode(&md5::Digest::finalize(hash))
        } else {
            fingerprint_file_with_md5(&artifact.path).await?.1
        };
        let client = self.client();
        let bucket = self.bucket.clone();
        let artifact = artifact.clone();
        let result = cos_operation(TRANSFER_TIMEOUT_MS, async move {
            client
                .put_object(CosPutObjectRequest {
                    bucket: &bucket,
                    region: DESKTOP_COS_REGION,
                    key: &artifact.key,
                    artifact: &artifact,
                    content_length: digest.size,
                    content_md5,
                    forbid_overwrite,
                })
                .await
        })
        .await;
        match result {
            Ok(()) => Ok(()),
            Err(error) => Err(DesktopCosOperationError::new("PutObject", &error).into()),
        }
    }
}
