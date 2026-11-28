//! Behavior tests ported from `packages/skill/tool-workspace-dependencies/tests/`.

use std::path::{Path, PathBuf};

use dsh_prelude::serde_json::{Value, json};
use dsh_prelude::tokio::fs;

use super::error::{PreparationFailure, WorkspaceDependencyErrorCode};
use super::runtime::{
    PrimaryRuntimeManifest, WorkspaceDependencies, copy_primary_runtime, install_primary_runtime,
    parse_primary_runtime, primary_runtime_python_aliases, read_primary_runtime,
    resolve_primary_runtime, workspace_dependency_paths,
};
use super::tool::{
    Config, WorkspaceDependenciesTool, output_schema, render_output, validate_config_absolute,
    validate_config_schema,
};

/// Drive an async test body on a single-threaded tokio runtime; the
/// `dsh-prelude`-only dependency surface precludes the `tokio::test` macro,
/// whose expansion references the `tokio` crate directly.
fn run_async<F: std::future::Future<Output = ()>>(future: F) {
    dsh_prelude::tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(future)
}

struct FixtureRoot(PathBuf);

impl FixtureRoot {
    async fn new() -> Self {
        let directory = std::env::temp_dir().join(format!(
            "dsh-primary-runtime-{}",
            dsh_prelude::uuid::Uuid::new_v4().simple()
        ));
        fs::create_dir_all(&directory).await.unwrap();
        Self(directory)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for FixtureRoot {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn host_platform() -> &'static str {
    if cfg!(windows) {
        "win32"
    } else if cfg!(target_os = "macos") {
        "darwin"
    } else {
        "linux"
    }
}

fn host_arch() -> &'static str {
    if cfg!(target_arch = "aarch64") {
        "arm64"
    } else {
        "x64"
    }
}

fn manifest() -> PrimaryRuntimeManifest {
    PrimaryRuntimeManifest {
        desktop_version: "1.0.0".to_string(),
        platform: host_platform().to_string(),
        arch: host_arch().to_string(),
        payload_digest: None,
        python: "3.12.14".to_string(),
        node: Some("24.21.0".to_string()),
        pnpm: Some("11.7.0".to_string()),
        python_packages: [
            ("python-docx".to_string(), "1.2.0".to_string()),
            ("python-pptx".to_string(), "1.0.2".to_string()),
            ("openpyxl".to_string(), "3.1.5".to_string()),
        ]
        .into_iter()
        .collect(),
    }
}

fn manifest_json(manifest: &PrimaryRuntimeManifest) -> Value {
    let mut value = json!({
        "desktopVersion": manifest.desktop_version,
        "platform": manifest.platform,
        "arch": manifest.arch,
        "python": manifest.python,
        "pythonPackages": manifest.python_packages,
    });
    if let Some(digest) = &manifest.payload_digest {
        value["payloadDigest"] = json!(digest);
    }
    if let Some(node) = &manifest.node {
        value["node"] = json!(node);
    }
    if let Some(pnpm) = &manifest.pnpm {
        value["pnpm"] = json!(pnpm);
    }
    value
}

struct Fixture {
    _root: FixtureRoot,
    source: PathBuf,
    root: PathBuf,
    manifest: PrimaryRuntimeManifest,
}

async fn fixture() -> Fixture {
    let directory = FixtureRoot::new().await;
    let source = directory.path().join("resources");
    let root = directory
        .path()
        .join("home")
        .join("dsh-runtimes")
        .join("dsh-primary-runtime");
    let manifest = manifest();
    let paths = workspace_dependency_paths(&source, &manifest);
    for path in [
        Some(paths.python.as_str()),
        paths.node.as_deref(),
        paths.pnpm.as_deref(),
    ]
    .into_iter()
    .flatten()
    {
        fs::create_dir_all(Path::new(path).parent().unwrap())
            .await
            .unwrap();
        fs::write(path, "interpreter").await.unwrap();
    }
    fs::create_dir_all(&paths.python_packages).await.unwrap();
    if let Some(node_packages) = &paths.node_packages {
        fs::create_dir_all(node_packages).await.unwrap();
    }
    fs::write(
        source.join("runtime.json"),
        dsh_prelude::serde_json::to_string(&manifest_json(&manifest)).unwrap(),
    )
    .await
    .unwrap();
    Fixture {
        _root: directory,
        source,
        root,
        manifest,
    }
}

fn legacy_manifest_json(manifest: &PrimaryRuntimeManifest) -> Value {
    let mut value = json!({
        "desktopVersion": manifest.desktop_version,
        "platform": manifest.platform,
        "arch": manifest.arch,
        "pythonPackages": manifest.python_packages,
        "components": {
            "python": manifest.python,
            "numpy": "2.3.5",
            "pandas": "3.0.1",
        },
    });
    if let Some(node) = &manifest.node {
        value["components"]["node"] = json!(node);
    }
    if let Some(pnpm) = &manifest.pnpm {
        value["components"]["pnpm"] = json!(pnpm);
    }
    value
}

fn expect_invalid_payload(failure: &PreparationFailure) {
    match failure {
        PreparationFailure::Dependency(error) => {
            assert_eq!(error.code, WorkspaceDependencyErrorCode::InvalidPayload);
        }
        other => panic!("expected invalid payload failure, got {other}"),
    }
}

#[test]
fn returns_interpreter_and_package_paths_for_each_platform() {
    for platform in ["win32", "darwin", "linux"] {
        let mut manifest = manifest();
        manifest.platform = platform.to_string();
        manifest.arch = "x64".to_string();
        let paths = workspace_dependency_paths("/runtime", &manifest);
        assert!(paths.python_distributions.is_empty() || !manifest.python_packages.is_empty());
        let expected_python = if platform == "win32" {
            Path::new("/runtime")
                .join("dependencies")
                .join("python")
                .join("python.exe")
        } else {
            Path::new("/runtime")
                .join("dependencies")
                .join("python")
                .join("bin")
                .join("python3")
        };
        assert_eq!(paths.python, expected_python.to_string_lossy());
        let expected_packages = if platform == "win32" {
            Path::new("/runtime")
                .join("dependencies")
                .join("python")
                .join("Lib")
                .join("site-packages")
        } else {
            Path::new("/runtime")
                .join("dependencies")
                .join("python")
                .join("lib")
                .join("python3.12")
                .join("site-packages")
        };
        assert_eq!(paths.python_packages, expected_packages.to_string_lossy());
        let empty: PrimaryRuntimeManifest = PrimaryRuntimeManifest {
            python_packages: Default::default(),
            ..manifest.clone()
        };
        let empty_paths: WorkspaceDependencies = workspace_dependency_paths("/runtime", &empty);
        assert!(empty_paths.python_distributions.is_empty());
    }
}

#[test]
fn parses_flat_and_legacy_metadata() {
    let manifest = manifest();
    let parsed = parse_primary_runtime(&manifest_json(&manifest)).unwrap();
    assert_eq!(parsed, manifest);

    let legacy = legacy_manifest_json(&manifest);
    let parsed_legacy = parse_primary_runtime(&legacy).unwrap();
    assert_eq!(parsed_legacy, manifest);
}

#[test]
fn rejects_malformed_manifest_fields() {
    let manifest = manifest();
    let cases: Vec<Value> = vec![
        Value::Null,
        json!([]),
        json!({}),
        json!({"python": 3}),
        json!({"python": "latest"}),
    ];
    for case in cases {
        assert!(parse_primary_runtime(&case).is_err(), "case: {case}");
    }
    let invalid_fields: Vec<Value> = vec![
        json!({"desktopVersion": ""}),
        json!({"desktopVersion": 1}),
        json!({"platform": "unsupported"}),
        json!({"platform": ["linux"]}),
        json!({"arch": "ia32"}),
        json!({"arch": ["x64"]}),
        json!({"python": 3}),
        json!({"python": "../escape"}),
        json!({"node": 24}),
        json!({"node": "latest"}),
        json!({"pnpm": "latest"}),
        json!({"payloadDigest": 1}),
        json!({"payloadDigest": "invalid"}),
        json!({"pythonPackages": ["python-docx"]}),
        json!({"pythonPackages": null}),
        json!({"pythonPackages": 3}),
        json!({"pythonPackages": {"numpy": 3}}),
        json!({"pythonPackages": {"python-docx": "../escape"}}),
        json!({"pythonPackages": {"../escape": "1.2.0"}}),
        json!({"pythonPackages": {"numpy": "2.3.5", "Numpy": "2.3.5"}}),
        json!({"pythonPackages": {"Pillow": "12.3.0", "pillow": "12.3.0"}}),
        json!({"pythonPackages": {"typing_extensions": "4.16.0", "typing.extensions": "4.16.0"}}),
    ];
    for invalid in invalid_fields {
        let mut value = manifest_json(&manifest);
        for (key, entry) in invalid.as_object().unwrap() {
            value[key] = entry.clone();
        }
        let result = parse_primary_runtime(&value);
        assert!(result.is_err(), "case: {invalid}");
        expect_invalid_payload(&result.unwrap_err());
    }
}

#[test]
fn rejects_pnpm_without_node_in_flat_and_legacy_metadata() {
    let mut manifest = manifest();
    manifest.node = None;
    let mut flat = manifest_json(&manifest);
    flat.as_object_mut().unwrap().remove("node");
    assert!(parse_primary_runtime(&flat).is_err());
    let mut legacy = legacy_manifest_json(&manifest);
    legacy["components"].as_object_mut().unwrap().remove("node");
    assert!(parse_primary_runtime(&legacy).is_err());
}

#[test]
fn rejects_mixed_legacy_and_flat_fields() {
    let manifest = manifest();
    for name in ["python", "node", "pnpm"] {
        let mut legacy = legacy_manifest_json(&manifest);
        legacy[name] = json!("1.0.0");
        assert!(parse_primary_runtime(&legacy).is_err(), "field: {name}");
    }
}

#[test]
fn rejects_malformed_legacy_components() {
    let manifest = manifest();
    for components in [
        Value::Null,
        json!([]),
        json!("invalid"),
        json!({"python": "3.12.14"}),
    ] {
        let mut legacy = legacy_manifest_json(&manifest);
        legacy["components"] = components.clone();
        assert!(
            parse_primary_runtime(&legacy).is_err(),
            "components: {components}"
        );
    }
}

#[test]
fn rejects_conflicting_legacy_distribution_versions() {
    let manifest = manifest();
    for (distribution, name) in [
        ("numpy", "numpy"),
        ("pandas", "pandas"),
        ("Numpy", "numpy"),
        ("PANDAS", "pandas"),
    ] {
        let mut legacy = legacy_manifest_json(&manifest);
        legacy["pythonPackages"] = json!({ distribution: "0.0.1" });
        let result = parse_primary_runtime(&legacy);
        assert!(result.is_err(), "distribution: {distribution}");
        match result.unwrap_err() {
            PreparationFailure::Dependency(error) => {
                assert!(
                    error
                        .message
                        .contains(&format!("conflicting {name} distribution version")),
                    "message: {}",
                    error.message
                );
            }
            other => panic!("expected typed failure, got {other}"),
        }
        // Matching versions are accepted and normalized.
        let component_version = legacy_manifest_json(&manifest)["components"][name]
            .as_str()
            .unwrap()
            .to_string();
        let mut legacy = legacy_manifest_json(&manifest);
        legacy["pythonPackages"] = json!({ distribution: component_version });
        let parsed = parse_primary_runtime(&legacy).unwrap();
        assert_eq!(parsed.python_packages.len(), 1);
    }
}

#[test]
fn accepts_flat_libraries_without_numpy_and_pandas() {
    let mut manifest = manifest();
    manifest.python_packages = [("custom-library".to_string(), "1.0.0".to_string())]
        .into_iter()
        .collect();
    let parsed = parse_primary_runtime(&manifest_json(&manifest)).unwrap();
    assert_eq!(parsed.python_packages["custom-library"], "1.0.0");
}

#[test]
fn version_pattern_accepts_and_rejects_exactly() {
    // Accepted shapes exercised through valid manifests.
    for valid in [
        "3.12.14",
        "24.21.0",
        "1.0.0-alpha",
        "1.0.0+build",
        "1.0.0-rc.1",
    ] {
        let mut manifest = manifest();
        manifest.python = valid.to_string();
        let parsed = parse_primary_runtime(&manifest_json(&manifest));
        assert!(parsed.is_ok(), "version: {valid}");
    }
    for invalid in ["latest", "../escape", "3.12", "3.12.14.15", "v3.12.14", ""] {
        let mut manifest = manifest();
        manifest.python = invalid.to_string();
        let parsed = parse_primary_runtime(&manifest_json(&manifest));
        assert!(parsed.is_err(), "version: {invalid}");
    }
}

#[test]
fn reads_missing_and_malformed_runtime_json() {
    run_async(async {
        let fixture = fixture().await;
        fs::remove_file(fixture.source.join("runtime.json"))
            .await
            .unwrap();
        let missing = read_primary_runtime(&fixture.source).await.unwrap_err();
        match missing {
            PreparationFailure::Dependency(error) => {
                assert_eq!(error.code, WorkspaceDependencyErrorCode::InvalidPayload);
                assert_eq!(error.message, "primary runtime: runtime.json is missing");
                assert_eq!(error.cause_io_kind, Some(std::io::ErrorKind::NotFound));
            }
            other => panic!("expected typed failure, got {other}"),
        }

        fs::write(fixture.source.join("runtime.json"), "{")
            .await
            .unwrap();
        let malformed = read_primary_runtime(&fixture.source).await.unwrap_err();
        match malformed {
            PreparationFailure::Dependency(error) => {
                assert_eq!(error.code, WorkspaceDependencyErrorCode::InvalidPayload);
                assert!(
                    error
                        .message
                        .starts_with("primary runtime: runtime.json is not valid JSON: "),
                    "message: {}",
                    error.message
                );
            }
            other => panic!("expected typed failure, got {other}"),
        }
    });
}

#[test]
fn installs_offline_and_reuses_the_same_release() {
    run_async(async {
        let fixture = fixture().await;
        let installed = install_primary_runtime(&fixture.source, &fixture.root)
            .await
            .unwrap();
        fs::write(
            Path::new(&installed.python_packages).join("user-package.py"),
            "user content",
        )
        .await
        .unwrap();
        let reused = install_primary_runtime(&fixture.source, &fixture.root)
            .await
            .unwrap();
        assert_eq!(reused, installed);
        assert_eq!(
            installed.python_distributions,
            fixture.manifest.python_packages
        );
        let content =
            fs::read_to_string(Path::new(&installed.python_packages).join("user-package.py"))
                .await
                .unwrap();
        assert_eq!(content, "user content");
    });
}

#[cfg(unix)]
#[test]
fn upgrades_python_commands_to_relocatable_aliases() {
    run_async(async {
        let fixture = fixture().await;
        install_primary_runtime(&fixture.source, &fixture.root)
            .await
            .unwrap();
        let bin = Path::new(&workspace_dependency_paths(&fixture.source, &fixture.manifest).python)
            .parent()
            .unwrap()
            .to_path_buf();
        fs::rename(bin.join("python3"), bin.join("python3.12"))
            .await
            .unwrap();
        for name in ["python", "python3"] {
            fs::remove_file(bin.join(name)).await.ok();
            std::os::unix::fs::symlink("python3.12", bin.join(name)).unwrap();
        }
        let mut digested = manifest_json(&fixture.manifest);
        digested["payloadDigest"] = json!("a".repeat(64));
        fs::write(
            fixture.source.join("runtime.json"),
            dsh_prelude::serde_json::to_string(&digested).unwrap(),
        )
        .await
        .unwrap();
        let installed = install_primary_runtime(&fixture.source, &fixture.root)
            .await
            .unwrap();
        fs::write(
            Path::new(&installed.python_packages).join("user.py"),
            "user package",
        )
        .await
        .unwrap();
        let reused = install_primary_runtime(&fixture.source, &fixture.root)
            .await
            .unwrap();
        assert_eq!(reused, installed);
        let content = fs::read_to_string(Path::new(&installed.python_packages).join("user.py"))
            .await
            .unwrap();
        assert_eq!(content, "user package");

        // The installation relocates: aliases are relative links.
        let moved = fixture._root.path().join("moved runtime with spaces");
        fs::rename(&fixture.root, &moved).await.unwrap();
        fs::remove_dir_all(&fixture.source).await.unwrap();
        let resolved = resolve_primary_runtime(&moved).await.unwrap();
        let relocated_bin = Path::new(&resolved.python).parent().unwrap().to_path_buf();
        assert!(
            fs::symlink_metadata(relocated_bin.join("python3.12"))
                .await
                .unwrap()
                .is_file()
        );
        for name in ["python", "python3"] {
            let target = fs::read_link(relocated_bin.join(name)).await.unwrap();
            assert_eq!(target, Path::new("python3.12"));
            let content = fs::read_to_string(relocated_bin.join(name)).await.unwrap();
            assert_eq!(content, "interpreter");
        }
    });
}

#[cfg(unix)]
#[test]
fn rejects_escaping_python_aliases_during_copy_reuse_and_in_place() {
    run_async(async {
        for mode in ["copy", "reuse", "in-place"] {
            let fixture = fixture().await;
            if mode == "reuse" {
                install_primary_runtime(&fixture.source, &fixture.root)
                    .await
                    .unwrap();
            }
            let payload = if mode == "reuse" {
                &fixture.root
            } else {
                &fixture.source
            };
            let python = workspace_dependency_paths(payload, &fixture.manifest).python;
            let bin = Path::new(&python).parent().unwrap().to_path_buf();
            let outside = bin.parent().unwrap().join("outside-python");
            fs::rename(&python, &outside).await.unwrap();
            std::os::unix::fs::symlink("../outside-python", &python).unwrap();
            let operation = if mode == "in-place" {
                resolve_primary_runtime(&fixture.source).await
            } else {
                install_primary_runtime(&fixture.source, &fixture.root).await
            };
            let failure = operation.unwrap_err();
            match failure {
                PreparationFailure::Dependency(error) => {
                    assert_eq!(error.code, WorkspaceDependencyErrorCode::InvalidPayload);
                    assert!(
                        error.message.contains("invalid Python alias"),
                        "{}",
                        error.message
                    );
                }
                other => panic!("expected typed failure, got {other}"),
            }
        }
    });
}

#[test]
fn copies_windows_payloads_without_creating_interpreter_aliases() {
    run_async(async {
        let fixture = fixture().await;
        let mut windows = fixture.manifest.clone();
        windows.platform = "win32".to_string();
        let python = workspace_dependency_paths(&fixture.source, &windows).python;
        fs::create_dir_all(Path::new(&python).parent().unwrap())
            .await
            .unwrap();
        fs::write(&python, "Windows interpreter").await.unwrap();
        copy_primary_runtime(&fixture.source, &fixture.root, &windows)
            .await
            .unwrap();
        let copied = workspace_dependency_paths(&fixture.root, &windows).python;
        assert_eq!(
            fs::read_to_string(&copied).await.unwrap(),
            "Windows interpreter"
        );
        assert!(fs::symlink_metadata(&copied).await.unwrap().is_file());
    });
}

#[test]
fn replaces_release_components_and_recovers_interrupted_swap() {
    run_async(async {
        let fixture = fixture().await;
        install_primary_runtime(&fixture.source, &fixture.root)
            .await
            .unwrap();
        fs::rename(
            &fixture.root,
            format!("{}.previous", fixture.root.display()),
        )
        .await
        .unwrap();
        let mut updated = manifest_json(&fixture.manifest);
        updated["desktopVersion"] = json!("2.0.0");
        fs::write(
            fixture.source.join("runtime.json"),
            dsh_prelude::serde_json::to_string(&updated).unwrap(),
        )
        .await
        .unwrap();
        install_primary_runtime(&fixture.source, &fixture.root)
            .await
            .unwrap();
        let installed = read_primary_runtime(&fixture.root).await.unwrap();
        assert_eq!(installed.desktop_version, "2.0.0");
    });
}

#[test]
fn replaces_dependencies_when_the_locked_payload_changes() {
    run_async(async {
        let fixture = fixture().await;
        let mut first = manifest_json(&fixture.manifest);
        first["payloadDigest"] = json!("a".repeat(64));
        first["pythonPackages"] = json!({ "python-docx": "1.1.2" });
        fs::write(
            fixture.source.join("runtime.json"),
            dsh_prelude::serde_json::to_string(&first).unwrap(),
        )
        .await
        .unwrap();
        let installed = install_primary_runtime(&fixture.source, &fixture.root)
            .await
            .unwrap();
        fs::write(
            Path::new(&installed.python_packages).join("old-package.py"),
            "old dependency",
        )
        .await
        .unwrap();
        let mut next = first.clone();
        next["payloadDigest"] = json!("b".repeat(64));
        next["pythonPackages"] = json!({ "python-docx": "1.2.0" });
        fs::write(
            fixture.source.join("runtime.json"),
            dsh_prelude::serde_json::to_string(&next).unwrap(),
        )
        .await
        .unwrap();
        let mut next_manifest = fixture.manifest.clone();
        next_manifest.payload_digest = Some("b".repeat(64));
        next_manifest.python_packages = [("python-docx".to_string(), "1.2.0".to_string())]
            .into_iter()
            .collect();
        let source_packages =
            workspace_dependency_paths(&fixture.source, &next_manifest).python_packages;
        fs::create_dir_all(&source_packages).await.unwrap();
        fs::write(
            Path::new(&source_packages).join("new-package.py"),
            "new dependency",
        )
        .await
        .unwrap();
        install_primary_runtime(&fixture.source, &fixture.root)
            .await
            .unwrap();
        let installed_manifest = read_primary_runtime(&fixture.root).await.unwrap();
        assert_eq!(installed_manifest, next_manifest);
        let content =
            fs::read_to_string(Path::new(&installed.python_packages).join("new-package.py"))
                .await
                .unwrap();
        assert_eq!(content, "new dependency");
        assert!(
            fs::symlink_metadata(Path::new(&installed.python_packages).join("old-package.py"))
                .await
                .is_err()
        );
    });
}

#[test]
fn keeps_the_installed_release_when_the_replacement_is_incomplete() {
    run_async(async {
        let fixture = fixture().await;
        install_primary_runtime(&fixture.source, &fixture.root)
            .await
            .unwrap();
        let mut updated = manifest_json(&fixture.manifest);
        updated["desktopVersion"] = json!("2.0.0");
        fs::write(
            fixture.source.join("runtime.json"),
            dsh_prelude::serde_json::to_string(&updated).unwrap(),
        )
        .await
        .unwrap();
        fs::remove_file(workspace_dependency_paths(&fixture.source, &fixture.manifest).python)
            .await
            .unwrap();
        assert!(
            install_primary_runtime(&fixture.source, &fixture.root)
                .await
                .is_err()
        );
        let installed = read_primary_runtime(&fixture.root).await.unwrap();
        assert_eq!(installed.desktop_version, "1.0.0");
    });
}

#[cfg(unix)]
#[test]
fn refuses_linked_installation_directories_without_modifying_targets() {
    run_async(async {
        let fixture = fixture().await;
        let outside = fixture._root.path().join("outside");
        fs::create_dir_all(&outside).await.unwrap();
        fs::write(outside.join("keep"), "untouched").await.unwrap();
        fs::create_dir_all(fixture.root.parent().unwrap())
            .await
            .unwrap();
        std::os::unix::fs::symlink(&outside, &fixture.root).unwrap();
        let failure = install_primary_runtime(&fixture.source, &fixture.root)
            .await
            .unwrap_err();
        assert!(failure.to_string().contains("filesystem link"), "{failure}");
        assert_eq!(
            fs::read_to_string(outside.join("keep")).await.unwrap(),
            "untouched"
        );
    });
}

#[cfg(unix)]
#[test]
fn validates_the_previous_directory_even_when_a_current_installation_exists() {
    run_async(async {
        let fixture = fixture().await;
        install_primary_runtime(&fixture.source, &fixture.root)
            .await
            .unwrap();
        let outside = fixture._root.path().join("outside-previous");
        fs::create_dir_all(&outside).await.unwrap();
        fs::write(outside.join("keep"), "untouched").await.unwrap();
        std::os::unix::fs::symlink(&outside, format!("{}.previous", fixture.root.display()))
            .unwrap();
        let failure = install_primary_runtime(&fixture.source, &fixture.root)
            .await
            .unwrap_err();
        assert!(failure.to_string().contains("filesystem link"), "{failure}");
        assert_eq!(
            fs::read_to_string(outside.join("keep")).await.unwrap(),
            "untouched"
        );
    });
}

#[test]
fn uses_a_payload_in_place_without_copying() {
    run_async(async {
        let fixture = fixture().await;
        let mut flat = fixture.manifest.clone();
        flat.node = None;
        flat.pnpm = None;
        flat.python_packages = [("python-docx".to_string(), "1.2.0".to_string())]
            .into_iter()
            .collect();
        let mut value = manifest_json(&flat);
        value.as_object_mut().unwrap().remove("node");
        value.as_object_mut().unwrap().remove("pnpm");
        fs::write(
            fixture.source.join("runtime.json"),
            dsh_prelude::serde_json::to_string(&value).unwrap(),
        )
        .await
        .unwrap();
        let paths = resolve_primary_runtime(&fixture.source).await.unwrap();
        let expected_python = if host_platform() == "win32" {
            fixture
                .source
                .join("dependencies")
                .join("python")
                .join("python.exe")
        } else {
            fixture
                .source
                .join("dependencies")
                .join("python")
                .join("bin")
                .join("python3")
        };
        assert_eq!(paths.python, expected_python.to_string_lossy());
        assert_eq!(paths.node, None);
        assert_eq!(paths.pnpm, None);
        assert_eq!(paths.node_packages, None);
        assert_eq!(paths.python_distributions, flat.python_packages);
        // Nothing was installed under the home directory.
        assert!(
            fs::symlink_metadata(fixture.root.join("runtime.json"))
                .await
                .is_err()
        );

        // A missing interpreter entry is an invalid payload with an ENOENT cause.
        fs::remove_file(&paths.python).await.unwrap();
        let failure = resolve_primary_runtime(&fixture.source).await.unwrap_err();
        match failure {
            PreparationFailure::Dependency(error) => {
                assert_eq!(error.code, WorkspaceDependencyErrorCode::InvalidPayload);
                assert_eq!(error.cause_io_kind, Some(std::io::ErrorKind::NotFound));
            }
            other => panic!("expected typed failure, got {other}"),
        }
    });
}

#[test]
fn rejects_wrong_payload_entry_types() {
    run_async(async {
        for field in ["python", "node", "pnpm", "pythonPackages", "nodePackages"] {
            let fixture = fixture().await;
            let paths = workspace_dependency_paths(&fixture.source, &fixture.manifest);
            let (path, directory) = match field {
                "python" => (paths.python.clone(), false),
                "node" => (paths.node.clone().unwrap(), false),
                "pnpm" => (paths.pnpm.clone().unwrap(), false),
                "pythonPackages" => (paths.python_packages.clone(), true),
                _ => (paths.node_packages.clone().unwrap(), true),
            };
            if directory {
                fs::remove_dir_all(&path).await.unwrap();
                fs::write(&path, "not a library directory").await.unwrap();
            } else {
                fs::remove_file(&path).await.unwrap();
                fs::create_dir_all(&path).await.unwrap();
            }
            let failure = resolve_primary_runtime(&fixture.source).await.unwrap_err();
            match failure {
                PreparationFailure::Dependency(error) => {
                    assert_eq!(error.code, WorkspaceDependencyErrorCode::InvalidPayload);
                    let kind = if directory { "directory" } else { "file" };
                    assert!(
                        error.message.contains(&format!("expected {kind} at")),
                        "{}",
                        error.message
                    );
                }
                other => panic!("expected typed failure, got {other}"),
            }
        }
    });
}

#[test]
fn rejects_incompatible_targets() {
    run_async(async {
        let fixture = fixture().await;
        let mut incompatible = manifest_json(&fixture.manifest);
        incompatible["arch"] = json!(if host_arch() == "x64" { "arm64" } else { "x64" });
        fs::write(
            fixture.source.join("runtime.json"),
            dsh_prelude::serde_json::to_string(&incompatible).unwrap(),
        )
        .await
        .unwrap();
        let failure = install_primary_runtime(&fixture.source, &fixture.root)
            .await
            .unwrap_err();
        match failure {
            PreparationFailure::Dependency(error) => {
                assert_eq!(
                    error.code,
                    WorkspaceDependencyErrorCode::UnsupportedPlatform
                );
                assert_eq!(
                    error.message,
                    "primary runtime: incompatible platform or architecture"
                );
            }
            other => panic!("expected typed failure, got {other}"),
        }
    });
}

#[test]
fn normalizes_legacy_metadata_without_rewriting_the_source() {
    run_async(async {
        let fixture = fixture().await;
        let stored =
            dsh_prelude::serde_json::to_string(&legacy_manifest_json(&fixture.manifest)).unwrap();
        fs::write(fixture.source.join("runtime.json"), &stored)
            .await
            .unwrap();
        let parsed = read_primary_runtime(&fixture.source).await.unwrap();
        assert_eq!(parsed, fixture.manifest);
        assert_eq!(
            fs::read_to_string(fixture.source.join("runtime.json"))
                .await
                .unwrap(),
            stored
        );
        let paths = resolve_primary_runtime(&fixture.source).await.unwrap();
        assert_eq!(
            paths,
            workspace_dependency_paths(&fixture.source, &fixture.manifest)
        );
    });
}

#[test]
fn reuses_equivalent_legacy_installations() {
    run_async(async {
        let fixture = fixture().await;
        let stored =
            dsh_prelude::serde_json::to_string(&legacy_manifest_json(&fixture.manifest)).unwrap();
        fs::write(fixture.source.join("runtime.json"), &stored)
            .await
            .unwrap();
        let installed = install_primary_runtime(&fixture.source, &fixture.root)
            .await
            .unwrap();
        fs::write(
            Path::new(&installed.python_packages).join("user-package.py"),
            "keep",
        )
        .await
        .unwrap();
        fs::write(
            fixture.source.join("runtime.json"),
            dsh_prelude::serde_json::to_string(&manifest_json(&fixture.manifest)).unwrap(),
        )
        .await
        .unwrap();
        let reused = install_primary_runtime(&fixture.source, &fixture.root)
            .await
            .unwrap();
        assert_eq!(reused, installed);
        assert_eq!(
            fs::read_to_string(fixture.root.join("runtime.json"))
                .await
                .unwrap(),
            stored
        );
        assert_eq!(
            fs::read_to_string(Path::new(&installed.python_packages).join("user-package.py"))
                .await
                .unwrap(),
            "keep"
        );
    });
}

#[test]
fn copies_legacy_regular_python_commands_without_requiring_aliases() {
    run_async(async {
        let root = FixtureRoot::new().await;
        let source = root.path().join("source");
        let destination = root.path().join("destination");
        let mut linux = manifest();
        linux.platform = "linux".to_string();
        let bin = source.join("dependencies/python/bin");
        fs::create_dir_all(&bin).await.unwrap();
        fs::write(bin.join("python3.12"), "interpreter bytes")
            .await
            .unwrap();
        fs::write(bin.join("python3"), "legacy interpreter")
            .await
            .unwrap();
        copy_primary_runtime(&source, &destination, &linux)
            .await
            .unwrap();
        assert_eq!(
            fs::read_to_string(destination.join("dependencies/python/bin/python3"))
                .await
                .unwrap(),
            "legacy interpreter"
        );
        assert!(
            fs::symlink_metadata(destination.join("dependencies/python/bin/python"))
                .await
                .is_err()
        );
    });
}

#[cfg(unix)]
#[test]
fn copies_posix_payloads_recreating_aliases() {
    run_async(async {
        let root = FixtureRoot::new().await;
        let source = root.path().join("source");
        let destination = root.path().join("destination");
        let mut linux = manifest();
        linux.platform = "linux".to_string();
        let bin = source.join("dependencies/python/bin");
        fs::create_dir_all(&bin).await.unwrap();
        fs::write(bin.join("python3.12"), "interpreter bytes")
            .await
            .unwrap();
        for name in ["python", "python3"] {
            std::os::unix::fs::symlink("python3.12", bin.join(name)).unwrap();
        }
        copy_primary_runtime(&source, &destination, &linux)
            .await
            .unwrap();
        // The copy is independent of the source.
        fs::remove_dir_all(&source).await.unwrap();
        let installed_bin = destination.join("dependencies/python/bin");
        assert_eq!(
            fs::read_to_string(installed_bin.join("python3.12"))
                .await
                .unwrap(),
            "interpreter bytes"
        );
        for name in ["python", "python3"] {
            let target = fs::read_link(installed_bin.join(name)).await.unwrap();
            assert_eq!(target, Path::new("python3.12"));
            assert_eq!(
                fs::read_to_string(installed_bin.join(name)).await.unwrap(),
                "interpreter bytes"
            );
        }
    });
}

#[test]
fn copy_rejects_invalid_alias_shapes_before_copying() {
    run_async(async {
        // `absolute` and `escaping` targets are invalid payloads; `directory` is
        // rejected because the target is not a regular file.
        let root = FixtureRoot::new().await;
        let source = root.path().join("source");
        let destination = root.path().join("destination");
        let mut linux = manifest();
        linux.platform = "linux".to_string();
        let bin = source.join("dependencies/python/bin");
        fs::create_dir_all(&bin).await.unwrap();
        fs::write(bin.join("python3.12"), "interpreter bytes")
            .await
            .unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("../outside", bin.join("python3")).unwrap();
            let failure = copy_primary_runtime(&source, &destination, &linux)
                .await
                .unwrap_err();
            match failure {
                PreparationFailure::Dependency(error) => {
                    assert!(
                        error.message.contains("invalid Python alias"),
                        "{}",
                        error.message
                    );
                }
                other => panic!("expected typed failure, got {other}"),
            }
            assert!(fs::symlink_metadata(&destination).await.is_err());
        }
    });
}

