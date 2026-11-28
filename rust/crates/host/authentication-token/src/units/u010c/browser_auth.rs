//! Process launch-token exchange and persistent signed-cookie verification.

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD as BASE64_STANDARD, URL_SAFE_NO_PAD};
use hmac::{Hmac, Mac};
use rand::RngCore as _;
use rand::rngs::OsRng;
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq as _;
use url::Url;

use super::types::{
    AuthenticationTokenError, ConnectionIndexRequest, ConnectionIndexResponse,
    ConnectionInteractions, ConnectionTrustRequest, CredentialProviderFacade, CredentialRecord,
    PeerId, ResponseHeaderValue, TOKEN_QUERY, response_headers,
};

const DAY_MILLISECONDS: i64 = 24 * 60 * 60 * 1000;
const SECRET_BYTES: usize = 32;
const COOKIE_PREFIX: &str = "dsh-auth-";
const RETAINED_OTHER_COOKIES: usize = 16;
const COOKIE_PAYLOAD_VERSION: i64 = 1;
const API_COOKIE_PAYLOAD_VERSION: i64 = 2;
const STORED_SECRET_VERSION: i64 = 1;
const MAX_SAFE_INTEGER: i64 = 9_007_199_254_740_991;
const JS_DATE_RANGE_MILLISECONDS: i128 = 8_640_000_000_000_000;
const UNAUTHORIZED_BODY: &str =
    "dsh web authentication required; reopen the URL printed by dsh web.\n";

type HmacSha256 = Hmac<Sha256>;
type Secret = [u8; SECRET_BYTES];

/// Root application object retaining one process launch token across plugin reloads.
///
/// TypeScript keys this token by an arbitrary object in a `WeakMap`; Rust makes that
/// ownership explicit. Clone this handle when the same root application lifetime is meant.
#[derive(Clone, Default)]
pub struct ProcessOwner {
    launch_token: Arc<OnceLock<String>>,
}

impl ProcessOwner {
    pub fn new() -> Self {
        Self::default()
    }

    fn launch_token(&self) -> String {
        self.launch_token
            .get_or_init(random_base64url_secret)
            .clone()
    }
}

fn system_now_ms() -> i64 {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(duration) => duration.as_millis().min(i64::MAX as u128) as i64,
        Err(error) => -(error.duration().as_millis().min(i64::MAX as u128) as i64),
    }
}

fn random_bytes() -> Secret {
    let mut bytes = [0_u8; SECRET_BYTES];
    OsRng.fill_bytes(&mut bytes);
    bytes
}

fn encode_base64url(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

fn random_base64url_secret() -> String {
    encode_base64url(&random_bytes())
}

fn decode_base64url(value: &str) -> Option<Vec<u8>> {
    if !value
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
        || value.len() % 4 == 1
    {
        return None;
    }
    let mut padded = value.replace('-', "+").replace('_', "/");
    padded.extend(std::iter::repeat_n('=', (4 - value.len() % 4) % 4));
    let decoded = BASE64_STANDARD.decode(padded).ok()?;
    (encode_base64url(&decoded) == value).then_some(decoded)
}

fn constant_time_string_eq(actual: &str, expected: &str) -> bool {
    let actual = actual.as_bytes();
    let expected = expected.as_bytes();
    actual.len() == expected.len() && bool::from(actual.ct_eq(expected))
}

fn signature(secret: &Secret, body: &str) -> Vec<u8> {
    let mut mac = HmacSha256::new_from_slice(secret).expect("HMAC-SHA256 accepts any key length");
    mac.update(body.as_bytes());
    mac.finalize().into_bytes().to_vec()
}

fn cookie_name(authority: &str) -> String {
    let digest = Sha256::digest(authority.as_bytes());
    format!("{COOKIE_PREFIX}{}", encode_base64url(&digest))
}

fn is_generated_cookie_name(name: &str) -> bool {
    let Some(suffix) = name.strip_prefix(COOKIE_PREFIX) else {
        return false;
    };
    suffix.len() == 43
        && suffix
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

fn cookie_pairs(header_value: &str) -> Vec<(String, String)> {
    header_value
        .split(';')
        .filter_map(|segment| {
            let at = segment.find('=')?;
            Some((
                segment[..at].trim().to_owned(),
                segment[at + 1..].trim().to_owned(),
            ))
        })
        .collect()
}

fn cookie_value<'a>(header_value: &'a str, name: &str) -> Option<&'a str> {
    header_value.split(';').find_map(|segment| {
        let at = segment.find('=')?;
        (segment[..at].trim() == name).then_some(segment[at + 1..].trim())
    })
}

