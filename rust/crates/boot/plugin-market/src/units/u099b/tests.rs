//! Behavior tests ported from the TypeScript package's observable contracts.

use std::collections::BTreeMap;

use dsh_prelude::serde_json::json;

use super::detail::{
    detail_image, language_chain, manifest_repository, markdown_of, repository_of,
};
use super::index_format::{
    IndexParseResult, market_install_target, parse_index_body, parse_market_index,
};
use super::index_url::{
    is_git_market_index_source_address, normalize_index_url, parse_git_market_index_source,
};
use super::listing::{BundleInfo, listing_of, pinned_git_origin};
use super::npmsemver;
use super::search::{MarketSearch, MarketSelection, search_terms};
use super::tools::{Page, can_list_index, english, page_of, paged, version_result};
use super::types::{
    LocalizedText, MarketListingEntry, MarketSearchResult, MarketSort, PluginDetail,
    PluginDetailOrigin, SortDirection,
};

fn sample_index_json() -> dsh_prelude::serde_json::Value {
    json!({
        "format": 1,
        "title": { "en": "Example Market", "zh-cn": "示例市场" },
        "metadata": {
            "categories": { "tools": { "title": { "en": "Tools" } } },
            "labels": { "official": { "title": { "en": "Official" } } },
            "sortKeys": { "stars": { "title": { "en": "Stars" }, "order": "desc" } }
        },
        "plugins": [
            {
                "name": "alpha-plugin",
                "title": { "en": "Alpha Plugin" },
                "description": { "en": "The alpha plugin for testing" },
                "author": "alice",
                "metadata": { "category": "tools", "keywords": ["alpha", "test"], "labels": ["official"], "sortKeys": { "stars": 10 } },
                "versions": [
                    { "version": "1.1.0", "publishTimestamp": 1700000000, "source": { "type": "npm" }, "engines": { "dsh": ">=1.0.0" } },
                    { "version": "1.0.0", "publishTimestamp": 1690000000, "source": { "type": "npm" } }
                ]
            },
            {
                "name": "beta-plugin",
                "title": { "en": "Beta Plugin" },
                "metadata": { "sortKeys": { "stars": 20 } },
                "versions": [
                    { "version": "2.0.0", "publishTimestamp": 1710000000, "source": { "type": "git", "url": "https://github.com/o/r.git", "commit": "0123456789abcdef0123456789abcdef01234567" } }
                ]
            }
        ]
    })
}

#[test]
fn parses_valid_index() {
    let index = parse_market_index(
        &sample_index_json(),
        "https://market.example.com/index.json",
    )
    .expect("valid index");
    assert_eq!(index.format, 1);
    assert_eq!(index.plugins.len(), 2);
    assert_eq!(index.plugins[0].name, "alpha-plugin");
    // Versions are sorted in descending precedence.
    assert_eq!(index.plugins[0].versions[0].version, "1.1.0");
    assert_eq!(index.plugins[0].versions[1].version, "1.0.0");
    assert_eq!(index.metadata.categories.len(), 1);
}

#[test]
fn rejects_missing_format() {
    let mut value = sample_index_json();
    value
        .as_object_mut()
        .unwrap()
        .insert("format".into(), json!(2));
    let error = parse_market_index(&value, "https://market.example.com/index.json").unwrap_err();
    assert_eq!(error.path, "$.format");
    assert_eq!(error.reason, "must be 1");
}

#[test]
fn rejects_undeclared_label() {
    let mut value = sample_index_json();
    value["plugins"][0]["metadata"]["labels"] = json!(["undeclared"]);
    let error = parse_market_index(&value, "https://market.example.com/index.json").unwrap_err();
    assert!(error.reason.contains("undeclared id"), "{}", error.reason);
}

#[test]
fn rejects_duplicate_plugin_names() {
    let mut value = sample_index_json();
    value["plugins"][1]["name"] = json!("alpha-plugin");
    let error = parse_market_index(&value, "https://market.example.com/index.json").unwrap_err();
    assert!(error.reason.contains("duplicates"), "{}", error.reason);
}

#[test]
fn rejects_invalid_utf8_body() {
    match parse_index_body(&[0xff, 0xfe], "https://x/") {
        IndexParseResult::Violation { path, reason, .. } => {
            assert_eq!(path, "$");
            assert_eq!(reason, "must be UTF-8");
        }
        _ => panic!("expected violation"),
    }
}

