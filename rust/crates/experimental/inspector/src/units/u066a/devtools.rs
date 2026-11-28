//! Source-level adapters for the pinned Chrome DevTools frontend.

use std::path::{Path, PathBuf};

/// Fixed npm source snapshot on the Chromium 150 branch's ancestry.
pub const DEVTOOLS_NPM_VERSION: &str = "1.0.1638082";
/// Upstream commit recorded by that npm release.
pub const DEVTOOLS_SOURCE_REVISION: &str = "0e1186138ed519d9659c1874bf6375eca4483c72";

/// Exact browser bootstrap script deployed beside the frontend entry.
pub const CONNECT_SCRIPT: &str = r#"/** Select the authenticated Inspector connection relative to this deployed frontend entry. */
const entry = new URL(window.location.href)
if (entry.searchParams.get('disableLocaleInfoBar') === 'true') {
  window.localStorage.setItem('disable-locale-info-bar', 'true')
}
if (!entry.searchParams.has('ws') && !entry.searchParams.has('wss')) {
  const endpoint = new URL('cdp', entry)
  for (const sourceId of entry.searchParams.getAll('clientSourceId')) endpoint.searchParams.append('clientSourceId', sourceId)
  entry.searchParams.set(entry.protocol === 'https:' ? 'wss' : 'ws', endpoint.host + endpoint.pathname + endpoint.search)
}
if (!entry.searchParams.has('panel')) entry.searchParams.set('panel', 'console')
window.history.replaceState(window.history.state, '', entry)
"#;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Edit {
    pub start: usize,
    pub end: usize,
    pub text: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FrontendImage {
    pub source: PathBuf,
    pub name: String,
}

/// Enumerate icons in the flattened layout used by DevTools.
pub async fn frontend_images(front_end: impl AsRef<Path>) -> Result<Vec<FrontendImage>, String> {
    let front_end = front_end.as_ref();
    let mut files = Vec::new();
    for dir in [front_end.join("Images"), front_end.join("Images/src")] {
        let mut entries = dsh_prelude::tokio::fs::read_dir(&dir)
            .await
            .map_err(|error| format!("failed to read {}: {error}", dir.display()))?;
        while let Some(entry) = entries
            .next_entry()
            .await
            .map_err(|error| format!("failed to read {}: {error}", dir.display()))?
        {
            let name = entry.file_name().to_string_lossy().into_owned();
            let lowercase = name.to_ascii_lowercase();
            let image = lowercase.ends_with(".svg")
                || lowercase.ends_with(".png")
                || lowercase.ends_with(".avif")
                || lowercase.ends_with(".gif")
                || lowercase.ends_with(".webp")
                || lowercase.ends_with(".jpg")
                || lowercase.ends_with(".jpeg");
            if entry
                .file_type()
                .await
                .map_err(|error| format!("failed to stat {}: {error}", entry.path().display()))?
                .is_file()
                && image
            {
                files.push(FrontendImage {
                    source: entry.path(),
                    name,
                });
            }
        }
    }
    let mut names = std::collections::HashSet::new();
    if !files.iter().all(|file| names.insert(file.name.clone())) {
        return Err("DevTools flattened image filenames collide".to_owned());
    }
    files.sort_by(|left, right| left.name.cmp(&right.name));
    Ok(files)
}

/// Generate the stylesheet-backed icon module from the npm package's image files.
pub fn images_module(images: &[FrontendImage]) -> String {
    let body = images.iter().map(|image| {
        let stem = image.name.rsplit_once('.').map_or(image.name.as_str(), |(stem, _)| stem);
        let property = serde_json::to_string(&format!("--image-file-{stem}")).expect("string serialization is infallible");
        let url = serde_json::to_string(&format!("Images/{}", image.name)).expect("string serialization is infallible");
        format!("style.setProperty({property}, 'url(\"' + new URL({url}, document.baseURI).href + '\")');")
    }).collect::<Vec<_>>().join("\n");
    format!(
        "const sheet = new CSSStyleSheet(); sheet.replaceSync(\":root {{}}\");\nconst style = sheet.cssRules[0].style;\n{body}\ndocument.adoptedStyleSheets = [...document.adoptedStyleSheets, sheet];"
    )
}