fn json_safe_integer(value: &Value) -> Option<i64> {
    let number = value.as_number()?;
    if let Some(integer) = number.as_i64() {
        return ((integer as i128).abs() <= i128::from(MAX_SAFE_INTEGER)).then_some(integer);
    }
    if let Some(unsigned) = number.as_u64() {
        return i64::try_from(unsigned)
            .ok()
            .filter(|integer| (*integer as i128).abs() <= i128::from(MAX_SAFE_INTEGER));
    }
    let float = number.as_f64()?;
    (float.is_finite() && float.fract() == 0.0 && float.abs() <= MAX_SAFE_INTEGER as f64)
        .then_some(float as i64)
}

fn parse_json_lossy(bytes: &[u8]) -> Option<Value> {
    serde_json::from_str(&String::from_utf8_lossy(bytes)).ok()
}

/// Unsigned issue-time claim used only to order cookies for expiry; zero means unreadable.
fn claimed_issued_at(value: &str) -> i64 {
    let body = value.split('.').nth(1).unwrap_or("");
    let Some(bytes) = decode_base64url(body) else {
        return 0;
    };
    parse_json_lossy(&bytes)
        .as_ref()
        .and_then(Value::as_object)
        .and_then(|object| object.get("issuedAt"))
        .and_then(json_safe_integer)
        .unwrap_or(0)
}

fn superseded_cookie_names(header_value: Option<&str>, own_name: &str) -> Vec<String> {
    let Some(header_value) = header_value else {
        return Vec::new();
    };
    let mut ordered: Vec<(String, i64)> = Vec::new();
    let mut positions: HashMap<String, usize> = HashMap::new();
    for (name, value) in cookie_pairs(header_value) {
        if name == own_name || !is_generated_cookie_name(&name) {
            continue;
        }
        let issued_at = claimed_issued_at(&value);
        if let Some(position) = positions.get(&name).copied() {
            ordered[position].1 = issued_at;
        } else {
            positions.insert(name.clone(), ordered.len());
            ordered.push((name, issued_at));
        }
    }
    ordered.sort_by(|(_, left), (_, right)| right.cmp(left));
    ordered
        .into_iter()
        .skip(RETAINED_OTHER_COOKIES)
        .map(|(name, _)| name)
        .collect()
}

fn floor_div(value: i64, divisor: i64) -> i64 {
    let quotient = value / divisor;
    let remainder = value % divisor;
    if remainder != 0 && ((remainder < 0) != (divisor < 0)) {
        quotient - 1
    } else {
        quotient
    }
}

/// JavaScript `Date#toUTCString()` formatting over the full ECMAScript date range.
fn http_date(milliseconds: i64) -> String {
    if (milliseconds as i128).abs() > JS_DATE_RANGE_MILLISECONDS {
        return "Invalid Date".to_owned();
    }
    const DAY_MS: i64 = 86_400_000;
    let days = floor_div(milliseconds, DAY_MS);
    let mut time = milliseconds - days * DAY_MS;
    let hour = time / 3_600_000;
    time %= 3_600_000;
    let minute = time / 60_000;
    time %= 60_000;
    let second = time / 1_000;

    // Howard Hinnant's civil-from-days conversion, with `days` counted from 1970-01-01.
    let shifted = days + 719_468;
    let era = floor_div(shifted, 146_097);
    let day_of_era = shifted - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let mut year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = month_prime + if month_prime < 10 { 3 } else { -9 };
    if month <= 2 {
        year += 1;
    }

    const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let weekday = WEEKDAYS[(days + 4).rem_euclid(7) as usize];
    let month_name = MONTHS[(month - 1) as usize];
    format!("{weekday}, {day:02} {month_name} {year:04} {hour:02}:{minute:02}:{second:02} GMT")
}

fn session_cookie(
    name: &str,
    value: &str,
    expires_at: i64,
    max_age_seconds: i64,
    secure: bool,
) -> String {
    let attributes = format!(
        "{name}={value}; Max-Age={max_age_seconds}; Path=/; Expires={}; HttpOnly; SameSite=Strict",
        http_date(expires_at)
    );
    if secure {
        format!("{attributes}; Secure")
    } else {
        attributes
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum CookiePayload {
    Browser {
        authority: String,
        issued_at: i64,
        expires_at: i64,
    },
    Api {
        authority: String,
        id: PeerId,
        issued_at: i64,
        expires_at: i64,
    },
}

impl CookiePayload {
    fn version(&self) -> i64 {
        match self {
            Self::Browser { .. } => COOKIE_PAYLOAD_VERSION,
            Self::Api { .. } => API_COOKIE_PAYLOAD_VERSION,
        }
    }

    fn authority(&self) -> &str {
        match self {
            Self::Browser { authority, .. } | Self::Api { authority, .. } => authority,
        }
    }

    fn issued_at(&self) -> i64 {
        match self {
            Self::Browser { issued_at, .. } | Self::Api { issued_at, .. } => *issued_at,
        }
    }

    fn expires_at(&self) -> i64 {
        match self {
            Self::Browser { expires_at, .. } | Self::Api { expires_at, .. } => *expires_at,
        }
    }
}

#[derive(Serialize)]
struct BrowserPayloadWire<'a> {
    version: i64,
    authority: &'a str,
    #[serde(rename = "issuedAt")]
    issued_at: i64,
    #[serde(rename = "expiresAt")]
    expires_at: i64,
}

#[derive(Serialize)]
struct ApiPayloadWire<'a> {
    version: i64,
    authority: &'a str,
    id: &'a str,
    #[serde(rename = "issuedAt")]
    issued_at: i64,
    #[serde(rename = "expiresAt")]
    expires_at: i64,
}