#[test]
fn rejects_non_json_body() {
    match parse_index_body(b"not json", "https://x/") {
        IndexParseResult::Violation { path, reason, .. } => {
            assert_eq!(path, "$");
            assert!(reason.starts_with("must be JSON:"), "{reason}");
        }
        _ => panic!("expected violation"),
    }
}

#[test]
fn install_target_npm() {
    let index = parse_market_index(
        &sample_index_json(),
        "https://market.example.com/index.json",
    )
    .unwrap();
    let target = market_install_target(
        "alpha-plugin",
        "1.1.0",
        &index.plugins[0].versions[0].source,
    );
    assert_eq!(target.spec, "alpha-plugin@1.1.0");
    assert_eq!(target.registry, None);
}

#[test]
fn install_target_git() {
    let index = parse_market_index(
        &sample_index_json(),
        "https://market.example.com/index.json",
    )
    .unwrap();
    let target =
        market_install_target("beta-plugin", "2.0.0", &index.plugins[1].versions[0].source);
    assert_eq!(
        target.spec,
        "git+https://github.com/o/r.git#0123456789abcdef0123456789abcdef01234567"
    );
}

#[test]
fn normalizes_http_index_url() {
    assert_eq!(
        normalize_index_url("https://market.example.com/index.json").unwrap(),
        "https://market.example.com/index.json"
    );
    assert!(normalize_index_url("ftp://x/").is_err());
    assert!(normalize_index_url("https://user@x/").is_err());
    assert!(normalize_index_url("not a url").is_err());
}

#[test]
fn parses_git_index_source() {
    let source = parse_git_market_index_source("git+https://github.com/owner/repo").unwrap();
    assert_eq!(source.repository, "https://github.com/owner/repo.git");
    assert_eq!(source.path, "index.json");
    assert_eq!(source.ref_, None);
    assert_eq!(source.url, "git+https://github.com/owner/repo.git");
    let pinned = parse_git_market_index_source(
        "git+https://github.com/owner/repo?path=market/index.json&ref=main",
    )
    .unwrap();
    assert_eq!(pinned.path, "market/index.json");
    assert_eq!(pinned.ref_.as_deref(), Some("main"));
    assert!(pinned.url.contains("path="));
    assert!(parse_git_market_index_source("git+https://github.com/owner").is_err());
    assert!(parse_git_market_index_source("git+https://github.com/owner/repo?path=../x").is_err());
}

#[test]
fn recognizes_git_addresses() {
    assert!(is_git_market_index_source_address(
        "git+https://github.com/o/r"
    ));
    assert!(is_git_market_index_source_address("git@github.com:o/r.git"));
    assert!(is_git_market_index_source_address("https://github.com/o/r"));
    assert!(!is_git_market_index_source_address(
        "https://raw.githubusercontent.com/o/r/index.json"
    ));
    assert!(!is_git_market_index_source_address(
        "https://example.com/index.json"
    ));
}

#[test]
fn search_terms_split_cjk_pairs() {
    let terms = search_terms("プラグイン");
    // A 5-character CJK run yields 4 overlapping pairs plus the last character.
    assert_eq!(terms.len(), 5);
    assert_eq!(terms[0], "プラ");
    assert_eq!(terms.last().unwrap(), "ン");
    let latin = search_terms("hello world");
    assert_eq!(latin, vec!["hello".to_string(), "world".to_string()]);
}

#[test]
fn search_matches_and_orders() {
    let index = parse_market_index(
        &sample_index_json(),
        "https://market.example.com/index.json",
    )
    .unwrap();
    let mut search = MarketSearch::new(&index);
    let sort = MarketSort::Index;
    let all = search.select(&MarketSelection {
        text: None,
        category: None,
        labels: &[],
        sort: &sort,
    });
    assert_eq!(all.len(), 2);
    let sort = MarketSort::Relevance;
    let alpha = search.select(&MarketSelection {
        text: Some("alpha"),
        category: None,
        labels: &[],
        sort: &sort,
    });
    assert_eq!(alpha.len(), 1);
    assert_eq!(alpha[0].name, "alpha-plugin");
    // Category filter.
    let sort = MarketSort::Index;
    let tools = search.select(&MarketSelection {
        text: None,
        category: Some("tools"),
        labels: &[],
        sort: &sort,
    });
    assert_eq!(tools.len(), 1);
    // Sort by key descending: beta (20) before alpha (10).
    let sort = MarketSort::Key {
        id: "stars".to_string(),
        direction: SortDirection::Desc,
    };
    let ordered = search.select(&MarketSelection {
        text: None,
        category: None,
        labels: &[],
        sort: &sort,
    });
    assert_eq!(ordered[0].name, "beta-plugin");
    assert_eq!(ordered[1].name, "alpha-plugin");
}

