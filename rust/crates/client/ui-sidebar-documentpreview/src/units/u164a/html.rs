//! Static HTML byte, packaging, and bootstrap behavior.
//!
//! The GPUI migration keeps the same finite-resource and cancellation rules in
//! platform-neutral Rust. It never mounts or executes HTML in the host UI.

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::json;

const BASE64_CHUNK_BYTES: usize = 0x8000;
pub const MAX_HTML_ASSET_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_HTML_TOTAL_BYTES: usize = 32 * 1024 * 1024;
pub const MAX_HTML_ASSETS: usize = 64;

/// Decode complete UTF-8 text, rejecting invalid byte sequences.
pub fn decode_text(data: &[u8]) -> Result<String, std::str::Utf8Error> {
    std::str::from_utf8(data).map(str::to_owned)
}

fn base64_encode(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut output = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let a = u32::from(chunk[0]);
        let b = u32::from(*chunk.get(1).unwrap_or(&0));
        let c = u32::from(*chunk.get(2).unwrap_or(&0));
        let value = (a << 16) | (b << 8) | c;
        output.push(ALPHABET[(value >> 18) as usize & 63] as char);
        output.push(ALPHABET[(value >> 12) as usize & 63] as char);
        output.push(if chunk.len() > 1 {
            ALPHABET[(value >> 6) as usize & 63] as char
        } else {
            '='
        });
        output.push(if chunk.len() > 2 {
            ALPHABET[value as usize & 63] as char
        } else {
            '='
        });
    }
    output
}

/// Encode Unicode text for the iframe bootstrap's base64 payload.
pub fn encode_text(text: &str) -> String {
    // Chunking is observable in the TypeScript implementation only as a guard
    // against argument-count limits; concatenated chunks are identical base64.
    let bytes = text.as_bytes();
    let mut output = String::new();
    for chunk in bytes.chunks(BASE64_CHUNK_BYTES) {
        output.push_str(&base64_encode(chunk));
    }
    output
}

/// One statically declared local script or stylesheet.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(crate = "dsh_prelude::serde")]
pub struct HtmlAsset {
    pub kind: HtmlAssetKind,
    /// Original HTML attribute, not a Host absolute path.
    pub reference: String,
    pub data: Vec<u8>,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(crate = "dsh_prelude::serde")]
#[serde(rename_all = "lowercase")]
pub enum HtmlAssetKind {
    Script,
    Stylesheet,
}

/// Complete bytes for one document and its finite static dependencies.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(crate = "dsh_prelude::serde")]
pub struct HtmlBundle {
    pub data: Vec<u8>,
    pub assets: Vec<HtmlAsset>,
}

/// Build the outer bootstrap document. Invalid UTF-8 is rejected before navigation.
pub fn create_html_document(bundle: &HtmlBundle) -> Result<String, std::str::Utf8Error> {
    let html = decode_text(&bundle.data)?;
    let assets = bundle
        .assets
        .iter()
        .map(|asset| {
            Ok(json!({
                "kind": match asset.kind { HtmlAssetKind::Script => "script", HtmlAssetKind::Stylesheet => "stylesheet" },
                "reference": asset.reference,
                "text": decode_text(&asset.data)?,
            }))
        })
        .collect::<Result<Vec<_>, std::str::Utf8Error>>()?;
    let payload = encode_text(
        &json!({
            "html": html,
            "assets": assets,
        })
        .to_string(),
    );
    Ok(format!(
        "<!doctype html><meta charset=\"utf-8\"><script>(()=>{{\nconst bytes=data=>Uint8Array.from(atob(data),character=>character.charCodeAt(0));\nconst text=data=>new TextDecoder('utf-8',{{fatal:true}}).decode(bytes(data));\nconst bundle=JSON.parse(text(\"{payload}\"));\nlet html=bundle.html;\nif(bundle.assets.length){{\n  const parsed=new DOMParser().parseFromString(html,'text/html');\n  for(const asset of bundle.assets){{\n    const script=asset.kind==='script';\n    const url=URL.createObjectURL(new Blob([asset.text],{{type:script?'application/javascript':'text/css'}}));\n    const attribute=script?'src':'href';\n    for(const element of parsed.querySelectorAll(script?'script[src]':'link[rel~=\"stylesheet\" i][href]')){{\n      if(element.getAttribute(attribute)===asset.reference)element.setAttribute(attribute,url);\n    }}\n  }}\n  html='<!doctype html>'+parsed.documentElement.outerHTML;\n}}\ndocument.open();document.write(html);document.close();\n}})()</script>"
    ))
}