fn encode_cookie(payload: &CookiePayload, secret: &Secret) -> String {
    let json = match payload {
        CookiePayload::Browser {
            authority,
            issued_at,
            expires_at,
        } => serde_json::to_string(&BrowserPayloadWire {
            version: COOKIE_PAYLOAD_VERSION,
            authority,
            issued_at: *issued_at,
            expires_at: *expires_at,
        }),
        CookiePayload::Api {
            authority,
            id,
            issued_at,
            expires_at,
        } => serde_json::to_string(&ApiPayloadWire {
            version: API_COOKIE_PAYLOAD_VERSION,
            authority,
            id: id.as_str(),
            issued_at: *issued_at,
            expires_at: *expires_at,
        }),
    }
    .expect("cookie payload serialization cannot fail");
    let body = encode_base64url(json.as_bytes());
    format!(
        "v{}.{}.{}",
        payload.version(),
        body,
        encode_base64url(&signature(secret, &body))
    )
}

fn decode_cookie(value: &str, secret: &Secret) -> Option<CookiePayload> {
    let parts: Vec<&str> = value.split('.').collect();
    if parts.len() != 3 {
        return None;
    }
    let version = parts[0];
    if version != "v1" && version != "v2" {
        return None;
    }
    let body = parts[1];
    let actual_signature = decode_base64url(parts[2])?;
    let expected_signature = signature(secret, body);
    if actual_signature.len() != expected_signature.len()
        || !bool::from(actual_signature.ct_eq(&expected_signature))
    {
        return None;
    }
    let body_bytes = decode_base64url(body)?;
    let decoded = parse_json_lossy(&body_bytes)?;
    let object = decoded.as_object()?;
    let payload_version = object.get("version").and_then(json_safe_integer)?;
    if payload_version != COOKIE_PAYLOAD_VERSION && payload_version != API_COOKIE_PAYLOAD_VERSION {
        return None;
    }
    if version != format!("v{payload_version}") {
        return None;
    }
    let authority = object.get("authority")?.as_str()?.to_owned();
    let issued_at = object.get("issuedAt").and_then(json_safe_integer)?;
    let expires_at = object.get("expiresAt").and_then(json_safe_integer)?;
    if payload_version == COOKIE_PAYLOAD_VERSION {
        return Some(CookiePayload::Browser {
            authority,
            issued_at,
            expires_at,
        });
    }
    let id = object.get("id")?.as_str()?;
    if id.is_empty() {
        return None;
    }
    Some(CookiePayload::Api {
        authority,
        id: PeerId::new(id),
        issued_at,
        expires_at,
    })
}

fn unsupported_secret_error() -> AuthenticationTokenError {
    AuthenticationTokenError::new(
        "host-authentication-token: browser-session credential record has an unsupported format",
    )
}

fn invalid_secret_error() -> AuthenticationTokenError {
    AuthenticationTokenError::new(
        "host-authentication-token: browser-session credential record has an invalid secret",
    )
}

fn canonical_secret(value: &Value) -> Option<Secret> {
    let encoded = value.as_str()?;
    let decoded = decode_base64url(encoded)?;
    <Secret>::try_from(decoded.as_slice()).ok()
}

fn stored_secret(record: &CredentialRecord) -> Result<Secret, AuthenticationTokenError> {
    let CredentialRecord::Grant { payload } = record else {
        return Err(unsupported_secret_error());
    };
    let Some(object) = payload.as_object() else {
        return Err(unsupported_secret_error());
    };
    if object.get("version").and_then(json_safe_integer) != Some(STORED_SECRET_VERSION) {
        return Err(unsupported_secret_error());
    }
    object
        .get("secret")
        .and_then(canonical_secret)
        .ok_or_else(invalid_secret_error)
}