#[test]
fn npm_ranges() {
    assert!(npmsemver::valid_npm_range(">=1.0.0"));
    assert!(npmsemver::valid_npm_range("^1.2.3"));
    assert!(npmsemver::valid_npm_range("~1.2.3"));
    assert!(npmsemver::valid_npm_range("1.x"));
    assert!(npmsemver::valid_npm_range(">=1.0.0 <2.0.0"));
    assert!(npmsemver::valid_npm_range("^1 || ^2"));
    assert!(npmsemver::valid_npm_range("1.0.0 - 2.0.0"));
    assert!(!npmsemver::valid_npm_range("workspace:^"));
    assert!(npmsemver::satisfies_include_prerelease("1.2.3", "^1.0.0"));
    assert!(!npmsemver::satisfies_include_prerelease("2.0.0", "^1.0.0"));
    assert!(npmsemver::satisfies_include_prerelease("1.2.5", "~1.2.3"));
    assert!(!npmsemver::satisfies_include_prerelease("1.3.0", "~1.2.3"));
    assert!(npmsemver::satisfies_include_prerelease("1.5.0", "1.x"));
    assert!(npmsemver::satisfies_include_prerelease("0.2.3", "^0.2.3"));
    assert!(!npmsemver::satisfies_include_prerelease("0.3.0", "^0.2.3"));
    assert!(npmsemver::satisfies_include_prerelease(
        "1.5.0",
        "1.0.0 - 2.0.0"
    ));
    assert!(!npmsemver::satisfies_include_prerelease(
        "2.0.1",
        "1.0.0 - 2.0.0"
    ));
    assert!(npmsemver::gt("2.0.0", "1.0.0"));
    assert!(!npmsemver::gt("1.0.0", "2.0.0"));
    assert!(npmsemver::valid("1.0.0"));
    assert!(!npmsemver::valid("1.0"));
}

#[test]
fn listing_annotation() {
    let index = parse_market_index(
        &sample_index_json(),
        "https://market.example.com/index.json",
    )
    .unwrap();
    let exemptions = BTreeMap::new();
    // No bundles: everything not-installed; default version is the highest compatible stable.
    let entry = listing_of(&index.plugins[0], &[], &exemptions, "1.0.0");
    assert_eq!(entry.default_version.as_deref(), Some("1.1.0"));
    assert_eq!(format!("{:?}", entry.installation.status), "NotInstalled");
    // An installed older version yields update-available measured against the default version.
    let bundles = vec![BundleInfo {
        name: "alpha-plugin".into(),
        version: Some("1.0.0".into()),
        installed: true,
        availability: None,
        update: None,
        source: None,
    }];
    let entry = listing_of(&index.plugins[0], &bundles, &exemptions, "1.0.0");
    assert_eq!(
        format!("{:?}", entry.installation.status),
        "UpdateAvailable"
    );
    assert_eq!(
        entry.installation.installed_version.as_deref(),
        Some("1.0.0")
    );
    // engines.dsh incompatibility marks the version incompatible, dropping it as a default.
    let entry = listing_of(&index.plugins[0], &[], &exemptions, "0.5.0");
    // 1.1.0 requires >=1.0.0, so only 1.0.0 is compatible and becomes the default.
    assert_eq!(entry.default_version.as_deref(), Some("1.0.0"));
}

#[test]
fn pinned_git_origin_parsing() {
    let origin = pinned_git_origin(
        "git+https://github.com/o/r.git#0123456789abcdef0123456789abcdef01234567",
    );
    assert_eq!(origin.as_deref(), Some("github.com/o/r#"));
    let with_path = pinned_git_origin(
        "git+https://github.com/o/r.git#0123456789abcdef0123456789abcdef01234567&path:/pkg/a",
    );
    assert_eq!(with_path.as_deref(), Some("github.com/o/r#pkg/a"));
    assert_eq!(pinned_git_origin("alpha-plugin@1.0.0"), None);
}

#[test]
fn language_chains() {
    assert_eq!(language_chain("zh-CN").unwrap(), vec!["zh-cn", "zh", "en"]);
    assert_eq!(language_chain("en").unwrap(), vec!["en"]);
    assert!(language_chain("not a language").is_err());
}