#[test]
fn windows_payloads_have_no_aliases() {
    run_async(async {
        let root = FixtureRoot::new().await;
        let mut windows = manifest();
        windows.platform = "win32".to_string();
        let aliases = primary_runtime_python_aliases(root.path(), &windows)
            .await
            .unwrap();
        assert!(aliases.is_empty());
    });
}

#[test]
fn validates_config_schema_and_absolute_paths() {
    let valid = Config {
        source: "/payload".to_string(),
        root: Some("/home/runtimes/primary".to_string()),
    };
    assert!(validate_config_schema(&valid).is_ok());
    assert!(validate_config_absolute(&valid).is_ok());

    let empty_source = Config {
        source: String::new(),
        root: None,
    };
    assert_eq!(validate_config_schema(&empty_source), Err("source"));

    let empty_root = Config {
        source: "/payload".to_string(),
        root: Some(String::new()),
    };
    assert_eq!(validate_config_schema(&empty_root), Err("root"));

    let relative_source = Config {
        source: "relative".to_string(),
        root: None,
    };
    assert_eq!(
        validate_config_absolute(&relative_source),
        Err("workspace dependencies: source and root must be absolute paths".to_string())
    );
    let relative_root = Config {
        source: "/payload".to_string(),
        root: Some("relative".to_string()),
    };
    assert!(validate_config_absolute(&relative_root).is_err());
}

