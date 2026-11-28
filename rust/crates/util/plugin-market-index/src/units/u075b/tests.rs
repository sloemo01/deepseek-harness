use dsh_prelude::serde_json::{Value, json};

use super::*;

const INDEX_URL: &str = "https://market.example/dsh/index.json";
const COMMIT: &str = "3f9c2e1d8a4b6c0e7f1a2b3c4d5e6f708192a3b4";

fn npm_version(overrides: Value) -> Value {
    let mut base = json!({
        "version": "1.2.3",
        "publishTimestamp": 1790476800,
        "source": { "type": "npm" }
    });
    merge(&mut base, overrides);
    base
}

fn entry(overrides: Value) -> Value {
    let mut base = json!({
        "name": "@scope/dsh-foo",
        "versions": [npm_version(json!({}))]
    });
    merge(&mut base, overrides);
    base
}

fn document(overrides: Value) -> Value {
    let mut base = json!({
        "format": 1,
        "title": { "en": "Example Market", "zh": "示例市场" },
        "metadata": {
            "categories": { "productivity": { "title": "Productivity" } },
            "labels": {
                "official": { "title": { "en": "Official", "zh": "官方" } },
                "ui": { "title": "UI" }
            },
            "sortKeys": { "downloads": { "title": "Downloads", "order": "desc" } }
        },
        "plugins": [entry(json!({}))]
    });
    merge(&mut base, overrides);
    base
}

fn merge(base: &mut Value, overrides: Value) {
    if let (Value::Object(base), Value::Object(overrides)) = (base, overrides) {
        for (key, value) in overrides {
            base.insert(key, value);
        }
    }
}

fn rejection(value: &Value) -> MarketIndexError {
    parse_market_index(value, INDEX_URL).expect_err("index was accepted")
}

fn entry_rejection(overrides: Value) -> String {
    rejection(&document(json!({ "plugins": [entry(overrides)] }))).to_string()
}

fn version_rejection(overrides: Value) -> String {
    entry_rejection(json!({ "versions": [npm_version(overrides)] }))
}

#[test]
fn complete_index_normalizes_and_orders_versions() {
    let index = parse_market_index(
        &document(json!({
            "description": "Community bundles",
            "extra": true,
            "plugins": [entry(json!({
                "icon": "icons/foo.svg",
                "repository": { "url": "https://github.com/jane/dsh-plugins", "directory": "packages/foo", "type": "git" },
                "metadata": { "category": "productivity", "keywords": ["review"], "labels": ["official", "ui"], "sortKeys": { "downloads": 12 }, "extra": 1 },
                "unknown": "ignored",
                "versions": [
                    npm_version(json!({ "version": "1.2.3-rc.1", "publishTimestamp": 1 })),
                    npm_version(json!({ "source": { "type": "npm", "registry": "https://registry.example/", "note": "x" }, "engines": { "dsh": ">=0.2.0", "node": ">=22" } })),
                    npm_version(json!({ "version": "1.10.0", "publishTimestamp": 2, "engines": {} }))
                ]
            }))]
        })),
        INDEX_URL,
    )
    .unwrap();
    assert_eq!(index.format, 1);
    assert_eq!(
        index.plugins[0].icon.as_deref(),
        Some("https://market.example/dsh/icons/foo.svg")
    );
    assert_eq!(
        index.plugins[0]
            .versions
            .iter()
            .map(|version| version.version.as_str())
            .collect::<Vec<_>>(),
        vec!["1.10.0", "1.2.3", "1.2.3-rc.1"]
    );
    assert_eq!(
        index.plugins[0].metadata.category.as_deref(),
        Some("productivity")
    );
    assert_eq!(index.plugins[0].metadata.labels, vec!["official", "ui"]);
    assert_eq!(index.plugins[0].metadata.sort_keys["downloads"], 12.0);
    assert_eq!(
        index.plugins[0].repository,
        Some(MarketRepository {
            url: "https://github.com/jane/dsh-plugins".into(),
            directory: Some("packages/foo".into()),
        })
    );
    match &index.plugins[0].versions[1].source {
        MarketSource::Npm { registry } => {
            assert_eq!(registry.as_deref(), Some("https://registry.example/"));
        }
        MarketSource::Git { .. } => panic!("npm source became git"),
    }
    assert_eq!(
        index.plugins[0].versions[1].engines.dsh.as_deref(),
        Some(">=0.2.0")
    );
}