#[test]
fn markdown_decoding() {
    assert_eq!(markdown_of(b"\xef\xbb\xbf# Title"), "# Title");
    assert_eq!(markdown_of(b"---\nkey: value\n---\n# Title"), "# Title");
    assert_eq!(markdown_of(b"# Plain"), "# Plain");
}

#[test]
fn image_resolution() {
    let (path, media) = detail_image("docs/guide.md", "images/pic.png").unwrap();
    assert_eq!(path, "docs/images/pic.png");
    assert_eq!(media, "image/png");
    let (root, _) = detail_image("docs/guide.md", "/root.jpg").unwrap();
    assert_eq!(root, "root.jpg");
    assert!(detail_image("docs/guide.md", "../../escape.png").is_none());
    assert!(detail_image("docs/guide.md", "file.txt").is_none());
    assert!(detail_image("docs/guide.md", "pic.png?x=1#y").is_some());
}

#[test]
fn repository_recognition() {
    let repo = repository_of("https://github.com/owner/repo").unwrap();
    assert_eq!(repo.host, "github.com");
    assert_eq!(repo.project, "owner/repo");
    assert_eq!(repo.url, "https://github.com/owner/repo.git");
    let page = repository_of("https://github.com/owner/repo/tree/main/pkg").unwrap();
    assert_eq!(page.project, "owner/repo");
    let gitlab = repository_of("https://gitlab.example.com/group/sub/proj/-/tree/main").unwrap();
    assert_eq!(gitlab.project, "group/sub/proj");
    assert!(repository_of("ssh://git@x.com/o/r").is_none());
    let manifest =
        manifest_repository(&json!({ "url": "https://github.com/o/r", "directory": "pkg/sub" }))
            .unwrap();
    assert_eq!(manifest.directory, "pkg/sub");
}

#[test]
fn tool_shaping() {
    // english truncation at 300 UTF-16 units.
    let long = "x".repeat(400);
    let text = LocalizedText::Plain(long);
    let truncated = english(Some(&text)).unwrap();
    assert!(truncated.ends_with('…'));
    assert_eq!(truncated.chars().count(), 301);
    // paging
    assert!(page_of(Some(0.0), Some(25.0)).is_ok());
    assert!(page_of(Some(-1.0), None).is_err());
    assert!(page_of(None, Some(101.0)).is_err());
    let items: Vec<i32> = (0..30).collect();
    let (slice, next) = paged(
        &items,
        Page {
            offset: 0,
            limit: 25,
        },
    );
    assert_eq!(slice.len(), 25);
    assert_eq!(next, Some(25));
    let (slice, next) = paged(
        &items,
        Page {
            offset: 25,
            limit: 25,
        },
    );
    assert_eq!(slice.len(), 5);
    assert_eq!(next, None);
    // index listing to the model
    assert!(can_list_index("https://market.example.com/index.json"));
    assert!(!can_list_index("git+https://user:pw@github.com/o/r"));
}

#[test]
fn version_result_shape() {
    let index = parse_market_index(
        &sample_index_json(),
        "https://market.example.com/index.json",
    )
    .unwrap();
    let entry = listing_of(&index.plugins[0], &[], &BTreeMap::new(), "1.0.0");
    let result = version_result(&entry.versions[0]);
    assert_eq!(result["version"], json!("1.1.0"));
    assert_eq!(result["published"], json!("2023-11-14T22:13:20.000Z"));
    assert_eq!(result["compatibility"], json!({ "compatible": true }));
    assert_eq!(result["install"]["target"], json!("alpha-plugin@1.1.0"));
}

#[test]
fn detail_wire_shape() {
    let detail = PluginDetail::Found {
        origin: PluginDetailOrigin::Readme,
        markdown: "# Hi".into(),
        document: "abc".into(),
    };
    let wire = dsh_prelude::serde_json::to_value(&detail).unwrap();
    assert_eq!(wire["status"], json!("found"));
    assert_eq!(wire["origin"], json!("readme"));
    let none = dsh_prelude::serde_json::to_value(&PluginDetail::None).unwrap();
    assert_eq!(none["status"], json!("none"));
}

struct MemoryFiles {
    key: String,
    files: std::collections::HashMap<String, Vec<u8>>,
}

impl MemoryFiles {
    fn new(key: &str, files: &[(&str, &str)]) -> Self {
        Self {
            key: key.to_string(),
            files: files
                .iter()
                .map(|(path, text)| ((*path).to_string(), text.as_bytes().to_vec()))
                .collect(),
        }
    }
}