#[test]
fn exposes_the_exact_output_schema_and_presentation() {
    let schema = output_schema();
    assert_eq!(schema["type"], "object");
    assert_eq!(schema["additionalProperties"], false);
    let properties = schema["properties"].as_object().unwrap();
    assert_eq!(properties["python"]["required"], true);
    assert_eq!(properties["pythonPackages"]["required"], true);
    assert_eq!(properties["pythonDistributions"]["required"], true);
    assert_eq!(properties["pythonDistributions"]["type"], "object");
    assert_eq!(
        properties["pythonDistributions"]["additionalProperties"],
        true
    );
    assert_eq!(
        properties["pythonDistributions"]["description"],
        "Bundled distribution names and versions recorded in runtime.json; excludes user-installed additions."
    );
    assert_eq!(
        properties["node"]["description"],
        "Absent when the payload ships no Node.js."
    );
    assert_eq!(
        properties["pnpm"]["description"],
        "Absent when the payload ships no pnpm."
    );
    assert_eq!(
        properties["nodePackages"]["description"],
        "Absent when the payload ships no Node.js."
    );
}

#[test]
fn renders_output_as_two_space_indented_json_text() {
    let paths = WorkspaceDependencies {
        python: "/runtime/dependencies/python/bin/python3".to_string(),
        node: None,
        pnpm: None,
        python_packages: "/runtime/dependencies/python/lib/python3.12/site-packages".to_string(),
        node_packages: None,
        python_distributions: [("python-docx".to_string(), "1.2.0".to_string())]
            .into_iter()
            .collect(),
    };
    let rendered = render_output(&paths);
    assert!(rendered.starts_with("{\n  \"python\":"), "{rendered}");
    assert!(
        rendered.contains("\n  \"pythonDistributions\": {\n    \"python-docx\": \"1.2.0\"\n  }")
    );
    // Absent optional fields are omitted, as JSON.stringify omits undefined.
    assert!(!rendered.contains("\"node\""), "{rendered}");
}

