//! Structured `index.html` injection rows and their deterministic renderer.
//!
//! Rust migration of `packages/host/webserver/src/injections.ts`. Rows are pure
//! JSON data so one table can feed both the served HTML renderer and static
//! worker boot payloads.

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;

/// Document region a rendered row lands in: after the opening head or body tag.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum IndexInjectionPlacement {
    Head,
    Body,
}

/// One structured index injection row.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum IndexInjection {
    /// Assign a JSON value to a `globalThis` property ahead of later scripts.
    Global { name: String, value: Value },
    /// Inline classic script. `text` must not contain `</script`.
    Script {
        placement: IndexInjectionPlacement,
        text: String,
    },
    /// External classic script executed in table order.
    ScriptSrc {
        placement: IndexInjectionPlacement,
        src: String,
    },
    /// Advisory preload for an external classic script.
    ScriptPreload { src: String },
    /// A `<style>` element in the head. `text` must not contain `</style`.
    Style { text: String },
    /// Raw markup fragment.
    Html {
        placement: IndexInjectionPlacement,
        html: String,
    },
}

fn escape_html_attribute(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn json_for_script(value: &Value) -> String {
    dsh_prelude::serde_json::to_string(value)
        .expect("serde_json::Value always serializes")
        .replace('<', "\\u003c")
}

fn render_row(row: &IndexInjection) -> (IndexInjectionPlacement, String) {
    match row {
        IndexInjection::Global { name, value } => {
            let name = dsh_prelude::serde_json::to_string(name)
                .expect("a Rust String always serializes as JSON")
                .replace('<', "\\u003c");
            (
                IndexInjectionPlacement::Head,
                format!(
                    "<script>globalThis[{name}] = {}</script>",
                    json_for_script(value)
                ),
            )
        }
        IndexInjection::Script { placement, text } => {
            (*placement, format!("<script>{text}</script>"))
        }
        IndexInjection::ScriptSrc { placement, src } => (
            *placement,
            format!("<script src=\"{}\"></script>", escape_html_attribute(src)),
        ),
        IndexInjection::ScriptPreload { src } => (
            IndexInjectionPlacement::Head,
            format!(
                "<link rel=\"preload\" as=\"script\" href=\"{}\">",
                escape_html_attribute(src)
            ),
        ),
        IndexInjection::Style { text } => (
            IndexInjectionPlacement::Head,
            format!("<style>{text}</style>"),
        ),
        IndexInjection::Html { placement, html } => (*placement, html.clone()),
    }
}

fn splice(html: &str, at: usize, markup: &str) -> String {
    let mut out = String::with_capacity(html.len() + markup.len());
    out.push_str(&html[..at]);
    out.push_str(markup);
    out.push_str(&html[at..]);
    out
}

/// Tail script settling the boot-readiness deferred. The served form resolves
/// it synchronously because every row is already present in the document text.
pub const READY_MARKUP: &str =
    "<script>(globalThis.__DSH_BOOT_READY__ ??= Promise.withResolvers()).resolve()</script>";

fn opening_tag_end(html: &str, tag: &str) -> Option<usize> {
    let lower = html.to_ascii_lowercase();
    let needle = format!("<{tag}");
    let start = lower.find(&needle)?;
    let rest = &lower[start + needle.len()..];
    // `<headx` is not a head tag. The next character must end the tag, be
    // whitespace, or begin an attribute separator accepted by HTML.
    if let Some(first) = rest.chars().next()
        && !matches!(first, '>' | '/' | '\t' | '\n' | '\x0c' | '\r' | ' ')
    {
        return None;
    }
    let close = lower[start..].find('>')?;
    Some(start + close + 1)
}

/// Render rows into an index.html body: head rows immediately after the opening
/// head tag, body rows immediately after the opening body tag, each group in
/// table order, and the boot-readiness tail after the last body row. Documents
/// without explicit tags use the same parser-equivalent fallback as the oracle:
/// head rows prepend and body rows append.
pub fn render_index_injections(html: &str, rows: &[IndexInjection]) -> String {
    let mut head = String::new();
    let mut body = String::new();
    for row in rows {
        let (placement, markup) = render_row(row);
        match placement {
            IndexInjectionPlacement::Head => head.push_str(&markup),
            IndexInjectionPlacement::Body => body.push_str(&markup),
        }
    }
    body.push_str(READY_MARKUP);

    let mut out = html.to_owned();
    if !head.is_empty() {
        out = match opening_tag_end(&out, "head") {
            Some(at) => splice(&out, at, &head),
            None => format!("{head}{out}"),
        };
    }
    if !body.is_empty() {
        out = match opening_tag_end(&out, "body") {
            Some(at) => splice(&out, at, &body),
            None => format!("{out}{body}"),
        };
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn renders_rows_in_regions_and_order() {
        let html = "<html><head data-x=\"1\"><title>x</title></head><body class=\"y\"><main></main></body></html>";
        let rows = vec![
            IndexInjection::Global {
                name: "a<b".into(),
                value: json!({"x": "<script>"}),
            },
            IndexInjection::Style {
                text: "body{margin:0}".into(),
            },
            IndexInjection::ScriptSrc {
                placement: IndexInjectionPlacement::Body,
                src: "/boot.js?a=\"b\"".into(),
            },
            IndexInjection::Html {
                placement: IndexInjectionPlacement::Body,
                html: "<div id=boot></div>".into(),
            },
        ];
        let out = render_index_injections(html, &rows);
        assert!(out.contains("<head data-x=\"1\"><script>globalThis[\"a\\u003cb\"] = {\"x\":\"\\u003cscript>\"}</script><style>body{margin:0}</style><title>"));
        assert!(out.contains("<body class=\"y\"><script src=\"/boot.js?a=&quot;b&quot;\"></script><div id=boot></div>"));
        assert!(out.contains(&(READY_MARKUP.to_owned() + "<main></main></body></html>")));
    }

    #[test]
    fn fragments_receive_head_first_and_body_last() {
        let out = render_index_injections(
            "<main>x</main>",
            &[IndexInjection::Script {
                placement: IndexInjectionPlacement::Head,
                text: "1".into(),
            }],
        );
        assert!(out.starts_with("<script>1</script><main>x</main>"));
        assert!(out.ends_with(READY_MARKUP));
    }
}