/// Preserve original module-relative resource URLs after bundling into chunks.
pub fn restore_module_urls(path: &str, source: &str) -> Result<String, String> {
    if !source.contains("import.meta") {
        return Ok(source.to_owned());
    }
    let js_path = path
        .strip_suffix(".ts")
        .map_or_else(|| path.to_owned(), |stem| format!("{stem}.js"));
    let base = "(typeof document !== \"undefined\" ? document.baseURI : new URL(\"../../\", self.location.href).href)";
    let module_url = format!(
        "new URL({}, {base}).href",
        serde_json::to_string(&js_path).expect("string serialization is infallible")
    );
    let mut edits = Vec::new();
    let bytes = source.as_bytes();
    let mut index = 0usize;
    let mut previous_significant: Option<u8> = None;
    while index < bytes.len() {
        match bytes[index] {
            b'/' if bytes.get(index + 1) == Some(&b'/') => {
                index = scan_line_comment(bytes, index + 2);
                continue;
            }
            b'/' if bytes.get(index + 1) == Some(&b'*') => {
                index = scan_block_comment(bytes, index + 2);
                continue;
            }
            b'\'' | b'"' => {
                index = scan_quoted(bytes, index, bytes[index]);
                continue;
            }
            b'`' => {
                index = scan_template(bytes, index);
                continue;
            }
            b'/' if regex_can_start(previous_significant) => {
                index = scan_regex(bytes, index);
                continue;
            }
            _ => {}
        }
        if source[index..].starts_with("import.meta.url") && identifier_boundary(bytes, index + 15)
        {
            edits.push(Edit {
                start: index,
                end: index + 15,
                text: format!("({module_url})"),
            });
            index += 15;
            previous_significant = Some(b'x');
            continue;
        }
        if source[index..].starts_with("import.meta.resolve")
            && identifier_boundary(bytes, index + 19)
        {
            let mut cursor = index + 19;
            while bytes
                .get(cursor)
                .is_some_and(|byte| byte.is_ascii_whitespace())
            {
                cursor += 1;
            }
            if bytes.get(cursor) == Some(&b'(') {
                let (argument, end) = scan_call_argument(source, cursor);
                let Some(argument) = argument else {
                    return Err(format!(
                        "DevTools {path}: import.meta.resolve must have one argument"
                    ));
                };
                edits.push(Edit {
                    start: index,
                    end,
                    text: format!("new URL({argument}, {module_url}).href"),
                });
                index = end;
                previous_significant = Some(b'x');
                continue;
            }
        }
        if !bytes[index].is_ascii_whitespace() {
            previous_significant = Some(bytes[index]);
        }
        index += 1;
    }
    Ok(apply_edits(source, edits))
}

/// Set the existing Host CPU profiler as Performance's recording target.
pub fn configure_host_performance_source(path: &str, source: &str) -> Result<String, String> {
    if path != "panels/timeline/TimelinePanel.ts" {
        return Ok(source.to_owned());
    }
    let first = replace_once(
        source,
        "#isNode = Root.Runtime.Runtime.isNode();",
        "#isNode = true;",
        path,
    )?;
    replace_once(
        &first,
        "SDK.TargetManager.TargetManager.instance().targets().find(target => target.type() === SDK.Target.Type.NODE)",
        "SDK.TargetManager.TargetManager.instance().primaryPageTarget()",
        path,
    )
}

/// Compile a stylesheet into the text module consumed by DevTools StyleSheet APIs.
pub fn css_text_module(source: &str) -> String {
    format!(
        "export default {};",
        serde_json::to_string(source).expect("string serialization is infallible")
    )
}