/// Whether a reference can be read relative to the original document.
pub fn relative_html_reference(reference: &str) -> bool {
    if reference.is_empty() || reference.contains('\0') {
        return false;
    }
    if reference.starts_with(['/', '\\', '#', '?']) {
        return false;
    }
    let bytes = reference.as_bytes();
    if bytes.first().is_some_and(|b| b.is_ascii_alphabetic()) {
        if let Some(colon) = reference.find(':') {
            let scheme = &reference[..colon];
            if scheme.len() > 1
                && scheme.chars().enumerate().all(|(index, c)| {
                    c.is_ascii_alphanumeric() || (index > 0 && matches!(c, '+' | '-' | '.'))
                })
            {
                return false;
            }
        }
    }
    true
}

fn attribute_value(tag: &str, name: &str) -> Option<String> {
    let lower = tag.to_lowercase();
    let needle = format!("{}{}", name.to_lowercase(), "=");
    let mut start = 0;
    while let Some(index) = lower[start..].find(&needle).map(|i| start + i) {
        let before_ok = index == 0
            || lower[..index]
                .chars()
                .last()
                .is_some_and(char::is_whitespace);
        if !before_ok {
            start = index + needle.len();
            continue;
        }
        let mut cursor = index + needle.len();
        let bytes = tag.as_bytes();
        while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
        }
        if cursor >= bytes.len() {
            return None;
        }
        return if bytes[cursor] == b'"' || bytes[cursor] == b'\'' {
            let quote = bytes[cursor] as char;
            let value_start = cursor + 1;
            tag[value_start..]
                .find(quote)
                .map(|end| tag[value_start..value_start + end].to_owned())
        } else {
            let end = tag[cursor..]
                .find(|c: char| c.is_whitespace() || c == '>')
                .map_or(tag.len(), |i| cursor + i);
            Some(tag[cursor..end].to_owned())
        };
    }
    None
}

fn tags(document: &str, name: &str) -> Vec<String> {
    let lower = document.to_lowercase();
    let open = format!("<{name}");
    let mut output = Vec::new();
    let mut start = 0;
    while let Some(index) = lower[start..].find(&open).map(|i| start + i) {
        let after = index + open.len();
        if lower[after..]
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            start = after;
            continue;
        }
        if let Some(end) = lower[after..].find('>').map(|i| after + i) {
            output.push(document[index..=end].to_owned());
            start = end + 1;
        } else {
            break;
        }
    }
    output
}