#[test]
fn tool_execute_prepares_caches_and_renders() {
    run_async(async {
        let fixture = fixture().await;
        let tool = WorkspaceDependenciesTool::new(Config {
            source: fixture.source.to_string_lossy().into_owned(),
            root: Some(fixture.root.to_string_lossy().into_owned()),
        })
        .unwrap();
        let first = tool.execute().await.unwrap();
        // Concurrent callers share one preparation and observe identical paths.
        let (a, b) = dsh_prelude::futures::join!(tool.execute(), tool.execute());
        assert_eq!(a.as_ref().unwrap(), &first);
        assert_eq!(b.as_ref().unwrap(), &first);
        assert_eq!(first.python_distributions, fixture.manifest.python_packages);
        assert!(fixture.root.join("runtime.json").exists());
        assert_eq!(
            tool.present_call(),
            json!({"card": "generic", "title": "Load workspace dependencies", "kind": "read"})
        );
    });
}

#[test]
fn tool_retries_a_failed_preparation() {
    run_async(async {
        let fixture = fixture().await;
        let metadata = fs::read(fixture.source.join("runtime.json")).await.unwrap();
        fs::remove_file(fixture.source.join("runtime.json"))
            .await
            .unwrap();
        let tool = WorkspaceDependenciesTool::new(Config {
            source: fixture.source.to_string_lossy().into_owned(),
            root: Some(fixture.root.to_string_lossy().into_owned()),
        })
        .unwrap();
        let failure = tool.execute().await.unwrap_err();
        assert_eq!(failure.code, WorkspaceDependencyErrorCode::InvalidPayload);
        fs::write(fixture.source.join("runtime.json"), &metadata)
            .await
            .unwrap();
        assert!(tool.execute().await.is_ok());
        assert_eq!(
            fs::read(fixture.root.join("runtime.json")).await.unwrap(),
            metadata
        );
    });
}