async fn initialize_secret(
    credentials: &dyn CredentialProviderFacade,
) -> Result<Secret, AuthenticationTokenError> {
    let generated = serde_json::json!({
        "version": STORED_SECRET_VERSION,
        "secret": random_base64url_secret(),
    });
    let mut mutate = |current: Option<CredentialRecord>| {
        if let Some(record) = current {
            stored_secret(&record)?;
            return Ok(None);
        }
        Ok(Some(CredentialRecord::grant(generated.clone())))
    };
    let record = credentials
        .modify_record(super::types::AUTH_RECORD_KEY, &mut mutate)
        .await?;
    let Some(record) = record else {
        return Err(AuthenticationTokenError::new(
            "host-authentication-token: browser-session credential record was not created",
        ));
    };
    stored_secret(&record)
}

fn host_port(url: &Url) -> Option<String> {
    let host = url.host_str()?;
    let mut authority = host.to_owned();
    if let Some(port) = url.port() {
        authority.push(':');
        authority.push_str(&port.to_string());
    }
    Some(authority)
}

/// Protocol-scoped cookie audience; HTTP retains its authority-only spelling.
fn request_audience(request: &ConnectionTrustRequest, secure: bool) -> Option<String> {
    let host = request.headers.get("host")?;
    let url = Url::parse(&format!(
        "{}//{host}",
        if secure { "https:" } else { "http:" }
    ))
    .ok()?;
    let authority = host_port(&url)?;
    if secure {
        Some(format!("{}://{authority}", url.scheme()))
    } else {
        Some(authority)
    }
}

fn parse_request_url(raw: Option<&str>) -> Result<Url, AuthenticationTokenError> {
    let base = Url::parse("http://dsh.invalid/").expect("fixed URL base is valid");
    base.join(raw.unwrap_or("/")).map_err(Into::into)
}

fn query_values(url: &Url, name: &str) -> Vec<String> {
    url.query_pairs()
        .filter_map(|(key, value)| (key == name).then_some(value.into_owned()))
        .collect()
}

fn set_query_parameter(url: &mut Url, name: &str, value: &str) {
    let existing: Vec<(String, String)> = url
        .query_pairs()
        .map(|(key, value)| (key.into_owned(), value.into_owned()))
        .collect();
    let mut rewritten = Vec::with_capacity(existing.len() + 1);
    let mut replaced = false;
    for (key, current) in existing {
        if key == name {
            if !replaced {
                rewritten.push((name.to_owned(), value.to_owned()));
                replaced = true;
            }
        } else {
            rewritten.push((key, current));
        }
    }
    if !replaced {
        rewritten.push((name.to_owned(), value.to_owned()));
    }
    let mut query = url.query_pairs_mut();
    query.clear();
    for (key, current) in rewritten {
        query.append_pair(&key, &current);
    }
}

/// Browser-session authentication owner.
pub struct BrowserAuth {
    launch_token: String,
    secret: Secret,
    max_age_milliseconds: i64,
    clock: Arc<dyn Fn() -> i64 + Send + Sync>,
}

impl BrowserAuth {
    /// Initialize browser authentication, creating this Harness home's durable signing secret
    /// when none exists.
    pub async fn create(
        process_owner: &ProcessOwner,
        credentials: &dyn CredentialProviderFacade,
        max_age_days: u64,
    ) -> Result<Self, AuthenticationTokenError> {
        Self::create_with_clock(
            process_owner,
            credentials,
            max_age_days,
            Arc::new(system_now_ms),
        )
        .await
    }

    /// Clock-injecting constructor mirroring the oracle's fake-timer tests and integration clocks.
    pub async fn create_with_clock(
        process_owner: &ProcessOwner,
        credentials: &dyn CredentialProviderFacade,
        max_age_days: u64,
        clock: Arc<dyn Fn() -> i64 + Send + Sync>,
    ) -> Result<Self, AuthenticationTokenError> {
        let secret = initialize_secret(credentials).await?;
        let launch_token = process_owner.launch_token();
        let max_age_milliseconds = (max_age_days as i128)
            .checked_mul(i128::from(DAY_MILLISECONDS))
            .filter(|value| *value <= i128::from(MAX_SAFE_INTEGER))
            .and_then(|value| i64::try_from(value).ok());
        let now = clock();
        let valid = max_age_milliseconds.is_some_and(|max_age| {
            (i128::from(now) + i128::from(max_age)).abs() <= i128::from(MAX_SAFE_INTEGER)
        });
        let Some(max_age_milliseconds) = max_age_milliseconds.filter(|_| valid) else {
            return Err(AuthenticationTokenError::new(
                "host-authentication-token: cookieMaxAgeDays exceeds the safe timestamp range",
            ));
        };
        Ok(Self {
            launch_token,
            secret,
            max_age_milliseconds,
            clock,
        })
    }

    /// Add this process's launch token to the caller's application URL.
    pub fn authenticated_url(&self, base_url: &str) -> Result<String, AuthenticationTokenError> {
        let mut url = Url::parse(base_url)?;
        set_query_parameter(&mut url, TOKEN_QUERY, &self.launch_token);
        Ok(url.to_string())
    }

