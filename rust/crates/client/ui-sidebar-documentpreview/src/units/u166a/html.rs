//! Static HTML byte handling, bootstrap serialization, and dependency packing.
//!
//! The packer is framework-free and security-sensitive: it discovers references
//! without ever mounting document markup. Native hosts supply the file reader;
//! no callback or message channel is exposed to preview content.

use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use dsh_prelude::async_trait;
use dsh_prelude::serde::Serialize;

use crate::units::u164a::model::DocumentFileBytes;
use crate::units::u166a::workspace::{decode_uri_component, host_file_of, session_file_address};

/// Strict UTF-8 decoding of complete document bytes.
pub fn decode_text(data: &[u8]) -> Result<String, std::str::Utf8Error> {
    std::str::from_utf8(data).map(str::to_owned)
}

const BASE64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Canonical padded base64 of UTF-8 text. This is the same byte sequence the
/// browser implementation forms with chunked `btoa`; chunking affects only
/// memory pressure, not output.
pub fn encode_text(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let a = chunk[0];
        let b = chunk.get(1).copied().unwrap_or(0);
        let c = chunk.get(2).copied().unwrap_or(0);
        out.push(BASE64[(a >> 2) as usize] as char);
        out.push(BASE64[(((a & 0x03) << 4) | (b >> 4)) as usize] as char);
        if chunk.len() > 1 {
            out.push(BASE64[(((b & 0x0f) << 2) | (c >> 6)) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(BASE64[(c & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

/// Decode canonical or unpadded base64 used by bundled PDF resources.
pub fn decode_base64(data: &str) -> Result<Vec<u8>, String> {
    let mut values = Vec::with_capacity(data.len());
    for byte in data.bytes() {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => 64,
            b'\r' | b'\n' | b'\t' | b' ' => continue,
            _ => return Err("invalid base64".into()),
        };
        values.push(value);
    }
    let mut out = Vec::new();
    for chunk in values.chunks(4) {
        if chunk.len() < 2 {
            return Err("invalid base64 length".into());
        }
        let a = chunk[0];
        let b = chunk[1];
        if a == 64 || b == 64 {
            return Err("invalid base64 padding".into());
        }
        out.push((a << 2) | (b >> 4));
        if chunk.get(2).is_some_and(|v| *v != 64) {
            let c = chunk[2];
            out.push(((b & 0x0f) << 4) | (c >> 2));
            if chunk.get(3).is_some_and(|v| *v != 64) {
                let d = chunk[3];
                out.push(((c & 0x03) << 6) | d);
            }
        }
    }
    Ok(out)
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum HtmlAssetKind {
    Script,
    Stylesheet,
}

impl HtmlAssetKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Script => "script",
            Self::Stylesheet => "stylesheet",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HtmlAsset {
    pub kind: HtmlAssetKind,
    pub reference: String,
    pub data: Vec<u8>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct HtmlBundle {
    pub data: Vec<u8>,
    pub assets: Vec<HtmlAsset>,
}

#[derive(Serialize)]
struct BootstrapAsset<'a> {
    kind: &'a str,
    reference: &'a str,
    text: &'a str,
}

#[derive(Serialize)]
struct BootstrapPayload<'a> {
    html: &'a str,
    assets: Vec<BootstrapAsset<'a>>,
}

/// Build the exact outer iframe bootstrap document. The payload is base64 data,
/// never interpolated markup, so `</script>` inside a document cannot terminate
/// the bootstrap script.
pub fn create_html_document(bundle: &HtmlBundle) -> Result<String, std::str::Utf8Error> {
    let html = decode_text(&bundle.data)?;
    let mut decoded = Vec::with_capacity(bundle.assets.len());
    for asset in &bundle.assets {
        decoded.push(decode_text(&asset.data)?);
    }
    let assets: Vec<BootstrapAsset<'_>> = bundle
        .assets
        .iter()
        .zip(decoded.iter())
        .map(|(asset, text)| BootstrapAsset {
            kind: asset.kind.as_str(),
            reference: &asset.reference,
            text,
        })
        .collect();
    let payload = encode_text(
        &dsh_prelude::serde_json::to_string(&BootstrapPayload {
            html: &html,
            assets,
        })
        .expect("serializing string payload cannot fail"),
    );
    Ok(format!(
        "<!doctype html><meta charset=\"utf-8\"><script>(()=>{{\nconst bytes=data=>Uint8Array.from(atob(data),character=>character.charCodeAt(0));\nconst text=data=>new TextDecoder('utf-8',{{fatal:true}}).decode(bytes(data));\nconst bundle=JSON.parse(text(\"{payload}\"));\nlet html=bundle.html;\nif(bundle.assets.length){{\n  const parsed=new DOMParser().parseFromString(html,'text/html');\n  for(const asset of bundle.assets){{\n    const script=asset.kind==='script';\n    const url=URL.createObjectURL(new Blob([asset.text],{{type:script?'application/javascript':'text/css'}}));\n    const attribute=script?'src':'href';\n    for(const element of parsed.querySelectorAll(script?'script[src]':'link[rel~=\"stylesheet\" i][href]')){{\n      if(element.getAttribute(attribute)===asset.reference)element.setAttribute(attribute,url);\n    }}\n  }}\n  html='<!doctype html>'+parsed.documentElement.outerHTML;\n}}\ndocument.open();document.write(html);document.close();\n}})()</script>"
    ))
}

/// Shared restrictive CSP for static document preview content.
pub const HTML_PREVIEW_CSP: &str = "default-src 'none'; script-src 'none'; style-src 'unsafe-inline'; img-src data:; font-src data:; media-src data:; connect-src 'none'; frame-src 'none'; form-action 'none'; base-uri 'none'";

/// Cooperative cancellation façade replacing AbortSignal in platform-neutral Rust.
#[derive(Clone, Default)]
pub struct Cancellation {
    aborted: Arc<AtomicBool>,
}

impl Cancellation {
    pub fn abort(&self) {
        self.aborted.store(true, Ordering::SeqCst);
    }
    pub fn aborted(&self) -> bool {
        self.aborted.load(Ordering::SeqCst)
    }
    pub fn throw_if_aborted(&self) -> Result<(), HtmlPackFailure> {
        if self.aborted() {
            Err(HtmlPackFailure::Aborted)
        } else {
            Ok(())
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum HtmlPackFailure {
    Aborted,
    InvalidUtf8,
    TotalBytes,
    AssetBytes,
    AssetCount,
    Read(String),
}

impl std::fmt::Display for HtmlPackFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Aborted => write!(f, "HTML packing cancelled"),
            Self::InvalidUtf8 => write!(f, "HTML package contains malformed UTF-8"),
            Self::TotalBytes => write!(f, "HTML package exceeds its total byte limit"),
            Self::AssetBytes => write!(f, "HTML asset exceeds its byte limit"),
            Self::AssetCount => write!(f, "HTML package exceeds its asset count limit"),
            Self::Read(message) => write!(f, "{message}"),
        }
    }
}

impl std::error::Error for HtmlPackFailure {}

/// Workspace-scoped dependency reader supplied by the owning remote/resources lane.
#[async_trait]
pub trait HtmlRelativeReader {
    async fn read_relative(
        &mut self,
        reference: &str,
        cancellation: Cancellation,
    ) -> Result<DocumentFileBytes, String>;
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HtmlReference {
    pub kind: HtmlAssetKind,
    pub reference: String,
}

fn decode_entities(input: &str) -> String {
    let mut out = String::new();
    let mut rest = input;
    while let Some(pos) = rest.find('&') {
        out.push_str(&rest[..pos]);
        let after = &rest[pos + 1..];
        let Some(end) = after.find(';') else {
            out.push('&');
            rest = after;
            continue;
        };
        let entity = &after[..end];
        let decoded = match entity {
            "amp" => Some("&".to_owned()),
            "lt" => Some("<".to_owned()),
            "gt" => Some(">".to_owned()),
            "quot" => Some("\"".to_owned()),
            "apos" | "#39" => Some("'".to_owned()),
            _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                u32::from_str_radix(&entity[2..], 16)
                    .ok()
                    .and_then(char::from_u32)
                    .map(|c| c.to_string())
            }
            _ if entity.starts_with('#') => entity[1..]
                .parse::<u32>()
                .ok()
                .and_then(char::from_u32)
                .map(|c| c.to_string()),
            _ => None,
        };
        if let Some(decoded) = decoded {
            out.push_str(&decoded);
            rest = &after[end + 1..];
        } else {
            out.push('&');
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

fn parse_attributes(tag: &str) -> Vec<(String, String)> {
    let mut attrs = Vec::new();
    let bytes = tag.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        while index < bytes.len() && bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        let start = index;
        while index < bytes.len()
            && !bytes[index].is_ascii_whitespace()
            && bytes[index] != b'='
            && bytes[index] != b'/'
        {
            index += 1;
        }
        if start == index {
            index += 1;
            continue;
        }
        let name = tag[start..index].to_ascii_lowercase();
        while index < bytes.len() && bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        let mut value = String::new();
        if index < bytes.len() && bytes[index] == b'=' {
            index += 1;
            while index < bytes.len() && bytes[index].is_ascii_whitespace() {
                index += 1;
            }
            if index < bytes.len() && (bytes[index] == b'"' || bytes[index] == b'\'') {
                let quote = bytes[index];
                index += 1;
                let value_start = index;
                while index < bytes.len() && bytes[index] != quote {
                    index += 1;
                }
                value = decode_entities(&tag[value_start..index]);
                index = (index + 1).min(bytes.len());
            } else {
                let value_start = index;
                while index < bytes.len() && !bytes[index].is_ascii_whitespace() {
                    index += 1;
                }
                value = decode_entities(&tag[value_start..index]);
            }
        }
        attrs.push((name, value));
    }
    attrs
}

/// Discover direct classic script and stylesheet references in document order
/// without creating document elements. Comments and raw script/stylesheet text
/// are not markup.
pub fn html_asset_references(source: &str) -> (bool, Vec<HtmlReference>) {
    let bytes = source.as_bytes();
    let mut index = 0;
    let mut has_base = false;
    let mut references = Vec::new();
    while index < bytes.len() {
        if source[index..].starts_with("<!--") {
            let end = source[index + 4..]
                .find("-->")
                .map_or(bytes.len(), |pos| index + 4 + pos + 3);
            index = end;
            continue;
        }
        if bytes[index] != b'<' {
            index += 1;
            continue;
        }
        if index + 1 < bytes.len() && matches!(bytes[index + 1], b'!' | b'?' | b'/') {
            index += 1;
            continue;
        }
        let name_start = index + 1;
        let mut name_end = name_start;
        while name_end < bytes.len()
            && !bytes[name_end].is_ascii_whitespace()
            && bytes[name_end] != b'>'
            && bytes[name_end] != b'/'
        {
            name_end += 1;
        }
        if name_end == name_start {
            index += 1;
            continue;
        }
        let name = source[name_start..name_end].to_ascii_lowercase();
        let mut close = name_end;
        let mut quote = None;
        while close < bytes.len() {
            let byte = bytes[close];
            if let Some(active) = quote {
                if byte == active {
                    quote = None;
                }
            } else if byte == b'"' || byte == b'\'' {
                quote = Some(byte);
            } else if byte == b'>' {
                break;
            }
            close += 1;
        }
        if close >= bytes.len() {
            break;
        }
        let inner = &source[name_end..close];
        let attrs = parse_attributes(inner);
        if name == "base" && attrs.iter().any(|(key, _)| key == "href") {
            has_base = true;
        }
        if name == "script" || name == "link" {
            let get = |key: &str| {
                attrs
                    .iter()
                    .find(|(name, _)| name == key)
                    .map(|(_, value)| value.as_str())
            };
            if name == "script" {
                let type_value = get("type").unwrap_or("").trim().to_ascii_lowercase();
                if matches!(
                    type_value.as_str(),
                    "" | "text/javascript" | "application/javascript"
                ) {
                    if let Some(reference) = get("src") {
                        references.push((HtmlAssetKind::Script, reference.to_owned()));
                    }
                }
            } else {
                let stylesheet = get("rel")
                    .unwrap_or("")
                    .to_ascii_lowercase()
                    .split_whitespace()
                    .any(|token| token == "stylesheet");
                if stylesheet {
                    if let Some(reference) = get("href") {
                        references.push((HtmlAssetKind::Stylesheet, reference.to_owned()));
                    }
                }
            }
        }
        index = close + 1;
        // Script and stylesheet contents are raw text in HTML. Skip them so a
        // textual `<script>` inside one is not treated as another element.
        if matches!(name.as_str(), "script" | "style" | "title" | "textarea")
            && !inner.trim_end().ends_with('/')
        {
            let close_tag = format!("</{name}");
            if let Some(position) = source[index..].to_ascii_lowercase().find(&close_tag) {
                index += position;
            } else {
                break;
            }
        }
    }
    (
        has_base,
        references
            .into_iter()
            .map(|(kind, reference)| HtmlReference { kind, reference })
            .collect(),
    )
}

fn relative(reference: &str) -> bool {
    if reference.is_empty() || reference.contains('\0') {
        return false;
    }
    let first = reference.chars().next().unwrap();
    if matches!(first, '/' | '\\' | '#' | '?') {
        return false;
    }
    if let Some(colon) = reference.find(':') {
        let scheme = &reference[..colon];
        let mut chars = scheme.chars();
        if chars.next().is_some_and(|c| c.is_ascii_alphabetic())
            && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'))
        {
            return false;
        }
    }
    true
}

/// Declared remote failure details needed by dependency membership tracking.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HtmlRemoteFailure {
    pub message: String,
    pub path: Option<String>,
}

/// Host adapter preserving Session and path authority for relative reads.
#[async_trait]
pub trait HtmlRelatedReader {
    async fn read_related(
        &mut self,
        address: &str,
        relative_path: &str,
        cancellation: Cancellation,
    ) -> Result<DocumentFileBytes, HtmlRemoteFailure>;
}

/// One relative HTML dependency read. Query/fragment are stripped before one
/// decode; schemes, absolute paths, NUL and backslashes are rejected before any
/// Host call. Success and declared failure paths both become exact file-resource
/// membership addresses using the Session authority in the root address.
pub async fn read_html_relative<R: HtmlRelatedReader>(
    reader: &mut R,
    root_address: &str,
    reference: &str,
    lifetime: Cancellation,
    operation: Cancellation,
    add_resource: &mut dyn FnMut(String),
) -> Result<DocumentFileBytes, String> {
    let suffix = reference.find(['?', '#']).unwrap_or(reference.len());
    let path = decode_uri_component(&reference[..suffix])
        .map_err(|_| "HTML dependency must use a relative file path".to_owned())?;
    let invalid_scheme = path
        .find(':')
        .map(|colon| {
            let mut chars = path[..colon].chars();
            chars.next().is_some_and(|c| c.is_ascii_alphabetic())
                && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'))
        })
        .unwrap_or(false);
    if path.is_empty()
        || invalid_scheme
        || path.starts_with(['/', '\\'])
        || path.contains('\0')
        || path.contains('\\')
    {
        return Err("HTML dependency must use a relative file path".into());
    }
    lifetime
        .throw_if_aborted()
        .map_err(|_| "HTML packing cancelled".to_owned())?;
    operation
        .throw_if_aborted()
        .map_err(|_| "HTML packing cancelled".to_owned())?;
    let file = host_file_of(root_address)?;
    let combined = operation.clone();
    let result = reader.read_related(root_address, &path, combined).await;
    lifetime
        .throw_if_aborted()
        .map_err(|_| "HTML packing cancelled".to_owned())?;
    operation
        .throw_if_aborted()
        .map_err(|_| "HTML packing cancelled".to_owned())?;
    match result {
        Ok(value) => {
            add_resource(session_file_address(&file.session_id, &value.absolute_path));
            Ok(value)
        }
        Err(failure) => {
            if let Some(path) = failure.path {
                add_resource(session_file_address(&file.session_id, &path));
            }
            Err(failure.message)
        }
    }
}

pub const MAX_ASSET_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_TOTAL_BYTES: usize = 32 * 1024 * 1024;
pub const MAX_ASSETS: usize = 64;

/// Collect finite static dependencies with the oracle's byte/count limits,
/// ordering, deduplication, cancellation, and all-or-nothing error behavior.
pub async fn pack_html<R: HtmlRelativeReader>(
    data: Vec<u8>,
    reader: &mut R,
    cancellation: Cancellation,
) -> Result<HtmlBundle, HtmlPackFailure> {
    cancellation.throw_if_aborted()?;
    let mut total = data.len();
    if total > MAX_TOTAL_BYTES {
        return Err(HtmlPackFailure::TotalBytes);
    }
    let source = decode_text(&data).map_err(|_| HtmlPackFailure::InvalidUtf8)?;
    let (has_base, discovered) = html_asset_references(&source);
    if has_base {
        return Ok(HtmlBundle {
            data,
            assets: Vec::new(),
        });
    }
    let mut assets = Vec::new();
    let mut seen = HashSet::new();
    for element in discovered {
        let suffix = element
            .reference
            .find(['?', '#'])
            .unwrap_or(element.reference.len());
        let path = &element.reference[..suffix];
        let extension_match = match element.kind {
            HtmlAssetKind::Script => path.to_ascii_lowercase().ends_with(".js"),
            HtmlAssetKind::Stylesheet => path.to_ascii_lowercase().ends_with(".css"),
        };
        if !relative(&element.reference) || !extension_match {
            continue;
        }
        let key = (element.kind, element.reference.clone());
        if seen.contains(&key) {
            continue;
        }
        if assets.len() >= MAX_ASSETS {
            return Err(HtmlPackFailure::AssetCount);
        }
        cancellation.throw_if_aborted()?;
        let asset = reader
            .read_relative(&element.reference, cancellation.clone())
            .await
            .map_err(HtmlPackFailure::Read)?;
        cancellation.throw_if_aborted()?;
        let size = asset.data.len();
        if size > MAX_ASSET_BYTES {
            return Err(HtmlPackFailure::AssetBytes);
        }
        total += size;
        if total > MAX_TOTAL_BYTES {
            return Err(HtmlPackFailure::TotalBytes);
        }
        decode_text(&asset.data).map_err(|_| HtmlPackFailure::InvalidUtf8)?;
        seen.insert(key);
        assets.push(HtmlAsset {
            kind: element.kind,
            reference: element.reference,
            data: asset.data,
        });
    }
    Ok(HtmlBundle { data, assets })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_round_trips_large_unicode_text() {
        let source = format!("{}雪", "0123456789abcdef".repeat(16_384));
        assert_eq!(
            decode_text(&decode_base64(&encode_text(&source)).unwrap()).unwrap(),
            source
        );
        assert_eq!(encode_text("foo"), "Zm9v");
    }

    #[test]
    fn bootstrap_contains_one_script_tag_and_no_document_text() {
        let source = "<!doctype html><html><body>你好<script>window.value=\"</script>\"</script></body></html>";
        let html = create_html_document(&HtmlBundle {
            data: source.as_bytes().to_vec(),
            assets: vec![],
        })
        .unwrap();
        assert_eq!(html.matches("</script>").count(), 1);
        assert!(!html.contains('你'));
        assert!(html.contains("document.open();document.write(html);document.close();"));
    }

    #[test]
    fn discovery_uses_document_order_and_html_decoded_attributes() {
        let source = "<link rel=\"stylesheet\" href=\"./main.css\"><script src=\"./main.js\"></script><script defer src=\"./main.js\"></script><!-- <script src=\"comment.js\"></script> --><script type=\"module\" src=\"module.js\"></script><link rel=\"STYLESHEET\" href=\"main.css?v=1&amp;x=2\">";
        let (base, refs) = html_asset_references(source);
        assert!(!base);
        assert_eq!(
            refs,
            vec![
                HtmlReference {
                    kind: HtmlAssetKind::Stylesheet,
                    reference: "./main.css".into()
                },
                HtmlReference {
                    kind: HtmlAssetKind::Script,
                    reference: "./main.js".into()
                },
                HtmlReference {
                    kind: HtmlAssetKind::Script,
                    reference: "./main.js".into()
                },
                HtmlReference {
                    kind: HtmlAssetKind::Stylesheet,
                    reference: "main.css?v=1&x=2".into()
                },
            ]
        );
    }

    struct Reader(Vec<u8>);
    #[async_trait]
    impl HtmlRelativeReader for Reader {
        async fn read_relative(
            &mut self,
            _reference: &str,
            _cancellation: Cancellation,
        ) -> Result<DocumentFileBytes, String> {
            Ok(DocumentFileBytes {
                absolute_path: "/workspace/asset".into(),
                version: "v1".into(),
                data: self.0.clone(),
            })
        }
    }

    #[tokio::test]
    async fn packing_deduplicates_and_limits_assets() {
        let source = "<link rel=\"stylesheet\" href=\"./main.css\"><script src=\"./main.js\"></script><script defer src=\"./main.js\"></script>";
        let mut reader = Reader(b"/* ok */".to_vec());
        let bundle = pack_html(
            source.as_bytes().to_vec(),
            &mut reader,
            Cancellation::default(),
        )
        .await
        .unwrap();
        assert_eq!(
            bundle
                .assets
                .iter()
                .map(|asset| (asset.kind, asset.reference.as_str()))
                .collect::<Vec<_>>(),
            vec![
                (HtmlAssetKind::Stylesheet, "./main.css"),
                (HtmlAssetKind::Script, "./main.js")
            ]
        );
    }

    #[tokio::test]
    async fn base_href_leaves_browser_resolution_untouched() {
        let source = "<base href=\"./assets/\"><script src=\"./main.js\"></script>";
        let mut reader = Reader(Vec::new());
        let bundle = pack_html(
            source.as_bytes().to_vec(),
            &mut reader,
            Cancellation::default(),
        )
        .await
        .unwrap();
        assert!(bundle.assets.is_empty());
    }
}