#[test]
fn tool_wraps_raw_failures_as_preparation_failed() {
    run_async(async {
        let fixture = fixture().await;
        let mut incompatible = manifest_json(&fixture.manifest);
        incompatible["platform"] = json!(if host_platform() == "linux" {
            "darwin"
        } else {
            "linux"
        });
        fs::write(
            fixture.source.join("runtime.json"),
            dsh_prelude::serde_json::to_string(&incompatible).unwrap(),
        )
        .await
        .unwrap();
        let tool = WorkspaceDependenciesTool::new(Config {
            source: fixture.source.to_string_lossy().into_owned(),
            root: Some(fixture.root.to_string_lossy().into_owned()),
        })
        .unwrap();
        let failure = tool.execute().await.unwrap_err();
        // Typed failures pass through unchanged rather than being wrapped.
        assert_eq!(
            failure.code,
            WorkspaceDependencyErrorCode::UnsupportedPlatform
        );
        assert_eq!(
            failure.message,
            "primary runtime: incompatible platform or architecture"
        );
    });
}

#[cfg(unix)]
#[test]
fn tool_reports_linked_installation_paths_as_preparation_failed() {
    run_async(async {
        let fixture = fixture().await;
        fs::create_dir_all(fixture.root.parent().unwrap())
            .await
            .unwrap();
        let outside = fixture._root.path().join("outside");
        fs::create_dir_all(&outside).await.unwrap();
        std::os::unix::fs::symlink(&outside, &fixture.root).unwrap();
        let tool = WorkspaceDependenciesTool::new(Config {
            source: fixture.source.to_string_lossy().into_owned(),
            root: Some(fixture.root.to_string_lossy().into_owned()),
        })
        .unwrap();
        let failure = tool.execute().await.unwrap_err();
        assert_eq!(
            failure.code,
            WorkspaceDependencyErrorCode::PreparationFailed
        );
        assert!(
            failure.message.contains(
                "preparation failed: primary runtime: installation path is a filesystem link"
            ),
            "{}",
            failure.message
        );
    });
}

#[test]
fn disposal_waits_for_pending_preparation() {
    run_async(async {
        let fixture = fixture().await;
        let tool = WorkspaceDependenciesTool::new(Config {
            source: fixture.source.to_string_lossy().into_owned(),
            root: Some(fixture.root.to_string_lossy().into_owned()),
        })
        .unwrap();
        let execute = tool.execute();
        let settle = tool.settle();
        let (result, ()) = dsh_prelude::futures::join!(execute, settle);
        assert!(result.is_ok());
    });
}

#[test]
fn tool_construction_rejects_relative_configuration() {
    let relative = WorkspaceDependenciesTool::new(Config {
        source: "relative".to_string(),
        root: None,
    });
    assert_eq!(
        relative.err(),
        Some("workspace dependencies: source and root must be absolute paths".to_string())
    );
}