#[test]
fn metadata_nulls_and_freeform_keywords_normalize_like_typescript() {
    for metadata in [
        Value::Null,
        json!({}),
        json!({ "category": null, "keywords": null, "labels": null, "sortKeys": null }),
        json!({ "sortKeys": { "downloads": null } }),
    ] {
        let index = parse_market_index(
            &document(json!({ "plugins": [entry(json!({ "metadata": metadata }))] })),
            INDEX_URL,
        )
        .unwrap();
        assert_eq!(index.plugins[0].metadata, MarketPluginMetadata::default());
    }
    let keywords = vec!["market-specific", " npm ", "中文", "", "market-specific"]
        .into_iter()
        .map(str::to_owned)
        .collect::<Vec<_>>();
    let index = parse_market_index(
        &json!({
            "format": 1,
            "title": "Keywords",
            "plugins": [entry(json!({ "metadata": { "keywords": keywords.clone() } }))]
        }),
        INDEX_URL,
    )
    .unwrap();
    assert_eq!(index.plugins[0].metadata.keywords, keywords);
    let zero = parse_market_index(
        &document(json!({
            "plugins": [entry(json!({
                "metadata": { "sortKeys": { "downloads": 0 } }
            }))]
        })),
        INDEX_URL,
    )
    .unwrap();
    assert_eq!(zero.plugins[0].metadata.sort_keys["downloads"], 0.0);
}

#[test]
fn exact_error_paths_and_messages_match_validator_rules() {
    assert_eq!(rejection(&json!([])).to_string(), "$ must be an object");
    assert_eq!(
        rejection(&document(json!({ "format": 2 }))).path,
        "$.format"
    );
    assert_eq!(
        rejection(&document(json!({ "title": "  " }))).to_string(),
        "$.title must be a string with a non-whitespace character"
    );
    assert_eq!(
        rejection(&document(json!({ "title": { "zh": "市场" } }))).to_string(),
        "$.title must contain en"
    );
    assert_eq!(
        rejection(&document(json!({ "title": { "EN": "Market" } }))).to_string(),
        "$.title.EN must be keyed by a lowercase language id"
    );
    assert_eq!(
        rejection(&document(
            json!({ "metadata": { "sortKeys": { "a": { "title": "A", "order": "up" } } } })
        ))
        .to_string(),
        "$.metadata.sortKeys.a.order must be \"asc\" or \"desc\""
    );
    assert_eq!(
        entry_rejection(json!({ "name": "Bad Name" })),
        "$.plugins[0].name must be a valid npm package name"
    );
    assert_eq!(
        entry_rejection(json!({ "versions": [] })),
        "$.plugins[0].versions must be a non-empty array"
    );
    assert_eq!(
        version_rejection(json!({ "version": "^1.2.3" })),
        "$.plugins[0].versions[0].version must be an exact SemVer version"
    );
    for publish_timestamp in [json!("1"), json!(1.5), json!(-1), json!(1e11)] {
        assert_eq!(
            version_rejection(json!({ "publishTimestamp": publish_timestamp })),
            "$.plugins[0].versions[0].publishTimestamp must be an integer number of Unix seconds in [0, 10^11)"
        );
    }
    assert_eq!(
        version_rejection(json!({ "engines": { "dsh": "workspace:*" } })),
        "$.plugins[0].versions[0].engines.dsh must not be a workspace: range"
    );
    assert_eq!(
        version_rejection(json!({ "engines": { "dsh": "broken" } })),
        "$.plugins[0].versions[0].engines.dsh must be a SemVer range"
    );
}