    /// Authenticate an index request. Returns `Ok(true)` only when the caller may serve index.html;
    /// otherwise this method owns and completes the response.
    pub fn authorize_index(
        &self,
        request: &ConnectionIndexRequest,
        response: &mut dyn ConnectionIndexResponse,
        secure: bool,
    ) -> Result<bool, AuthenticationTokenError> {
        let url = parse_request_url(request.url.as_deref())?;
        let tokens = query_values(&url, TOKEN_QUERY);
        if !tokens.is_empty() {
            let authority = request_audience(request, secure);
            if request.method.as_deref() == Some("GET")
                && url.path() == "/"
                && tokens.len() == 1
                && authority.is_some()
                && constant_time_string_eq(&tokens[0], &self.launch_token)
            {
                let authority = authority.expect("authority checked above");
                let issued_at = (self.clock)();
                let expires_at = issued_at + self.max_age_milliseconds;
                let payload = CookiePayload::Browser {
                    authority: authority.clone(),
                    issued_at,
                    expires_at,
                };
                let value = encode_cookie(&payload, &self.secret);
                let name = cookie_name(&authority);
                let minted = session_cookie(
                    &name,
                    &value,
                    expires_at,
                    self.max_age_milliseconds / 1000,
                    secure,
                );
                let mut superseded: Vec<String> =
                    superseded_cookie_names(request.headers.get("cookie"), &name)
                        .into_iter()
                        .map(|other| session_cookie(&other, "", 0, 0, secure))
                        .collect();
                let cookie_header = if superseded.is_empty() {
                    ResponseHeaderValue::single(minted)
                } else {
                    superseded.insert(0, minted);
                    ResponseHeaderValue::multiple(superseded)
                };
                response.write_head(
                    303,
                    response_headers([
                        ("cache-control", ResponseHeaderValue::single("no-store")),
                        ("location", ResponseHeaderValue::single("./")),
                        (
                            "referrer-policy",
                            ResponseHeaderValue::single("no-referrer"),
                        ),
                        ("set-cookie", cookie_header),
                    ]),
                );
                response.end(None);
                return Ok(false);
            }
            if request.method.as_deref() == Some("GET")
                && url.path() == "/"
                && self.is_authenticated(request, secure)
            {
                response.write_head(
                    303,
                    response_headers([
                        ("cache-control", ResponseHeaderValue::single("no-store")),
                        ("location", ResponseHeaderValue::single("./")),
                        (
                            "referrer-policy",
                            ResponseHeaderValue::single("no-referrer"),
                        ),
                    ]),
                );
                response.end(None);
                return Ok(false);
            }
            self.write_unauthorized(request, response);
            return Ok(false);
        }
        if self.is_authenticated(request, secure) {
            return Ok(true);
        }
        self.write_unauthorized(request, response);
        Ok(false)
    }

    /// Exchange the launch token for an independent API operator.
    pub fn authorize_connect(
        &self,
        request: &ConnectionIndexRequest,
        response: &mut dyn ConnectionIndexResponse,
        secure: bool,
        publish: impl FnOnce(ConnectionInteractions) -> PeerId,
    ) -> Result<(), AuthenticationTokenError> {
        let url = parse_request_url(request.url.as_deref())?;
        let declarations = query_values(&url, "interactions");
        let interactions = declarations.first().map(String::as_str).unwrap_or("none");
        if declarations.len() > 1 || (interactions != "answer" && interactions != "none") {
            response.write_head(
                400,
                response_headers([
                    ("cache-control", ResponseHeaderValue::single("no-store")),
                    (
                        "content-type",
                        ResponseHeaderValue::single("text/plain; charset=utf-8"),
                    ),
                ]),
            );
            response.end(Some(
                "interactions must be declared once as answer or none\n",
            ));
            return Ok(());
        }
        let tokens = query_values(&url, TOKEN_QUERY);
        let authority = request_audience(request, secure);
        if request.method.as_deref() != Some("GET")
            || url.path() != super::types::CONNECT_PATH
            || tokens.len() != 1
            || authority.is_none()
            || !constant_time_string_eq(&tokens[0], &self.launch_token)
        {
            self.write_unauthorized(request, response);
            return Ok(());
        }
        let issued_at = (self.clock)();
        let expires_at = issued_at + self.max_age_milliseconds;
        let interactions = if interactions == "answer" {
            ConnectionInteractions::Answer
        } else {
            ConnectionInteractions::None
        };
        let id = publish(interactions);
        let payload = CookiePayload::Api {
            authority: authority.expect("authority checked above"),
            id,
            issued_at,
            expires_at,
        };
        let value = encode_cookie(&payload, &self.secret);
        response.write_head(
            302,
            response_headers([
                ("cache-control", ResponseHeaderValue::single("no-store")),
                ("location", ResponseHeaderValue::single("./api/remote.mux")),
                (
                    "referrer-policy",
                    ResponseHeaderValue::single("no-referrer"),
                ),
                (
                    "set-cookie",
                    ResponseHeaderValue::single(session_cookie(
                        &cookie_name(payload.authority()),
                        &value,
                        expires_at,
                        self.max_age_milliseconds / 1000,
                        secure,
                    )),
                ),
            ]),
        );
        response.end(None);
        Ok(())
    }

