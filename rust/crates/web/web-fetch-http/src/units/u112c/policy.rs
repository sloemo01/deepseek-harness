use dsh_web_web::units::u109b::WebError;
use encoding_rs::{Encoding, UTF_8};
use reqwest::Url;
use std::borrow::Cow;

const MAX_URL: usize = 2048;

pub fn validate_url(input: &str) -> Result<Url, WebError> {
    if input.encode_utf16().count() > MAX_URL {
        return Err(WebError::new(
            "WEB_INVALID_URL",
            format!("URL exceeds the maximum length of {MAX_URL}"),
        ));
    }
    let url = Url::parse(input)
        .map_err(|_| WebError::new("WEB_INVALID_URL", format!("invalid URL: {input}")))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(WebError::new(
            "WEB_INVALID_URL",
            format!(
                "unsupported URL scheme \"{}:\" (only http and https are allowed)",
                url.scheme()
            ),
        ));
    }
    if !url.username().is_empty() || url.password().is_some_and(|password| !password.is_empty()) {
        return Err(WebError::new(
            "WEB_BLOCKED_URL",
            "credentials in URLs are not allowed",
        ));
    }
    Ok(url)
}

pub enum Charset {
    Lossy(&'static Encoding),
    MalformedUtf8,
}

pub fn content_type(header: Option<&str>) -> Result<(bool, Charset), WebError> {
    let mut values = header.unwrap_or_default().split(';');
    let mime = values
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    let html = matches!(mime.as_str(), "text/html" | "application/xhtml+xml");
    if !html
        && !mime.starts_with("text/")
        && !matches!(mime.as_str(), "application/json" | "application/xml")
        && !mime.ends_with("+json")
        && !mime.ends_with("+xml")
    {
        return Err(WebError::new(
            "WEB_UNSUPPORTED_CONTENT_TYPE",
            format!(
                "unsupported content type \"{}\"",
                header.unwrap_or("unknown")
            ),
        ));
    }
    let declared = values
        .filter_map(|part| part.split_once('='))
        .find(|(key, _)| key.trim().eq_ignore_ascii_case("charset"))
        .map_or("utf-8", |(_, value)| value.trim().trim_matches('"').trim());
    let charset = if let Some(encoding) = Encoding::for_label_no_replacement(declared.as_bytes()) {
        Charset::Lossy(encoding)
    } else if declared
        .split(|ch: char| ch == ',' || ch.is_whitespace())
        .any(|label| Encoding::for_label_no_replacement(label.as_bytes()) == Some(UTF_8))
    {
        Charset::MalformedUtf8
    } else {
        return Err(WebError::new(
            "WEB_UNSUPPORTED_CONTENT_TYPE",
            format!("unsupported charset \"{}\"", declared.to_ascii_lowercase()),
        ));
    };
    Ok((html, charset))
}

impl Charset {
    pub fn decode<'a>(&self, bytes: &'a [u8], truncated: bool) -> Result<Cow<'a, str>, WebError> {
        match self {
            Self::Lossy(encoding) => Ok(encoding.decode_with_bom_removal(bytes).0),
            Self::MalformedUtf8 => {
                let text = match std::str::from_utf8(bytes) {
                    Ok(text) => text,
                    Err(error) if truncated && error.error_len().is_none() => {
                        std::str::from_utf8(&bytes[..error.valid_up_to()])
                            .expect("valid UTF-8 prefix")
                    }
                    Err(_) => {
                        return Err(WebError::new(
                            "WEB_UNSUPPORTED_CONTENT_TYPE",
                            "response body is not valid UTF-8 for the malformed charset declaration",
                        ));
                    }
                };
                Ok(Cow::Borrowed(text.strip_prefix('\u{feff}').unwrap_or(text)))
            }
        }
    }
}

pub fn truncate(text: &str, max_units: usize) -> (String, bool) {
    let prefix = text
        .encode_utf16()
        .take(max_units.saturating_add(1))
        .collect::<Vec<_>>();
    if prefix.len() > max_units {
        (String::from_utf16_lossy(&prefix[..max_units]), true)
    } else {
        (text.to_owned(), false)
    }
}