#[test]
fn malformed_sources_and_icons_are_rejected() {
    let at = "$.plugins[0].versions[0].source";
    assert_eq!(
        version_rejection(json!({ "source": { "type": "tarball" } })),
        format!("{at}.type must be \"npm\" or \"git\"")
    );
    assert_eq!(
        version_rejection(
            json!({ "source": { "type": "npm", "registry": "https://registry.example/?a=1" } })
        ),
        format!("{at}.registry must not contain a query or fragment")
    );
    assert_eq!(
        version_rejection(
            json!({ "source": { "type": "git", "url": "https://GitHub.com/o/r", "commit": COMMIT } })
        ),
        format!("{at}.url must be a canonical URL")
    );
    assert_eq!(
        version_rejection(
            json!({ "source": { "type": "git", "url": "https://github.com/o/r", "commit": COMMIT.to_uppercase() } })
        ),
        format!("{at}.commit must be a lowercase 40-hex-digit commit SHA")
    );
    assert_eq!(
        entry_rejection(json!({ "icon": "data:image/gif;base64,R0lG" })),
        "$.plugins[0].icon must be a base64 SVG, PNG, JPEG, or WebP data URL"
    );
    assert_eq!(
        entry_rejection(json!({ "icon": "http://cdn.example/a.png" })),
        "$.plugins[0].icon must resolve to https or the index origin"
    );
    assert_eq!(
        entry_rejection(json!({ "metadata": { "labels": ["official", "official"] } })),
        "$.plugins[0].metadata.labels must not repeat a label"
    );
    assert_eq!(
        entry_rejection(json!({ "metadata": { "sortKeys": { "rating": 1 } } })),
        "$.plugins[0].metadata.sortKeys.rating references undeclared id \"rating\""
    );
}

#[test]
fn icon_resolution_accepts_https_same_origin_and_data_urls() {
    let index = parse_market_index(
        &document(json!({
            "plugins": [
                entry(json!({ "name": "a", "icon": "https://cdn.example/a.png" })),
                entry(json!({ "name": "b", "icon": "/b.png" })),
                entry(json!({ "name": "c", "icon": "data:image/svg+xml;base64,PHN2Zz4=" }))
            ]
        })),
        "http://127.0.0.1:8080/index.json",
    )
    .unwrap();
    assert_eq!(
        index
            .plugins
            .iter()
            .map(|plugin| plugin.icon.as_deref().unwrap())
            .collect::<Vec<_>>(),
        vec![
            "https://cdn.example/a.png",
            "http://127.0.0.1:8080/b.png",
            "data:image/svg+xml;base64,PHN2Zz4="
        ]
    );
    assert_eq!(
        parse_market_index(
            &document(json!({ "plugins": [entry(json!({ "icon": "a.png" }))] })),
            "file:///srv/index.json"
        )
        .unwrap_err()
        .to_string(),
        "$.plugins[0].icon must resolve to https or the index origin"
    );
}

#[test]
fn install_targets_pin_exact_npm_versions_and_git_commits() {
    let npm = MarketVersion {
        version: "1.2.3".into(),
        publish_timestamp: 0,
        source: MarketSource::Npm {
            registry: Some("https://r.example/".into()),
        },
        engines: MarketEngines::default(),
    };
    assert_eq!(
        market_install_target("@s/dsh-foo", &npm),
        MarketInstallTarget {
            spec: "@s/dsh-foo@1.2.3".into(),
            registry: Some("https://r.example/".into()),
        }
    );
    let git = MarketVersion {
        version: "1.0.0".into(),
        publish_timestamp: 0,
        source: MarketSource::Git {
            url: "https://gitlab.example/g/s/r.git".into(),
            commit: COMMIT.into(),
            path: Some("packages/a".into()),
        },
        engines: MarketEngines::default(),
    };
    assert_eq!(
        market_install_target("a", &git).spec,
        format!("git+https://gitlab.example/g/s/r.git#{COMMIT}&path:/packages/a")
    );
}

#[test]
fn validated_records_serialize_in_format_one_json_shape() {
    let version = MarketVersion {
        version: "1.0.0".into(),
        publish_timestamp: 0,
        source: MarketSource::Git {
            url: "https://github.com/o/r".into(),
            commit: COMMIT.into(),
            path: None,
        },
        engines: MarketEngines {
            dsh: Some(">=1".into()),
        },
    };
    assert_eq!(
        dsh_prelude::serde_json::to_value(&version).unwrap(),
        json!({
            "version": "1.0.0",
            "publishTimestamp": 0,
            "source": { "type": "git", "url": "https://github.com/o/r", "commit": COMMIT },
            "engines": { "dsh": ">=1" }
        })
    );
    assert_eq!(
        dsh_prelude::serde_json::to_value(MarketSortKeyDeclaration {
            title: dsh_util_package_manifest::LocalizedText::Plain("Downloads".into()),
            order: MarketSortOrder::Desc,
        })
        .unwrap(),
        json!({ "title": "Downloads", "order": "desc" })
    );
}