    /// Verify the authority-bound browser cookie on a Host request.
    pub fn is_authenticated(&self, request: &ConnectionTrustRequest, secure: bool) -> bool {
        matches!(
            self.authenticate(request, secure),
            Some(CookiePayload::Browser { .. })
        )
    }

    /// Verify an API credential without creating or reviving its operator.
    pub fn authenticate_api(
        &self,
        request: &ConnectionTrustRequest,
        secure: bool,
    ) -> Option<PeerId> {
        match self.authenticate(request, secure) {
            Some(CookiePayload::Api { id, .. }) => Some(id),
            _ => None,
        }
    }

    fn authenticate(
        &self,
        request: &ConnectionTrustRequest,
        secure: bool,
    ) -> Option<CookiePayload> {
        let authority = request_audience(request, secure)?;
        let raw_cookie = request.headers.get("cookie")?;
        let value = cookie_value(raw_cookie, &cookie_name(&authority))?;
        let payload = decode_cookie(value, &self.secret)?;
        if payload.authority() != authority {
            return None;
        }
        let now = (self.clock)();
        if payload.issued_at() > now
            || payload.expires_at() <= now
            || payload.expires_at() <= payload.issued_at()
            || payload.expires_at() - payload.issued_at() > self.max_age_milliseconds
        {
            return None;
        }
        Some(payload)
    }