/// Select the standalone browser branch of legacy CodeMirror UMD wrappers.
pub fn configure_code_mirror_browser(path: &str, source: &str) -> String {
    if !path.starts_with("third_party/codemirror/package/") || !path.ends_with(".mjs") {
        return source.to_owned();
    }
    source.replace(
        "typeof exports == \"object\" && typeof module == \"object\"",
        "false",
    )
}

pub fn replace_once(source: &str, before: &str, after: &str, path: &str) -> Result<String, String> {
    if source.matches(before).count() != 1 {
        return Err(format!(
            "DevTools {path}: expected source expression changed: {before}"
        ));
    }
    Ok(source.replacen(before, after, 1))
}

pub fn apply_edits(source: &str, mut edits: Vec<Edit>) -> String {
    edits.sort_by(|left, right| right.start.cmp(&left.start));
    let mut output = source.to_owned();
    for edit in edits {
        output.replace_range(edit.start..edit.end, &edit.text);
    }
    output
}

fn scan_line_comment(bytes: &[u8], mut index: usize) -> usize {
    while index < bytes.len() && bytes[index] != b'\n' {
        index += 1;
    }
    index
}

fn scan_block_comment(bytes: &[u8], mut index: usize) -> usize {
    while index + 1 < bytes.len() {
        if bytes[index] == b'*' && bytes[index + 1] == b'/' {
            return index + 2;
        }
        index += 1;
    }
    bytes.len()
}

fn scan_quoted(bytes: &[u8], mut index: usize, quote: u8) -> usize {
    index += 1;
    while index < bytes.len() {
        if bytes[index] == b'\\' {
            index += 2;
            continue;
        }
        if bytes[index] == quote {
            return index + 1;
        }
        index += 1;
    }
    bytes.len()
}

fn scan_template(bytes: &[u8], mut index: usize) -> usize {
    index += 1;
    let mut interpolation_depth = 0usize;
    while index < bytes.len() {
        match bytes[index] {
            b'\\' => index += 2,
            b'`' if interpolation_depth == 0 => return index + 1,
            b'$' if bytes.get(index + 1) == Some(&b'{') => {
                interpolation_depth += 1;
                index += 2;
            }
            b'}' if interpolation_depth > 0 => {
                interpolation_depth -= 1;
                index += 1;
            }
            _ => index += 1,
        }
    }
    bytes.len()
}

fn scan_regex(bytes: &[u8], mut index: usize) -> usize {
    index += 1;
    let mut class = false;
    while index < bytes.len() {
        match bytes[index] {
            b'\\' => index += 2,
            b'[' => {
                class = true;
                index += 1;
            }
            b']' => {
                class = false;
                index += 1;
            }
            b'/' if !class => {
                index += 1;
                while bytes
                    .get(index)
                    .is_some_and(|byte| byte.is_ascii_alphabetic())
                {
                    index += 1;
                }
                return index;
            }
            _ => index += 1,
        }
    }
    bytes.len()
}

fn regex_can_start(previous: Option<u8>) -> bool {
    match previous {
        None => true,
        Some(byte) => matches!(
            byte,
            b'=' | b'('
                | b'{'
                | b'['
                | b','
                | b';'
                | b':'
                | b'!'
                | b'&'
                | b'|'
                | b'?'
                | b'+'
                | b'-'
                | b'*'
                | b'~'
                | b'^'
                | b'<'
                | b'>'
        ),
    }
}

fn identifier_boundary(bytes: &[u8], index: usize) -> bool {
    bytes
        .get(index)
        .is_none_or(|byte| !byte.is_ascii_alphanumeric() && *byte != b'_' && *byte != b'$')
}