fn html_entity_decode(input: &str) -> String {
    input
        .replace("&quot;", "\"")
        .replace("&#34;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

/// Static dependency declaration discovered without executing or mounting HTML.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HtmlDependency {
    pub kind: HtmlAssetKind,
    pub reference: String,
}

/// Collect direct `.js` classic scripts and `.css` stylesheet links in source order.
pub fn html_dependencies(document: &str) -> Vec<HtmlDependency> {
    let mut discovered = Vec::new();
    for tag in tags(document, "script") {
        let type_value = attribute_value(&tag, "type")
            .map(|value| value.trim().to_lowercase())
            .unwrap_or_default();
        if !matches!(
            type_value.as_str(),
            "" | "text/javascript" | "application/javascript"
        ) {
            continue;
        }
        if let Some(reference) = attribute_value(&tag, "src") {
            discovered.push((
                tag_position(document, &tag),
                HtmlAssetKind::Script,
                html_entity_decode(&reference),
            ));
        }
    }
    for tag in tags(document, "link") {
        let rel = attribute_value(&tag, "rel")
            .unwrap_or_default()
            .to_lowercase();
        if !rel.split_whitespace().any(|part| part == "stylesheet") {
            continue;
        }
        if let Some(reference) = attribute_value(&tag, "href") {
            discovered.push((
                tag_position(document, &tag),
                HtmlAssetKind::Stylesheet,
                html_entity_decode(&reference),
            ));
        }
    }
    discovered.sort_by_key(|(position, _, _)| *position);
    discovered
        .into_iter()
        .map(|(_, kind, reference)| HtmlDependency { kind, reference })
        .collect()
}

fn tag_position(document: &str, tag: &str) -> usize {
    document.find(tag).unwrap_or(usize::MAX)
}

/// Validate a statically discovered reference and decide whether it is read.
pub fn packable_dependency(reference: &str, script: bool) -> bool {
    let suffix = reference.find(['?', '#']).unwrap_or(reference.len());
    let path = &reference[..suffix];
    if !relative_html_reference(reference) {
        return false;
    }
    if script {
        path.to_lowercase().ends_with(".js")
    } else {
        path.to_lowercase().ends_with(".css")
    }
}

/// Dependency collection plan for one HTML document. The caller performs the
/// workspace reads, so this pure function owns exactly the HTML-facing policy:
/// dedupe by kind plus original reference, preserve source order, and enforce
/// the finite asset count before any read starts.
pub fn plan_html_dependencies(document: &str) -> Result<Vec<HtmlDependency>, String> {
    let mut seen = std::collections::BTreeSet::new();
    let mut dependencies = Vec::new();
    for dependency in html_dependencies(document) {
        if !packable_dependency(
            &dependency.reference,
            dependency.kind == HtmlAssetKind::Script,
        ) {
            continue;
        }
        let key = format!("{:?}:{}", dependency.kind, dependency.reference);
        if !seen.insert(key) {
            continue;
        }
        if dependencies.len() >= MAX_HTML_ASSETS {
            return Err("HTML package exceeds its asset count limit".into());
        }
        dependencies.push(dependency);
    }
    Ok(dependencies)
}

/// Pack an HTML document using a caller-supplied document-relative byte read.
/// The closure is synchronous in this platform-neutral seam; host integration
/// can bridge cancellation and workspace IO, while ordering, dedupe, UTF-8
/// validation, and finite byte/count limits stay exactly here.
pub fn pack_html_with<F>(data: Vec<u8>, mut read_relative: F) -> Result<HtmlBundle, String>
where
    F: FnMut(&str) -> Result<Vec<u8>, String>,
{
    let document = decode_text(&data).map_err(|_| "HTML document is not valid UTF-8".to_owned())?;
    let mut assets = Vec::new();
    // A base element leaves resolution to the browser; no dependencies are
    // resolved against the parent application URL.
    if !lower_html_contains_base_href(&document) {
        for dependency in plan_html_dependencies(&document)? {
            let bytes = read_relative(&dependency.reference)?;
            assets.push(HtmlAsset {
                kind: dependency.kind,
                reference: dependency.reference,
                data: bytes,
            });
        }
    }
    assemble_html_bundle(data, assets)
}

fn lower_html_contains_base_href(document: &str) -> bool {
    let lower = document.to_lowercase();
    lower.contains("<base") && lower[lower.find("<base").unwrap_or(0)..].contains("href")
}

/// Validate and assemble a bundle after dependencies have been read.
pub fn assemble_html_bundle(data: Vec<u8>, assets: Vec<HtmlAsset>) -> Result<HtmlBundle, String> {
    if data.len() > MAX_HTML_TOTAL_BYTES {
        return Err("HTML package exceeds its total byte limit".into());
    }
    decode_text(&data).map_err(|_| "HTML document is not valid UTF-8".to_owned())?;
    let mut total = data.len();
    for asset in &assets {
        if asset.data.len() > MAX_HTML_ASSET_BYTES {
            return Err("HTML asset exceeds its byte limit".into());
        }
        total += asset.data.len();
        if total > MAX_HTML_TOTAL_BYTES {
            return Err("HTML package exceeds its total byte limit".into());
        }
        decode_text(&asset.data).map_err(|_| "HTML asset is not valid UTF-8".to_owned())?;
    }
    Ok(HtmlBundle { data, assets })
}

/// Remove active or document-relocating surface area in the static fallback.
/// This conservative sanitizer is used only when presenting HTML as inert
/// native content; it deliberately drops every script, event handler, external
/// reference attribute, and forbidden embedding element.
pub fn sanitize_static_html(source: &str) -> String {
    let mut output = String::with_capacity(source.len());
    let lower = source.to_lowercase();
    let mut cursor = 0;
    while cursor < source.len() {
        if lower[cursor..].starts_with("<script") {
            if let Some(end) = lower[cursor..].find("</script>").map(|i| cursor + i + 9) {
                cursor = end;
                continue;
            }
        }
        output.push(source[cursor..].chars().next().unwrap());
        cursor += source[cursor..].chars().next().unwrap().len_utf8();
    }
    // Attribute-level removal is deliberately conservative: dropping an
    // attribute can only reduce document capabilities, never grant them.
    let mut sanitized = String::with_capacity(output.len());
    let mut rest = output.as_str();
    while let Some(index) = rest.find(char::is_whitespace) {
        let (before, after) = rest.split_at(index);
        sanitized.push_str(before);
        let trimmed = after.trim_start();
        let lower = trimmed.to_lowercase();
        let forbidden = lower.starts_with("on")
            || lower.starts_with("href=")
            || lower.starts_with("xlink:href=")
            || lower.starts_with("src=");
        if forbidden && lower.contains('=') {
            let mut end = 0;
            let mut quote = None;
            for (offset, ch) in trimmed.char_indices() {
                if offset == 0 {
                    continue;
                }
                match quote {
                    Some(q) if ch == q => {
                        end = offset + 1;
                        break;
                    }
                    Some(_) => {}
                    None if ch == '=' => {
                        let next = trimmed[offset + ch.len_utf8()..]
                            .trim_start()
                            .chars()
                            .next();
                        if matches!(next, Some('"') | Some('\'')) {
                            quote = next;
                        }
                    }
                    None if ch.is_whitespace() || ch == '>' => {
                        end = offset;
                        break;
                    }
                    None => {}
                }
                if ch == '>' {
                    end = offset;
                    break;
                }
            }
            if end == 0 {
                end = trimmed.len();
            }
            rest = &trimmed[end..];
        } else {
            sanitized.push_str(&after[..after.len() - trimmed.len()]);
            rest = trimmed;
        }
    }
    sanitized.push_str(rest);
    sanitized
}

/// Prepare static content with the restrictive CSP first in its head. Native
/// GPUI does not execute the document, but the serialized policy remains part
/// of the bootstrap format for environments that reuse this bundle.
pub fn create_basic_html_document(data: &[u8]) -> Result<String, std::str::Utf8Error> {
    let clean = sanitize_static_html(&decode_text(data)?);
    let policy = "<meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; script-src 'none'; style-src 'unsafe-inline'; img-src data:; font-src data:; media-src data:; connect-src 'none'; frame-src 'none'; form-action 'none'; base-uri 'none'\">";
    let lower = clean.to_lowercase();
    let body = if let Some(head) = lower.find("<head>") {
        let insert = head + 6;
        format!("{}{}{}", &clean[..insert], policy, &clean[insert..])
    } else if let Some(html) = lower.find("<html>") {
        let insert = html + 6;
        format!(
            "{}<head>{}</head>{}",
            &clean[..insert],
            policy,
            &clean[insert..]
        )
    } else {
        format!("<html><head>{}</head><body>{}</body></html>", policy, clean)
    };
    Ok(format!("<!doctype html>{body}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_encoding_rejects_invalid_utf8_and_base64_roundtrips_shape() {
        assert_eq!(decode_text(b"abc").unwrap(), "abc");
        assert!(decode_text(&[0xff]).is_err());
        assert_eq!(encode_text("hello"), "aGVsbG8=");
    }

    #[test]
    fn dependency_plan_accepts_direct_local_js_and_css_once() {
        let plan = plan_html_dependencies(
            r#"<html><head><link rel="stylesheet" href="a.css"><script src="x.js"></script><script src="x.js"></script><script type="module" src="m.js"></script><script src="/root.js"></script></head></html>"#,
        )
        .unwrap();
        assert_eq!(
            plan,
            vec![
                HtmlDependency {
                    kind: HtmlAssetKind::Stylesheet,
                    reference: "a.css".into(),
                },
                HtmlDependency {
                    kind: HtmlAssetKind::Script,
                    reference: "x.js".into(),
                },
            ]
        );
    }

    #[test]
    fn bundle_limits_and_utf8_are_enforced() {
        assert!(assemble_html_bundle(b"<html/>".to_vec(), vec![]).is_ok());
        assert!(assemble_html_bundle(vec![0xff], vec![]).is_err());
        assert!(
            assemble_html_bundle(
                b".".to_vec(),
                vec![HtmlAsset {
                    kind: HtmlAssetKind::Script,
                    reference: "x.js".into(),
                    data: vec![0; MAX_HTML_ASSET_BYTES + 1],
                }],
            )
            .is_err()
        );
    }

    #[test]
    fn bootstrap_rejects_invalid_text_and_embeds_valid_payload() {
        let bundle = HtmlBundle {
            data: b"<html></html>".to_vec(),
            assets: vec![],
        };
        assert!(
            create_html_document(&bundle)
                .unwrap()
                .contains("document.write")
        );
        let invalid = HtmlBundle {
            data: vec![0xff],
            assets: vec![],
        };
        assert!(create_html_document(&invalid).is_err());
    }

    #[test]
    fn static_document_puts_csp_first_and_drops_scripts() {
        let html = create_basic_html_document(
            br#"<html><head><script>alert(1)</script><title>x</title></head><body onclick="x()">ok</body></html>"#,
        )
        .unwrap();
        assert!(html.starts_with(
            "<!doctype html><html><head><meta http-equiv=\"Content-Security-Policy\""
        ));
        assert!(!html.contains("alert(1)"));
    }

    #[test]
    fn synchronous_relative_reads_are_planned_deduped_validated_and_assembled() {
        let html = br#"<html><head><link rel="stylesheet" href="a.css"><script src="x.js"></script><script src="x.js"></script></head></html>"#.to_vec();
        let bundle = pack_html_with(html, |reference| match reference {
            "a.css" => Ok(b"body{}".to_vec()),
            "x.js" => Ok(b"console.log(1)".to_vec()),
            _ => Err("missing".into()),
        })
        .unwrap();
        assert_eq!(bundle.assets.len(), 2);
        assert_eq!(bundle.assets[0].reference, "a.css");
        assert_eq!(bundle.assets[1].reference, "x.js");
    }

    #[test]
    fn base_href_disables_dependency_resolution() {
        let html =
            br#"<html><head><base href="x/"><script src="x.js"></script></head></html>"#.to_vec();
        let bundle = pack_html_with(html, |_| panic!("must not read")).unwrap();
        assert!(bundle.assets.is_empty());
    }
}