    fn write_unauthorized(
        &self,
        request: &ConnectionIndexRequest,
        response: &mut dyn ConnectionIndexResponse,
    ) {
        response.write_head(
            401,
            response_headers([
                ("cache-control", ResponseHeaderValue::single("no-store")),
                (
                    "content-type",
                    ResponseHeaderValue::single("text/plain; charset=utf-8"),
                ),
            ]),
        );
        response.end((request.method.as_deref() != Some("HEAD")).then_some(UNAUTHORIZED_BODY));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u010c::types::{CapturedResponse, InMemoryCredentialProvider};
    use std::sync::atomic::{AtomicI64, Ordering};

    fn now() -> i64 {
        1_792_243_200_000
    }

    async fn fixture() -> (BrowserAuth, InMemoryCredentialProvider) {
        let credentials = InMemoryCredentialProvider::default();
        let owner = ProcessOwner::new();
        let auth = BrowserAuth::create_with_clock(&owner, &credentials, 30, Arc::new(now))
            .await
            .unwrap();
        (auth, credentials)
    }

    fn cookie_pair(set_cookie: &str) -> &str {
        set_cookie.split(';').next().unwrap()
    }

    fn first_header<'a>(value: Option<&'a ResponseHeaderValue>) -> Option<&'a str> {
        match value? {
            ResponseHeaderValue::Single(value) => Some(value),
            ResponseHeaderValue::Multiple(values) => values.first().map(String::as_str),
        }
    }

    #[test]
    fn epoch_cookie_date_matches_javascript() {
        assert_eq!(http_date(0), "Thu, 01 Jan 1970 00:00:00 GMT");
    }

    #[tokio::test]
    async fn token_exchange_mints_authority_bound_cookie() {
        let (auth, _) = fixture().await;
        let launch = auth.authenticated_url("http://127.0.0.1:3080").unwrap();
        let target = Url::parse(&launch).unwrap();
        let target = format!(
            "{}{}",
            target.path(),
            target.query().map(|q| format!("?{q}")).unwrap_or_default()
        );
        let mut response = CapturedResponse::default();
        let allowed = auth
            .authorize_index(
                &ConnectionIndexRequest::new("GET", target, "127.0.0.1:3080"),
                &mut response,
                false,
            )
            .unwrap();
        assert!(!allowed);
        assert_eq!(response.status, Some(303));
        let cookie = response.set_cookies()[0].to_owned();
        assert!(cookie.contains("Max-Age=2592000"));
        assert!(
            auth.is_authenticated(
                &ConnectionTrustRequest::new("GET", "/", "127.0.0.1:3080")
                    .with_cookie(cookie_pair(&cookie)),
                false,
            )
        );
        assert!(
            !auth.is_authenticated(
                &ConnectionTrustRequest::new("GET", "/", "127.0.0.1:3081")
                    .with_cookie(cookie_pair(&cookie)),
                false,
            )
        );
    }

    fn clock_pair() -> (Arc<AtomicI64>, Arc<dyn Fn() -> i64 + Send + Sync>) {
        let time = Arc::new(AtomicI64::new(now()));
        let read = time.clone();
        (time, Arc::new(move || read.load(Ordering::SeqCst)))
    }

    async fn fixture_with_clock(
        days: u64,
    ) -> (
        BrowserAuth,
        InMemoryCredentialProvider,
        ProcessOwner,
        Arc<AtomicI64>,
    ) {
        let credentials = InMemoryCredentialProvider::default();
        let owner = ProcessOwner::new();
        let (time, clock) = clock_pair();
        let auth = BrowserAuth::create_with_clock(&owner, &credentials, days, clock)
            .await
            .unwrap();
        (auth, credentials, owner, time)
    }

    fn exchange(
        auth: &BrowserAuth,
        authority: &str,
        secure: bool,
        cookie: Option<String>,
    ) -> (String, CapturedResponse) {
        let launch = auth
            .authenticated_url(&format!("http://{authority}"))
            .unwrap();
        let target = Url::parse(&launch).unwrap();
        let target = format!(
            "{}{}",
            target.path(),
            target
                .query()
                .map(|query| format!("?{query}"))
                .unwrap_or_default()
        );
        let mut request = ConnectionIndexRequest::new("GET", target, authority);
        if let Some(cookie) = cookie {
            request = request.with_cookie(cookie);
        }
        let mut response = CapturedResponse::default();
        assert!(
            !auth
                .authorize_index(&request, &mut response, secure)
                .unwrap()
        );
        assert_eq!(response.status, Some(303));
        let cookie = response.set_cookies()[0];
        (cookie_pair(cookie).to_owned(), response)
    }

    #[test]
    fn audiences_match_http_host_and_https_origin_rules() {
        let plain = ConnectionTrustRequest::new("GET", "/", "harness.example");
        assert_eq!(
            request_audience(&plain, false).as_deref(),
            Some("harness.example")
        );
        assert_eq!(
            request_audience(&plain, true).as_deref(),
            Some("https://harness.example")
        );
        let default_ports = ConnectionTrustRequest::new("GET", "/", "harness.example:443");
        assert_eq!(
            request_audience(&default_ports, true).as_deref(),
            Some("https://harness.example")
        );
        let plain_default = ConnectionTrustRequest::new("GET", "/", "harness.example:80");
        assert_eq!(
            request_audience(&plain_default, false).as_deref(),
            Some("harness.example")
        );
        let explicit = ConnectionTrustRequest::new("GET", "/", "harness.example:3080");
        assert_eq!(
            request_audience(&explicit, true).as_deref(),
            Some("https://harness.example:3080")
        );
        assert!(
            request_audience(&ConnectionTrustRequest::new("GET", "/", "bad host"), false).is_none()
        );
    }

    #[test]
    fn javascript_cookie_dates_match_at_range_edges() {
        assert_eq!(
            http_date(1_792_243_200_000),
            "Sat, 17 Oct 2026 13:20:00 GMT"
        );
        assert_eq!(
            http_date(8_640_000_000_000_000),
            "Sat, 13 Sep 275760 00:00:00 GMT"
        );
        assert_eq!(
            http_date(-8_640_000_000_000_000),
            "Tue, 20 Apr -271821 00:00:00 GMT"
        );
        assert_eq!(http_date(8_640_000_000_000_001), "Invalid Date");
    }

    #[tokio::test]
    async fn expired_browser_cookie_is_rejected_even_when_signature_and_audience_match() {
        let (auth, _, _, time) = fixture_with_clock(1).await;
        let (pair, _) = exchange(&auth, "harness.example", false, None);
        let request = ConnectionTrustRequest::new("GET", "/", "harness.example").with_cookie(pair);
        assert!(auth.is_authenticated(&request, false));
        time.fetch_add(86_400_001, Ordering::SeqCst);
        assert!(!auth.is_authenticated(&request, false));
    }

    #[tokio::test]
    async fn process_owner_reuses_launch_token_and_tls_audience_is_distinct() {
        let (auth, credentials, owner, _) = fixture_with_clock(30).await;
        let reloaded = BrowserAuth::create_with_clock(&owner, &credentials, 30, Arc::new(now))
            .await
            .unwrap();
        assert_eq!(
            auth.authenticated_url("http://harness.example").unwrap(),
            reloaded
                .authenticated_url("http://harness.example")
                .unwrap()
        );

        let (plain, _) = exchange(&auth, "harness.example", false, None);
        let (tls, tls_response) = exchange(&auth, "harness.example", true, None);
        assert!(tls_response.set_cookies()[0].contains("; Secure"));
        assert!(auth.is_authenticated(
            &ConnectionTrustRequest::new("GET", "/", "harness.example").with_cookie(tls.clone()),
            true,
        ));
        assert!(!auth.is_authenticated(
            &ConnectionTrustRequest::new("GET", "/", "harness.example").with_cookie(plain.clone()),
            true,
        ));
        assert!(!auth.is_authenticated(
            &ConnectionTrustRequest::new("GET", "/", "harness.example").with_cookie(tls),
            false,
        ));
    }

    #[tokio::test]
    async fn api_connect_signs_operator_and_rejects_confusion() {
        let (auth, _, _, _) = fixture_with_clock(30).await;
        let launch = auth
            .authenticated_url("http://127.0.0.1:3080/connect")
            .unwrap();
        let target = Url::parse(&launch).unwrap();
        let target = format!("{}?{}", target.path(), target.query().unwrap());
        let mut response = CapturedResponse::default();
        auth.authorize_connect(
            &ConnectionIndexRequest::new("GET", target, "127.0.0.1:3080"),
            &mut response,
            false,
            |interactions| {
                assert_eq!(interactions, ConnectionInteractions::None);
                PeerId::new("api-operator")
            },
        )
        .unwrap();
        assert_eq!(response.status, Some(302));
        assert_eq!(
            first_header(
                response
                    .headers
                    .as_ref()
                    .and_then(|headers| headers.get("location"))
            ),
            Some("./api/remote.mux")
        );
        let cookie = response.set_cookies()[0].to_owned();
        let pair = cookie_pair(&cookie);
        let value = pair.split_once('=').unwrap().1;
        assert_eq!(
            decode_cookie(value, &auth.secret),
            Some(CookiePayload::Api {
                authority: "127.0.0.1:3080".into(),
                id: PeerId::new("api-operator"),
                issued_at: now(),
                expires_at: now() + 30 * 86_400_000,
            })
        );
        let request = ConnectionTrustRequest::new("GET", "/", "127.0.0.1:3080").with_cookie(pair);
        assert_eq!(
            auth.authenticate_api(&request, false),
            Some(PeerId::new("api-operator"))
        );
        assert!(!auth.is_authenticated(&request, false));
        assert!(auth.authenticate_api(&request, true).is_none());
    }

    #[tokio::test]
    async fn invalid_token_and_head_unauthorized_have_exact_response_shape() {
        let (auth, _, _, _) = fixture_with_clock(30).await;
        let mut response = CapturedResponse::default();
        let request = ConnectionIndexRequest::new("HEAD", "/?token=wrong", "127.0.0.1:3080");
        assert!(
            !auth
                .authorize_index(&request, &mut response, false)
                .unwrap()
        );
        assert_eq!(response.status, Some(401));
        assert_eq!(response.body, None);
        assert_eq!(
            first_header(
                response
                    .headers
                    .as_ref()
                    .and_then(|headers| headers.get("content-type"))
            ),
            Some("text/plain; charset=utf-8")
        );

        let mut response = CapturedResponse::default();
        let request = ConnectionIndexRequest::new("GET", "/?token=wrong", "127.0.0.1:3080");
        assert!(
            !auth
                .authorize_index(&request, &mut response, false)
                .unwrap()
        );
        assert_eq!(
            response.body.as_deref(),
            Some("dsh web authentication required; reopen the URL printed by dsh web.\n")
        );
    }

    #[tokio::test]
    async fn sign_in_expires_all_but_sixteen_newest_other_authorities() {
        let (auth, _, _, time) = fixture_with_clock(30).await;
        let (previous, _) = exchange(&auth, "127.0.0.1:3080", false, None);
        let mut others = Vec::new();
        for index in 0..19 {
            time.fetch_add(1000, Ordering::SeqCst);
            others.push(exchange(&auth, &format!("127.0.0.1:{}", 40_000 + index), false, None).0);
        }
        time.fetch_add(1000, Ordering::SeqCst);
        let mut crowded_input: Vec<String> = vec!["theme=dark".to_owned()];
        crowded_input.extend(others.iter().rev().cloned());
        crowded_input.push(previous.clone());
        crowded_input.push("dsh-auth-fixture=signed".to_owned());
        crowded_input.push("flag".to_owned());
        let (_, response) = exchange(
            &auth,
            "127.0.0.1:3080",
            false,
            Some(crowded_input.join("; ")),
        );
        assert_eq!(response.set_cookies().len(), 4);
        let expired = |pair: &str| {
            format!(
                "{}=; Max-Age=0; Path=/; Expires=Thu, 01 Jan 1970 00:00:00 GMT; HttpOnly; SameSite=Strict",
                cookie_pair(pair).split_once('=').unwrap().0
            )
        };
        assert_eq!(response.set_cookies()[1], expired(&others[2]));
        assert_eq!(response.set_cookies()[2], expired(&others[1]));
        assert_eq!(response.set_cookies()[3], expired(&others[0]));
    }
}