#[dsh_prelude::async_trait]
impl crate::units::u099b::detail::DetailFiles for MemoryFiles {
    fn key(&self) -> &str {
        &self.key
    }

    async fn read(
        &self,
        path: &str,
        max_bytes: u64,
    ) -> Result<Option<Vec<u8>>, crate::units::u099b::detail::DetailFailure> {
        match self.files.get(path) {
            None => Ok(None),
            Some(bytes) => {
                if bytes.len() as u64 > max_bytes {
                    Err(crate::units::u099b::detail::DetailFailure::file_too_large(
                        path, max_bytes,
                    ))
                } else {
                    Ok(Some(bytes.clone()))
                }
            }
        }
    }

    async fn readme(
        &self,
        dir: &str,
        max_bytes: u64,
    ) -> Result<
        Option<crate::units::u099b::detail::FoundFile>,
        crate::units::u099b::detail::DetailFailure,
    > {
        use crate::units::u099b::detail::{join_path, readme_name};
        let prefix = if dir.is_empty() {
            String::new()
        } else {
            format!("{dir}/")
        };
        let names: Vec<String> = self
            .files
            .keys()
            .filter(|path| path.starts_with(&prefix) && !path[prefix.len()..].contains('/'))
            .map(|path| path[prefix.len()..].to_string())
            .collect();
        let Some(name) = readme_name(&names) else {
            return Ok(None);
        };
        let path = join_path(dir, &name);
        Ok(self
            .read(&path, max_bytes)
            .await?
            .map(|bytes| crate::units::u099b::detail::FoundFile { path, bytes }))
    }
}

