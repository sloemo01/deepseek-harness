//! Pre-boot filesystem-source chooser for worker previews.
//!
//! The TypeScript oracle renders a small blocking DOM before the worker starts.
//! In the native rewrite the state machine, validation, copy, URL resolution,
//! exact CSS, and semantic render tree are platform-neutral; a GPUI adapter can
//! render [`ChooserNode`] without reimplementing behavior. `chooser_markup` is
//! retained as a conformance oracle for the source DOM, not as the native
//! rendering mechanism.

use serde_json::Value;
use url::Url;

pub const EMPTY_SOURCE: &str = "none";
pub const WEBFS_SOURCE: &str = "webfs";
pub const PREVIEW_FIXTURE_QUERY: &str = "preview-fixture";
pub const PREVIEW_FIXTURE_MANIFEST_VERSION: u32 = 1;

/// Exact style payload of the oracle chooser. Native GPUI uses the same values
/// as design input; retaining the canonical text also makes pixel-parity review
/// possible against the browser fixture.
pub const CHOOSER_STYLE: &str = r#"
  [data-preview-source-chooser] {
    position: fixed;
    inset: 0;
    z-index: 1200;
    display: grid;
    place-items: center;
    overflow: auto;
    padding: 24px;
    box-sizing: border-box;
    color: #0f1115;
    background: #fff;
    font-size: 14px;
    line-height: 22px;
  }
  [data-preview-source-card] {
    width: min(600px, 100%);
    max-height: calc(100dvh - 48px);
    box-sizing: border-box;
    padding: 28px;
    overflow-y: auto;
    border: 1px solid transparent;
    border-radius: 24px;
    background: #fff;
    box-shadow: 0 0 1px rgb(0 0 0 / 20%), 0 12px 32px rgb(0 0 0 / 8%);
  }
  [data-preview-source-card] h1 {
    margin: 0;
    font-size: 20px;
    line-height: 28px;
    font-weight: 500;
  }
  [data-preview-source-card] > p {
    margin: 8px 0 0;
    color: #61666b;
  }
  [data-preview-source-card] fieldset {
    display: flex;
    flex-direction: column;
    gap: 1px;
    margin: 24px 0 0;
    padding: 0;
    border: 0;
  }
  [data-preview-source-card] legend {
    margin: 0 0 8px;
    padding: 0 4px;
    color: #61666b;
    font-size: 13px;
    line-height: 20px;
    font-weight: 500;
  }
  [data-preview-source-option] {
    position: relative;
    display: flex;
    align-items: flex-start;
    gap: 8px;
    min-height: 56px;
    padding: 8px 12px 8px 8px;
    box-sizing: border-box;
    border: 1px solid transparent;
    border-radius: 12px;
    background: transparent;
    cursor: pointer;
    transition: background-color 120ms ease, border-color 120ms ease;
  }
  [data-preview-source-option]:hover:not(:has(input:disabled)),
  [data-preview-source-option]:has(input:checked) {
    background: rgb(38 49 72 / 6%);
  }
  [data-preview-source-option]:has(input:checked) {
    border-color: rgb(0 0 0 / 10%);
  }
  [data-preview-source-option]:has(input:disabled) {
    cursor: default;
    opacity: 0.4;
  }
  [data-preview-source-option] input {
    flex: none;
    width: 16px;
    height: 16px;
    margin: 4px 0 0;
    accent-color: #0f1115;
  }
  [data-preview-source-option] > span { flex: 1; min-width: 0; }
  [data-preview-source-option] strong {
    display: block;
    font-size: 14px;
    line-height: 24px;
    font-weight: 500;
  }
  [data-preview-source-option] strong + span {
    display: block;
    color: #81858c;
    font-size: 14px;
    line-height: 24px;
  }
  [data-preview-source-footer] {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 12px 16px;
    margin: 24px 0 0;
  }
  [data-preview-source-link] {
    color: #61666b;
    text-underline-offset: 3px;
  }
  [data-preview-source-link]:hover { color: #0f1115; }
  [data-preview-source-submit] {
    display: block;
    min-width: 120px;
    height: 36px;
    margin: 0 0 0 auto;
    padding: 0 14px;
    border: 0;
    border-radius: 18px;
    color: #fff;
    background: #0f1115;
    font-size: 14px;
    line-height: 22px;
    cursor: pointer;
    transition: background-color 120ms ease;
  }
  [data-preview-source-submit]:hover:not(:disabled) {
    background: #43454a;
  }
  [data-preview-source-submit]:focus-visible {
    outline: 2px solid rgb(0 0 0 / 16%);
    outline-offset: 2px;
  }
  [data-preview-source-submit]:disabled { cursor: not-allowed; opacity: 0.5; }
  @media (prefers-color-scheme: dark) {
    [data-preview-source-chooser] {
      color: #f9fafb;
      background: #151517;
    }
    [data-preview-source-card] { border-color: rgb(255 255 255 / 6%); background: #2c2c2e; }
    [data-preview-source-card] > p, [data-preview-source-card] legend { color: #cfd3d6; }
    [data-preview-source-option] strong + span { color: #adb2b8; }
    [data-preview-source-option]:hover:not(:has(input:disabled)),
    [data-preview-source-option]:has(input:checked) { background: rgb(255 255 255 / 8%); }
    [data-preview-source-option]:has(input:checked) { border-color: rgb(255 255 255 / 12%); }
    [data-preview-source-option] input { accent-color: #f9fafb; }
    [data-preview-source-link] { color: #cfd3d6; }
    [data-preview-source-link]:hover { color: #f9fafb; }
    [data-preview-source-submit] { color: #0f1115; background: #f9fafb; }
    [data-preview-source-submit]:hover:not(:disabled) { background: #ebeef2; }
    [data-preview-source-submit]:focus-visible { outline-color: rgb(255 255 255 / 20%); }
  }
  @media (max-width: 560px) {
    [data-preview-source-card] { padding: 24px; }
    [data-preview-source-submit] { width: 100%; }
  }
  @media (prefers-reduced-motion: reduce) {
    [data-preview-source-option], [data-preview-source-submit] { transition: none; }
  }
"#;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewSourceChoice {
    pub id: String,
    pub label: String,
    pub description: String,
    pub overlays: Vec<Url>,
    pub disabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PreviewFixtureManifestEntry {
    pub id: String,
    pub label: String,
    pub description: String,
    pub overlays: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PreviewLink {
    pub label: String,
    pub href: String,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewFixtureManifest {
    pub version: u32,
    pub default_fixture: Option<String>,
    pub fixtures: Vec<PreviewFixtureManifestEntry>,
    #[serde(default)]
    pub links: Vec<PreviewLink>,
}

fn record_of(value: &Value) -> Option<&serde_json::Map<String, Value>> {
    value.as_object()
}

fn valid_fixture_id(id: &str) -> bool {
    if id.is_empty() || id == EMPTY_SOURCE || id == WEBFS_SOURCE {
        return false;
    }
    let bytes = id.as_bytes();
    let first_valid = bytes[0].is_ascii_lowercase() || bytes[0].is_ascii_digit();
    let body_valid = bytes
        .iter()
        .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || *byte == b'-');
    let last_valid = bytes
        .last()
        .is_some_and(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit());
    first_valid && body_valid && last_valid
}

fn parse_links(value: Option<&Value>) -> Result<Vec<PreviewLink>, String> {
    let Some(value) = value else {
        return Ok(vec![]);
    };
    let Some(items) = value.as_array() else {
        return Err("preview fixture manifest links must be an array".into());
    };
    let probe = Url::parse("https://preview.invalid/").expect("valid probe origin");
    let mut links = vec![];
    for item in items {
        let record = record_of(item);
        let label = record
            .and_then(|record| record.get("label"))
            .and_then(Value::as_str);
        let href = record
            .and_then(|record| record.get("href"))
            .and_then(Value::as_str);
        let valid = label.is_some_and(|label| !label.is_empty())
            && href.is_some_and(|href| {
                !href.is_empty()
                    && Url::options()
                        .base_url(Some(&probe))
                        .parse(href)
                        .is_ok_and(|url| url.origin() == probe.origin())
            });
        if !valid {
            return Err("preview fixture manifest contains an invalid link".into());
        }
        links.push(PreviewLink {
            label: label.expect("validated").into(),
            href: href.expect("validated").into(),
        });
    }
    Ok(links)
}

/// Validate the static fixture catalog before it controls worker fetches.
pub fn parse_preview_fixture_manifest(value: &Value) -> Result<PreviewFixtureManifest, String> {
    let Some(record) = record_of(value) else {
        return Err(format!(
            "preview fixture manifest must use version {PREVIEW_FIXTURE_MANIFEST_VERSION}"
        ));
    };
    if record.get("version").and_then(Value::as_u64)
        != Some(u64::from(PREVIEW_FIXTURE_MANIFEST_VERSION))
        || !record.get("fixtures").is_some_and(Value::is_array)
    {
        return Err(format!(
            "preview fixture manifest must use version {PREVIEW_FIXTURE_MANIFEST_VERSION}"
        ));
    }
    let mut fixtures = vec![];
    let mut ids = std::collections::BTreeSet::new();
    for item in record["fixtures"].as_array().expect("checked") {
        let fixture = record_of(item);
        let id = fixture
            .and_then(|record| record.get("id"))
            .and_then(Value::as_str);
        let label = fixture
            .and_then(|record| record.get("label"))
            .and_then(Value::as_str);
        let description = fixture
            .and_then(|record| record.get("description"))
            .and_then(Value::as_str);
        let overlays = fixture.and_then(|record| record.get("overlays"));
        let overlay_urls = overlays.and_then(Value::as_array).map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .filter(|overlay| !overlay.is_empty())
                .map(str::to_owned)
                .collect::<Vec<_>>()
        });
        let valid = id.is_some_and(valid_fixture_id)
            && label.is_some_and(|label| !label.is_empty())
            && description.is_some_and(|description| !description.is_empty())
            && overlays.is_some_and(Value::is_array)
            && overlay_urls.as_ref().is_some_and(|urls| {
                !urls.is_empty()
                    && urls.len()
                        == overlays
                            .expect("checked")
                            .as_array()
                            .expect("checked")
                            .len()
            });
        if !valid {
            return Err("preview fixture manifest contains an invalid fixture entry".into());
        }
        let id = id.expect("validated");
        if !ids.insert(id.to_owned()) {
            return Err(format!("preview fixture manifest repeats id \"{id}\""));
        }
        fixtures.push(PreviewFixtureManifestEntry {
            id: id.into(),
            label: label.expect("validated").into(),
            description: description.expect("validated").into(),
            overlays: overlay_urls.expect("validated"),
        });
    }
    let default_fixture = match record.get("defaultFixture") {
        Some(Value::Null) => None,
        Some(Value::String(value)) if ids.contains(value) => Some(value.clone()),
        _ => return Err("preview fixture manifest defaultFixture does not name a fixture".into()),
    };
    Ok(PreviewFixtureManifest {
        version: PREVIEW_FIXTURE_MANIFEST_VERSION,
        default_fixture,
        fixtures,
        links: parse_links(record.get("links"))?,
    })
}

pub fn escape_markup(value: &str) -> String {
    value
        .chars()
        .flat_map(|character| match character {
            '&' => "&amp;".chars().collect::<Vec<_>>(),
            '<' => "&lt;".chars().collect(),
            '>' => "&gt;".chars().collect(),
            '"' => "&quot;".chars().collect(),
            '\'' => "&#39;".chars().collect(),
            _ => vec![character],
        })
        .collect()
}

/// Exact radio-option markup oracle. The native renderer uses the same fields
/// through [`ChooserNode`]; this exists for differential conformance tests.
pub fn option_markup(choice: &PreviewSourceChoice, selected: &str) -> String {
    format!(
        "<label data-preview-source-option>\n    <input type=\"radio\" name=\"preview-source\" value=\"{}\"{}{}>\n    <span>\n      <strong>{}</strong>\n      <span>{}</span>\n    </span>\n  </label>",
        choice.id,
        if choice.id == selected {
            " checked"
        } else {
            ""
        },
        if choice.disabled { " disabled" } else { "" },
        escape_markup(&choice.label),
        escape_markup(&choice.description),
    )
}

pub fn fixture_choices(
    entries: &[PreviewFixtureManifestEntry],
    manifest_url: &Url,
) -> Result<Vec<PreviewSourceChoice>, String> {
    entries
        .iter()
        .map(|entry| {
            let overlays = entry
                .overlays
                .iter()
                .map(|overlay| {
                    manifest_url.join(overlay).map_err(|error| {
                        format!(
                            "preview source chooser: invalid overlay URL \"{overlay}\": {error}"
                        )
                    })
                })
                .collect::<Result<Vec<_>, _>>()?;
            Ok(PreviewSourceChoice {
                id: entry.id.clone(),
                label: entry.label.clone(),
                description: entry.description.clone(),
                overlays,
                disabled: false,
            })
        })
        .collect()
}

/// Build the complete ordered choice list exactly as the oracle does.
pub fn source_choices(
    manifest: &PreviewFixtureManifest,
    manifest_url: &Url,
) -> Result<Vec<PreviewSourceChoice>, String> {
    let mut choices = vec![PreviewSourceChoice {
        id: EMPTY_SOURCE.into(),
        label: "Empty environment".into(),
        description: "Load only the base runtime to verify first launch and workspace creation."
            .into(),
        overlays: vec![],
        disabled: false,
    }];
    choices.extend(fixture_choices(&manifest.fixtures, manifest_url)?);
    choices.push(PreviewSourceChoice {
        id: WEBFS_SOURCE.into(),
        label: "WebFS directory".into(),
        description: "Requires directory access and will be available after the WebFS provider lands.".into(),
        overlays: vec![],
        disabled: true,
    });
    Ok(choices)
}

/// Selection semantics for an explicit `preview-fixture` query. `None` means
/// the query is absent and the interactive chooser must appear.
pub fn explicit_selection(
    requested: Option<&str>,
    choices: &[PreviewSourceChoice],
) -> Result<Option<Vec<Url>>, String> {
    let Some(requested) = requested else {
        return Ok(None);
    };
    if requested == EMPTY_SOURCE {
        return Ok(Some(vec![]));
    }
    let choice = choices
        .iter()
        .find(|choice| choice.id == requested && !choice.disabled);
    match choice {
        Some(choice) => Ok(Some(choice.overlays.clone())),
        None => Err(format!(
            "preview source chooser: unknown or interactive source \"{requested}\""
        )),
    }
}

/// Validate a submitted radio value and remove the chooser on success in the
/// render adapter.
pub fn submit_selection(
    source_id: Option<&str>,
    choices: &[PreviewSourceChoice],
) -> Result<Vec<Url>, String> {
    let Some(source_id) = source_id else {
        return Err("preview source chooser: no source selected".into());
    };
    let choice = choices
        .iter()
        .find(|choice| choice.id == source_id && !choice.disabled);
    match choice {
        Some(choice) => Ok(choice.overlays.clone()),
        None => Err(format!(
            "preview source chooser: unavailable source \"{source_id}\""
        )),
    }
}

/// Platform-neutral semantic render tree consumed by the GPUI adapter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChooserNode {
    pub role: &'static str,
    pub data_attribute: Option<&'static str>,
    pub text: Option<String>,
    pub checked: bool,
    pub disabled: bool,
    pub href: Option<Url>,
    pub children: Vec<ChooserNode>,
}

fn node(
    role: &'static str,
    data_attribute: Option<&'static str>,
    children: Vec<ChooserNode>,
) -> ChooserNode {
    ChooserNode {
        role,
        data_attribute,
        text: None,
        checked: false,
        disabled: false,
        href: None,
        children,
    }
}

fn text(
    role: &'static str,
    data_attribute: Option<&'static str>,
    value: impl Into<String>,
) -> ChooserNode {
    ChooserNode {
        role,
        data_attribute,
        text: Some(value.into()),
        checked: false,
        disabled: false,
        href: None,
        children: vec![],
    }
}

/// Build the exact chooser tree: card -> title/instructions -> radio fieldset
/// -> footer links/submit. Attribute names intentionally match the source DOM
/// so visual tests can map nodes one-to-one.
pub fn chooser_tree(
    manifest: &PreviewFixtureManifest,
    choices: &[PreviewSourceChoice],
    manifest_url: &Url,
) -> ChooserNode {
    let selected = manifest.default_fixture.as_deref().unwrap_or(EMPTY_SOURCE);
    let options = choices
        .iter()
        .map(|choice| {
            let mut radio = node("radio", Some("preview-source-input"), vec![]);
            radio.checked = choice.id == selected;
            radio.disabled = choice.disabled;
            node(
                "option",
                Some("preview-source-option"),
                vec![
                    radio,
                    node(
                        "option-text",
                        None,
                        vec![
                            text("label", None, choice.label.clone()),
                            text("description", None, choice.description.clone()),
                        ],
                    ),
                ],
            )
        })
        .collect();
    let mut footer_children: Vec<ChooserNode> = manifest
        .links
        .iter()
        .map(|link| {
            let mut item = text("link", Some("preview-source-link"), link.label.clone());
            item.href = manifest_url.join(&link.href).ok();
            item
        })
        .collect();
    footer_children.push(text(
        "submit",
        Some("preview-source-submit"),
        "Start Preview",
    ));
    node(
        "main",
        Some("preview-source-chooser"),
        vec![node(
            "form",
            Some("preview-source-card"),
            vec![
                text("title", Some("preview-source-title"), "Choose Preview data"),
                text(
                    "instructions",
                    None,
                    "Data mounts before the Worker and application start. Refresh to choose again.",
                ),
                node(
                    "fieldset",
                    None,
                    vec![
                        text("legend", None, "Filesystem source"),
                        node("options", None, options),
                    ],
                ),
                node("footer", Some("preview-source-footer"), footer_children),
            ],
        )],
    )
}

/// Exact form-innerHTML conformance oracle. Not a renderer in the native port.
pub fn chooser_markup(
    manifest: &PreviewFixtureManifest,
    choices: &[PreviewSourceChoice],
    manifest_url: &Url,
) -> String {
    let selected = manifest.default_fixture.as_deref().unwrap_or(EMPTY_SOURCE);
    let links = manifest
        .links
        .iter()
        .filter_map(|link| {
            manifest_url.join(&link.href).ok().map(|url| {
                format!(
                    "<a data-preview-source-link href=\"{}\">{}</a>",
                    escape_markup(url.as_str()),
                    escape_markup(&link.label)
                )
            })
        })
        .collect::<Vec<_>>()
        .join("");
    format!(
        "<form data-preview-source-card aria-labelledby=\"preview-source-title\">\n      <h1 id=\"preview-source-title\">Choose Preview data</h1>\n      <p>Data mounts before the Worker and application start. Refresh to choose again.</p>\n      <fieldset>\n        <legend>Filesystem source</legend>\n        {}\n      </fieldset>\n      <div data-preview-source-footer>\n        {}\n        <button data-preview-source-submit type=\"submit\">Start Preview</button>\n      </div>\n    </form>",
        choices
            .iter()
            .map(|choice| option_markup(choice, selected))
            .collect::<Vec<_>>()
            .join(""),
        links,
    )
}

/// Fetch response needed by the pre-boot chooser. Keeping status and JSON
/// separate preserves the oracle's exact non-2xx error instead of collapsing
/// transport and catalog failures.
pub struct ManifestResponse {
    pub status: u16,
    pub json: Value,
}

/// Platform IO seam replacing browser `fetch` for the fixture catalog.
pub trait PreviewManifestFetcher {
    fn fetch_manifest(&self, manifest_url: &Url) -> Result<ManifestResponse, String>;
}

/// Native UI seam implemented by the GPUI adapter. `mount` must block neither
/// the caller nor the event loop; `await_submit` resumes with the submitted
/// radio value. `unmount` is invoked only after a valid enabled selection,
/// matching the browser oracle's failure leaves the chooser visible.
pub trait PreviewSourceUi {
    fn mount(&mut self, style: &str, tree: &ChooserNode) -> Result<(), String>;
    fn await_submit(&mut self) -> Result<Option<String>, String>;
    fn unmount(&mut self);
}

/// Extract the exact `preview-fixture` query value from a page URL.
pub fn requested_fixture(page_url: &Url) -> Option<String> {
    page_url
        .query_pairs()
        .find(|(key, _)| key == PREVIEW_FIXTURE_QUERY)
        .map(|(_, value)| value.into_owned())
}

/// Complete chooser workflow: explicit query bypass, catalog fetch and
/// validation, interactive mount/submit, exact failure text, and overlay URL
/// selection. The function is synchronous at this facade boundary; native
/// integrators can run it on the UI executor with the same state transitions.
pub fn choose_preview_source(
    manifest_url: &Url,
    requested: Option<&str>,
    fetcher: &dyn PreviewManifestFetcher,
    ui: Option<&mut dyn PreviewSourceUi>,
) -> Result<Vec<Url>, String> {
    if requested == Some(EMPTY_SOURCE) {
        return Ok(vec![]);
    }
    let response = fetcher.fetch_manifest(manifest_url)?;
    if !(200..300).contains(&response.status) {
        return Err(format!(
            "preview source chooser: fixture manifest returned {}",
            response.status
        ));
    }
    let manifest = parse_preview_fixture_manifest(&response.json)?;
    let choices = source_choices(&manifest, manifest_url)?;
    if let Some(selected) = explicit_selection(requested, &choices)? {
        return Ok(selected);
    }
    let Some(ui) = ui else {
        return Err("preview source chooser: missing #root".into());
    };
    let tree = chooser_tree(&manifest, &choices, manifest_url);
    ui.mount(CHOOSER_STYLE, &tree)?;
    let submitted = ui.await_submit()?;
    let overlays = submit_selection(submitted.as_deref(), &choices)?;
    ui.unmount();
    Ok(overlays)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn manifest() -> PreviewFixtureManifest {
        parse_preview_fixture_manifest(&json!({
            "version": 1,
            "defaultFixture": "example",
            "fixtures": [{
                "id": "example",
                "label": "Example & <demo> \"quoted\" 'single'",
                "description": "A deterministic example.",
                "overlays": ["fixtures/base.tar.gz", "fixtures/tail.tar.gz"]
            }],
            "links": []
        }))
        .expect("manifest")
    }

    fn url() -> Url {
        Url::parse("https://preview.test/preview/fixtures.json").unwrap()
    }

    #[test]
    fn fixture_urls_and_explicit_selection_match_oracle() {
        let choices = source_choices(&manifest(), &url()).unwrap();
        let selected = explicit_selection(Some("example"), &choices)
            .expect("explicit")
            .expect("bypasses chooser");
        assert_eq!(
            selected,
            vec![
                Url::parse("https://preview.test/preview/fixtures/base.tar.gz").unwrap(),
                Url::parse("https://preview.test/preview/fixtures/tail.tar.gz").unwrap(),
            ]
        );
        assert_eq!(
            explicit_selection(Some(EMPTY_SOURCE), &choices).unwrap(),
            Some(vec![])
        );
        for source in ["", "missing", WEBFS_SOURCE] {
            assert!(
                explicit_selection(Some(source), &choices)
                    .unwrap_err()
                    .contains("unknown or interactive source")
            );
        }
    }

    #[test]
    fn markup_escapes_every_entity_and_marks_state() {
        let choices = source_choices(&manifest(), &url()).unwrap();
        let markup = option_markup(&choices[1], "example");
        assert!(markup.contains("checked"));
        assert!(markup.contains("Example &amp; &lt;demo&gt; &quot;quoted&quot; &#39;single&#39;"));
        let webfs = choices
            .iter()
            .find(|choice| choice.id == WEBFS_SOURCE)
            .unwrap();
        assert!(option_markup(webfs, "example").contains("disabled"));
    }

    #[test]
    fn chooser_tree_copy_and_links_match_source() {
        let mut value = manifest();
        value.links.push(PreviewLink {
            label: "Snapshot <changes>".into(),
            href: "../snapshot-diff/".into(),
        });
        let choices = source_choices(&value, &url()).unwrap();
        let tree = chooser_tree(&value, &choices, &url());
        let serialized = format!("{tree:?}");
        assert!(serialized.contains("Choose Preview data"));
        assert!(serialized.contains("Filesystem source"));
        assert!(serialized.contains("Start Preview"));
        fn find_link(node: &ChooserNode) -> Option<&Url> {
            if node.href.is_some() {
                return node.href.as_ref();
            }
            node.children.iter().find_map(find_link)
        }
        assert_eq!(
            find_link(&tree),
            Some(&Url::parse("https://preview.test/snapshot-diff/").unwrap())
        );
    }

    #[test]
    fn submit_errors_are_exact() {
        let choices = source_choices(&manifest(), &url()).unwrap();
        assert_eq!(
            submit_selection(None, &choices).unwrap_err(),
            "preview source chooser: no source selected"
        );
        assert_eq!(
            submit_selection(Some("missing"), &choices).unwrap_err(),
            "preview source chooser: unavailable source \"missing\""
        );
    }
    struct StaticFetcher {
        status: u16,
        json: Value,
        calls: std::cell::Cell<usize>,
    }

    impl PreviewManifestFetcher for StaticFetcher {
        fn fetch_manifest(&self, _manifest_url: &Url) -> Result<ManifestResponse, String> {
            self.calls.set(self.calls.get() + 1);
            Ok(ManifestResponse {
                status: self.status,
                json: self.json.clone(),
            })
        }
    }

    struct MemoryUi {
        submission: Option<String>,
        mounted: bool,
        unmounted: bool,
    }

    impl PreviewSourceUi for MemoryUi {
        fn mount(&mut self, style: &str, tree: &ChooserNode) -> Result<(), String> {
            assert!(style.contains("data-preview-source-chooser"));
            assert_eq!(tree.role, "main");
            self.mounted = true;
            Ok(())
        }

        fn await_submit(&mut self) -> Result<Option<String>, String> {
            Ok(self.submission.clone())
        }

        fn unmount(&mut self) {
            self.unmounted = true;
        }
    }

    fn manifest_json() -> Value {
        json!({
            "version": 1,
            "defaultFixture": "example",
            "fixtures": [{
                "id": "example",
                "label": "Example",
                "description": "A deterministic example.",
                "overlays": ["fixtures/base.tar.gz", "fixtures/tail.tar.gz"]
            }],
            "links": []
        })
    }

    #[test]
    fn workflow_bypasses_fetch_for_empty_and_validates_explicit_sources() {
        let fetcher = StaticFetcher {
            status: 200,
            json: manifest_json(),
            calls: std::cell::Cell::new(0),
        };
        assert_eq!(
            choose_preview_source(&url(), Some("none"), &fetcher, None).unwrap(),
            Vec::<Url>::new()
        );
        assert_eq!(fetcher.calls.get(), 0);
        let error = choose_preview_source(&url(), Some("webfs"), &fetcher, None).unwrap_err();
        assert!(error.contains("unknown or interactive source"));
    }

    #[test]
    fn workflow_mounts_submits_and_unmounts_only_after_valid_selection() {
        let fetcher = StaticFetcher {
            status: 200,
            json: manifest_json(),
            calls: std::cell::Cell::new(0),
        };
        let mut ui = MemoryUi {
            submission: Some("example".into()),
            mounted: false,
            unmounted: false,
        };
        let overlays = choose_preview_source(&url(), None, &fetcher, Some(&mut ui)).unwrap();
        assert_eq!(overlays.len(), 2);
        assert!(ui.mounted);
        assert!(ui.unmounted);

        let mut failing = MemoryUi {
            submission: Some("missing".into()),
            mounted: false,
            unmounted: false,
        };
        let error = choose_preview_source(&url(), None, &fetcher, Some(&mut failing)).unwrap_err();
        assert_eq!(
            error,
            "preview source chooser: unavailable source \"missing\""
        );
        assert!(failing.mounted);
        assert!(!failing.unmounted);
    }

    #[test]
    fn workflow_manifest_failures_are_exact() {
        let fetcher = StaticFetcher {
            status: 404,
            json: Value::Null,
            calls: std::cell::Cell::new(0),
        };
        assert_eq!(
            choose_preview_source(&url(), None, &fetcher, None).unwrap_err(),
            "preview source chooser: fixture manifest returned 404"
        );
        let ok_fetcher = StaticFetcher {
            status: 200,
            json: manifest_json(),
            calls: std::cell::Cell::new(0),
        };
        assert_eq!(
            choose_preview_source(&url(), None, &ok_fetcher, None).unwrap_err(),
            "preview source chooser: missing #root"
        );
    }
}