#[test]
fn proto_ids_are_ordinary_data_keys() {
    let raw = r#"{"format":1,"title":"T","metadata":{"labels":{"__proto__":{"title":"Proto"}},"sortKeys":{"__proto__":{"title":"P","order":"asc"}}},"plugins":[{"name":"a","versions":[{"version":"1.0.0","publishTimestamp":0,"source":{"type":"npm"}}],"metadata":{"labels":["__proto__"],"sortKeys":{"__proto__":3}}}]}"#;
    let value: Value = dsh_prelude::serde_json::from_str(raw).unwrap();
    let index = parse_market_index(&value, INDEX_URL).unwrap();
    assert_eq!(index.plugins[0].metadata.labels, vec!["__proto__"]);
    assert_eq!(index.plugins[0].metadata.sort_keys["__proto__"], 3.0);
}

#[test]
fn recognizes_git_index_addresses() {
    for (address, expected) in [
        (
            "https://raw.githubusercontent.com/team/plugins/main/index.json",
            false,
        ),
        ("https://cdn.example/plugins.json", false),
        ("https://github.com/team/plugins.json", true),
        ("https://git.example/team/plugins.git", true),
        ("ssh://git@git.example:2222/team/plugins.git", true),
        ("git@github.com:team/plugins.git", true),
        ("git+https://git.example/team/plugins", true),
        ("https://git.example/team/plugins", false),
        (
            "https://github.com/team/plugins/blob/main/index.json",
            false,
        ),
        ("file:///tmp/index.json", false),
        ("not an address", false),
    ] {
        assert_eq!(
            is_git_market_index_source_address(address),
            expected,
            "{address}"
        );
    }
}

#[test]
fn canonicalizes_git_source_options_out_of_clone_url() {
    let source = git_market_index_source(
        "git@github.com:team/plugins",
        Some("market/index.json"),
        Some("release/stable"),
    )
    .unwrap();
    assert_eq!(
        source,
        "git+ssh://git@github.com/team/plugins.git?path=market%2Findex.json&ref=release%2Fstable"
    );
    assert_eq!(
        parse_git_market_index_source(&source).unwrap(),
        GitMarketIndexSource {
            url: source.clone(),
            repository: "ssh://git@github.com/team/plugins.git".into(),
            path: "market/index.json".into(),
            r#ref: Some("release/stable".into()),
        }
    );
    assert_eq!(
        git_market_index_source("https://github.com/team/plugins/", Some("index.json"), None)
            .unwrap(),
        "git+https://github.com/team/plugins.git"
    );
    assert_eq!(
        parse_git_market_index_source(
            &git_market_index_source(
                "https://github.com/team/plugins",
                None,
                Some(&"A".repeat(40))
            )
            .unwrap()
        )
        .unwrap()
        .r#ref,
        Some("a".repeat(40))
    );
}

#[test]
fn rejects_unsupported_git_index_addresses() {
    for address in [
        "git+http://git.example/team/plugins",
        "git+https://user:token@git.example/team/plugins",
        "git+ssh://git:token@git.example/team/plugins",
        "git+https://github.com/team/plugins/blob/main/index.json",
        "git+https://git.example/team/plugins?token=secret",
        "git+https://git.example/team/plugins?path=..%2Findex.json",
        "git+https://git.example/team/plugins?ref=main%3Arefs%2Fheads%2Fother",
        "git+https://git.example/team/plugins?ref=main&ref=other",
        "git+https://git.example/team/plugins?ref=-main",
        "git+https://git.example/",
    ] {
        assert!(parse_git_market_index_source(address).is_err(), "{address}");
    }
}

#[test]
fn git_indexes_require_absolute_https_icons() {
    let url = git_market_index_source("https://github.com/team/plugins", None, None).unwrap();
    let index = |icon: &str| {
        json!({
            "format": 1,
            "title": "Catalog",
            "plugins": [{
                "name": "plugin",
                "icon": icon,
                "versions": [{ "version": "1.0.0", "publishTimestamp": 1, "source": { "type": "npm" } }]
            }]
        })
    };
    assert_eq!(
        parse_market_index(&index("https://cdn.example/icon.svg"), &url)
            .unwrap()
            .plugins[0]
            .icon
            .as_deref(),
        Some("https://cdn.example/icon.svg")
    );
    assert_eq!(
        parse_market_index(&index("icon.svg"), &url)
            .unwrap_err()
            .to_string(),
        "$.plugins[0].icon Git indexes require an absolute HTTPS or inline icon URL"
    );
}