#[tokio::test]
async fn package_document_selection() {
    use crate::units::u099b::detail::{PackageDocumentOrigin, read_package_document};
    // meta.detail in the display language wins over the README.
    let files = MemoryFiles::new(
        "mem:a",
        &[
            (
                "locale/zh-cn.json",
                r#"{"meta": {"detail": "docs/guide.md"}}"#,
            ),
            ("docs/guide.md", "# 指南"),
            ("README.md", "# Readme"),
        ],
    );
    let languages = language_chain("zh-CN").unwrap();
    let document = read_package_document(&files, "", &languages, 1024)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(document.origin, PackageDocumentOrigin::Locale);
    assert_eq!(document.markdown, "# 指南");
    // Without a locale detail, the README is the document.
    let plain = MemoryFiles::new("mem:b", &[("README.md", "# Readme")]);
    let document = read_package_document(&plain, "", &languages, 1024)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(document.origin, PackageDocumentOrigin::Readme);
    // A meta.detail naming a missing file is invalid, not absent.
    let broken = MemoryFiles::new(
        "mem:c",
        &[("locale/en.json", r#"{"meta": {"detail": "missing.md"}}"#)],
    );
    let outcome = read_package_document(&broken, "", &languages, 1024).await;
    assert!(outcome.is_err());
}

#[tokio::test]
async fn detail_reader_cache_and_images() {
    use crate::units::u099b::detail::{
        DetailLimits, DetailLocation, DetailReader, DetailRepository,
    };
    use std::sync::Arc;
    let files: Arc<dyn crate::units::u099b::detail::DetailFiles> = Arc::new(MemoryFiles::new(
        "mem:pkg",
        &[("README.md", "# Package"), ("shot.png", "png-bytes")],
    ));
    let limits = DetailLimits {
        max_document_bytes: 1024,
        max_image_bytes: 1024,
        ttl_ms: 60_000,
    };
    let mut reader = DetailReader::new(limits);
    let location = DetailLocation {
        files: Some(files),
        dir: String::new(),
        repository: DetailRepository::None,
    };
    let languages = vec!["en".to_string()];
    let no_repo = |_: &crate::units::u099b::detail::RepositoryRef| -> Option<Arc<dyn crate::units::u099b::detail::DetailFiles>> { None };
    let detail = reader
        .read(&location, &languages, false, &no_repo)
        .await
        .unwrap();
    let PluginDetail::Found {
        document, origin, ..
    } = detail.clone()
    else {
        panic!("expected found");
    };
    assert_eq!(origin, PluginDetailOrigin::Readme);
    assert_eq!(document.len(), 32);
    // The image beside the document resolves.
    let (_key, path, media) = reader.image_location(&document, "shot.png").unwrap();
    assert_eq!(path, "shot.png");
    assert_eq!(media, "image/png");
    // The cached read returns the same document.
    let cached = reader.cached(&location, &languages).unwrap().unwrap();
    assert_eq!(cached, detail);
}

#[test]
fn detail_file_request_parsing() {
    use crate::units::u099b::service::{DetailFileRequest, detail_file_request};
    match detail_file_request("document=abc&path=img%2Fx.png") {
        DetailFileRequest::Serve { document, path } => {
            assert_eq!(document, "abc");
            assert_eq!(path, "img/x.png");
        }
        _ => panic!("expected serve"),
    }
    assert!(matches!(
        detail_file_request("document=abc"),
        DetailFileRequest::Invalid
    ));
}

#[test]
fn set_indexes_normalization() {
    use crate::units::u099b::service::normalize_set_indexes;
    // Configured URLs are kept as written; new ones are normalized.
    let configured = vec!["https://market.example.com/index.json".to_string()];
    let urls = vec![
        "https://market.example.com/index.json".to_string(),
        "https://other.example.com".to_string(),
    ];
    let normalized = normalize_set_indexes(&configured, &urls).unwrap();
    assert_eq!(normalized[0], "https://market.example.com/index.json");
    assert_eq!(normalized[1], "https://other.example.com/");
    // Duplicates by canonical key are rejected.
    let dupes = vec![
        "https://a.example.com/".to_string(),
        "https://a.example.com".to_string(),
    ];
    assert!(normalize_set_indexes(&[], &dupes).is_err());
}

#[test]
fn detail_image_response_shaping() {
    use crate::units::u099b::detail_files::{
        DetailImage, detail_image_cache_control, detail_image_response,
    };
    let cache = detail_image_cache_control(600000);
    assert_eq!(cache, "private, max-age=600");
    let image = detail_image_response(
        Some(Ok(DetailImage {
            bytes: b"png".to_vec(),
            media_type: "image/png".into(),
        })),
        &cache,
    );
    assert_eq!(image.status, 200);
    assert_eq!(image.content_type, "image/png");
    assert_eq!(image.cache_control, cache);
    let missing = detail_image_response(None, &cache);
    assert_eq!(missing.status, 404);
    assert_eq!(missing.cache_control, "no-store");
    let denied = detail_image_response(Some(Err("denied")), &cache);
    assert_eq!(denied.status, 403);
    let invalid = detail_image_response(Some(Err("invalid")), &cache);
    assert_eq!(invalid.status, 400);
}

#[tokio::test]
async fn tool_execute_list_indexes() {
    use crate::units::u099b::tools::{MarketReader, ToolArgs, execute_tool};
    struct Stub;
    #[dsh_prelude::async_trait]
    impl MarketReader for Stub {
        async fn list_indexes(&self) -> Vec<(String, Option<LocalizedText>, Option<String>)> {
            vec![
                (
                    "https://market.example.com/index.json".into(),
                    Some(LocalizedText::Plain("Example".into())),
                    None,
                ),
                (
                    "git+https://user:pw@github.com/o/r".into(),
                    None,
                    Some("bad".into()),
                ),
            ]
        }
        async fn search(
            &self,
            _url: &str,
            _text: &str,
            _sort: MarketSort,
            _offset: u64,
            _limit: u64,
        ) -> Result<MarketSearchResult, crate::units::u099b::index_url::RemoteError> {
            unreachable!()
        }
        async fn entry(
            &self,
            _url: &str,
            _name: &str,
        ) -> Result<Option<MarketListingEntry>, crate::units::u099b::index_url::RemoteError>
        {
            unreachable!()
        }
    }
    let args = ToolArgs {
        action: "list_indexes".into(),
        ..Default::default()
    };
    let output = execute_tool(&args, &Stub).await.unwrap();
    let parsed: dsh_prelude::serde_json::Value =
        dsh_prelude::serde_json::from_str(&output).unwrap();
    // The invalid Git address, which may contain credentials, is filtered out.
    assert_eq!(parsed["indexes"].as_array().unwrap().len(), 1);
    assert_eq!(parsed["indexes"][0]["title"], json!("Example"));
}

#[test]
fn market_search_result_paging() {
    // nextOffset is null after the last page.
    let items: Vec<i32> = (0..10).collect();
    let (_slice, next) = paged(
        &items,
        Page {
            offset: 5,
            limit: 5,
        },
    );
    assert_eq!(next, None);
    let (_slice, next) = paged(
        &items,
        Page {
            offset: 4,
            limit: 5,
        },
    );
    assert_eq!(next, Some(9));
}