/// Scan a call's argument list and return exactly one argument source, allowing one trailing comma.
fn scan_call_argument(source: &str, open: usize) -> (Option<String>, usize) {
    let bytes = source.as_bytes();
    let mut index = open + 1;
    let start = index;
    let mut depth = 0usize;
    while index < bytes.len() {
        match bytes[index] {
            b'\'' | b'"' => index = scan_quoted(bytes, index, bytes[index]),
            b'`' => index = scan_template(bytes, index),
            b'/' if bytes.get(index + 1) == Some(&b'/') => {
                index = scan_line_comment(bytes, index + 2)
            }
            b'/' if bytes.get(index + 1) == Some(&b'*') => {
                index = scan_block_comment(bytes, index + 2)
            }
            b'(' | b'[' | b'{' => {
                depth += 1;
                index += 1;
            }
            b')' if depth == 0 => {
                let inner = &source[start..index];
                let parts = split_top_level(inner);
                let non_empty: Vec<_> = parts
                    .iter()
                    .filter(|part| !part.trim().is_empty())
                    .collect();
                let valid = non_empty.len() == 1
                    && (parts.len() == 1 || (parts.len() == 2 && parts[1].trim().is_empty()));
                return (valid.then(|| non_empty[0].trim().to_owned()), index + 1);
            }
            b')' | b']' | b'}' => {
                depth = depth.saturating_sub(1);
                index += 1;
            }
            _ => index += 1,
        }
    }
    (None, bytes.len())
}

fn split_top_level(input: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut start = 0usize;
    let bytes = input.as_bytes();
    let mut index = 0usize;
    while index < bytes.len() {
        match bytes[index] {
            b'\'' | b'"' => index = scan_quoted(bytes, index, bytes[index]),
            b'`' => index = scan_template(bytes, index),
            b'(' | b'[' | b'{' => {
                depth += 1;
                index += 1;
            }
            b')' | b']' | b'}' => {
                depth = depth.saturating_sub(1);
                index += 1;
            }
            b',' if depth == 0 => {
                parts.push(&input[start..index]);
                start = index + 1;
                index += 1;
            }
            _ => index += 1,
        }
    }
    parts.push(&input[start..]);
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    const PATH: &str = "panels/timeline/TimelinePanel.ts";

    #[test]
    fn preserves_non_url_syntax_byte_for_byte() {
        for source in [
            "const answer = 42;\r\n",
            "// import.meta.url and import.meta.resolve(\"./icon.svg\")\r\n",
            "/* import.meta.url\nimport.meta.resolve() */\n",
            "const message = \"import.meta.url\";\n",
            "const message = `import.meta.resolve(\"./icon.svg\")`;\n",
            "const pattern = /import.meta.url/;\n",
            "const metadata = import.meta.env; const url = other.meta.url;\n",
        ] {
            assert_eq!(restore_module_urls(PATH, source).unwrap(), source);
        }
    }

    #[test]
    fn rewrites_module_url_and_resolve_once() {
        let source = "[import.meta.url, import.meta.resolve(resource(),)]";
        let output = restore_module_urls(PATH, source).unwrap();
        assert!(output.contains("panels/timeline/TimelinePanel.js"));
        assert!(
            output.contains("new URL(resource(), new URL(\"panels/timeline/TimelinePanel.js\"")
        );
    }

    #[test]
    fn rejects_unsupported_resolve_arity() {
        for args in [
            "",
            "\"./asset.svg\", \"https://other.test/\"",
            "\"a\", \"b\", \"c\"",
        ] {
            let source = format!("import.meta.resolve({args})");
            assert!(restore_module_urls(PATH, &source).is_err());
        }
    }

    #[test]
    fn performance_source_replaces_exactly_once() {
        let source = "#isNode = Root.Runtime.Runtime.isNode();\nSDK.TargetManager.TargetManager.instance().targets().find(target => target.type() === SDK.Target.Type.NODE)";
        let output = configure_host_performance_source(PATH, source).unwrap();
        assert!(output.contains("#isNode = true;"));
        assert!(output.contains("primaryPageTarget()"));
        assert!(configure_host_performance_source(PATH, "unchanged").is_err());
    }

    #[test]
    fn image_module_uses_flattened_urls() {
        let images = vec![FrontendImage {
            source: PathBuf::from("Images/src/a b.svg"),
            name: "a b.svg".to_owned(),
        }];
        let module = images_module(&images);
        assert!(module.contains("--image-file-a b"));
        assert!(module.contains("Images/a b.svg"));
    }
}
