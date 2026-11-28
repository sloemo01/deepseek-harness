//! Composition-root glue between the native Host process and the migrated
//! Cordis profile boot stack.
//!
//! Oracle: `apps/cli/src/profile-boot.ts` and `apps/desktop-host/src/index.ts`.
//! This module deliberately owns no plugin behavior. It resolves launch facts,
//! composes the profile patch layers in oracle order, supplies launcher-owned
//! services, activates the tree through the canonical loader, and keeps the
//! booted runtime alive for exactly the Host lifetime.

use dsh_boot_app_boot::units::u093a::{
    self as app_boot, Booted, ComposeProfile, Composition, LaunchEnvironment, LegacyModule,
    LegacyResolver, Platform, Registry, boot_with, compose_profile, embedded_bundle_patches,
    environment, load_overlay_patches, required_startup_entry_ids,
};
use dsh_boot_cmdline::units::u100a::{AppExit, AppReady, Launcher};
use dsh_boot_plugin_manager::units::u094b::manager::{
    PluginManagerNativeFactory, PluginManagerProfileContext, PluginManagerProfileContextProvider,
};
use dsh_boot_plugin_manager::units::u094c::tools::PluginManagerToolNativeFactory;
use dsh_cordis::js_bridge::{NodeJsBridge, NodeJsBridgeConfig};
use dsh_prelude::anyhow::{Context as _, Result, anyhow, ensure};
use dsh_vendor_include::units::u102a as include;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio::sync::watch;

/// Root config content written before activation. The composed tree is patch
/// layers over this intentionally empty root, as in `profile-boot.ts`.
const PROFILE_ROOT_CONFIG: &str = "# dsh profile root — an empty entry list. The tree is composed as patches:\n# each bundle in package.json's dsh.profile.bundles, then cordis.patch.yml, then any\n# --patch overlays. Edit cordis.patch.yml, not this file.\n[]\n";

/// Inputs every Host surface must freeze before profile evaluation.
#[derive(Debug, Clone)]
pub struct RuntimeBootOptions {
    pub args: Vec<String>,
    pub cwd: PathBuf,
    pub home: PathBuf,
    /// Directory containing the installation's `node_modules` (or itself in a
    /// development checkout). Package resolution remains immutable for the run.
    pub install_directory: PathBuf,
    /// Explicit `--patch` overlays in argv order.
    pub overlays: Vec<PathBuf>,
    /// Required entry ids. `None` uses the app-boot startup policy.
    pub required_entries: Option<Vec<String>>,
    /// A profile directory supplied directly by the embedding application.
    /// Desktop uses this for its project profile; CLI named profiles use `None`.
    pub profile_directory: Option<PathBuf>,
    pub profile_name: String,
}

pub struct RuntimeBoot {
    pub booted: Booted,
    pub warnings: Vec<String>,
    pub inventory: Vec<app_boot::CompositionInventoryRow>,
    pub boot_diff: Vec<app_boot::BootDiffRow>,
    ready: Arc<AppReady>,
    exit_requests: watch::Receiver<Option<u8>>,
}

impl RuntimeBoot {
    /// Launcher-owned readiness, committed only after the transport is bound.
    pub fn mark_transport_ready(&self) {
        self.ready.settle(true);
    }

    pub fn mark_transport_failed(&self) {
        self.ready.settle(false);
    }

    /// Exit requested by a mounted application plugin, if any.
    pub fn exit_events(&self) -> watch::Receiver<Option<u8>> {
        self.exit_requests.clone()
    }

    /// Emit the activation diff summary used to audit native composition coverage.
    pub fn log_composition_diff(&self) {
        let mut native = 0usize;
        let mut groups = 0usize;
        let mut intentional_legacy = 0usize;
        let mut unexpected_legacy = 0usize;
        let mut inactive = 0usize;
        for row in &self.boot_diff {
            match row.actual {
                app_boot::BootDiffResolution::NativeFactory => native += 1,
                app_boot::BootDiffResolution::DeclarativeGroup => groups += 1,
                app_boot::BootDiffResolution::IntentionalLegacy => intentional_legacy += 1,
                app_boot::BootDiffResolution::UnexpectedLegacy => unexpected_legacy += 1,
                app_boot::BootDiffResolution::Inactive => inactive += 1,
            }
        }
        tracing::info!(
            composed_rows = self.inventory.len(),
            native,
            groups,
            intentional_legacy,
            unexpected_legacy,
            inactive,
            "profile composition activation diff"
        );
    }

    pub async fn shutdown(self) {
        self.booted.runtime.shutdown().await;
    }
}

fn user_home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("USERPROFILE").map(PathBuf::from))
        .unwrap_or_else(std::env::temp_dir)
}

/// Resolve the Harness home with the same precedence as `resolveDshHome`:
/// explicit value, inherited `DSH_HOME`, then `~/.dsh`.
pub fn harness_home(explicit: Option<&str>) -> Result<PathBuf> {
    let inherited = std::env::var("DSH_HOME").ok();
    app_boot::resolve_home(explicit, inherited.as_deref(), &user_home()).map_err(Into::into)
}

/// Best-effort installation root discovery for source and packaged launches.
/// Explicit environment wins; otherwise ancestors of the executable and cwd are
/// inspected for the package runtime. The compile-time checkout is only a
/// development fallback.
pub fn discover_install_directory() -> PathBuf {
    for name in ["DSH_RUNTIME_DIR", "DSH_INSTALL_DIR"] {
        if let Some(path) = std::env::var_os(name).filter(|value| !value.is_empty()) {
            return PathBuf::from(path);
        }
    }
    let has_runtime = |anchor: &Path| {
        anchor
            .join("node_modules/@deepseek-ai/dsh/package.json")
            .is_file()
            || anchor.join("apps/cli/package.json").is_file()
            || anchor.join("package.json").is_file()
    };
    for seed in [
        std::env::current_exe()
            .ok()
            .and_then(|path| path.parent().map(Path::to_path_buf)),
        std::env::current_dir().ok(),
    ]
    .into_iter()
    .flatten()
    {
        if let Some(found) = seed.ancestors().find(|ancestor| has_runtime(ancestor)) {
            return found.to_path_buf();
        }
    }
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(3)
        .unwrap_or_else(|| Path::new("."))
        .to_path_buf()
}

/// The installation anchor is a package.json file. Packaged runtimes normally
/// carry `node_modules/@deepseek-ai/dsh/package.json`; a source checkout uses
/// `apps/cli/package.json` when present.
pub fn install_anchor(install_directory: &Path) -> PathBuf {
    let packaged = install_directory.join("node_modules/@deepseek-ai/dsh/package.json");
    if packaged.is_file() {
        return packaged;
    }
    let source = install_directory.join("apps/cli/package.json");
    if source.is_file() {
        return source;
    }
    install_directory.join("package.json")
}

fn export_target(value: &serde_json::Value) -> Option<&str> {
    match value {
        serde_json::Value::String(target) => Some(target),
        serde_json::Value::Object(conditions) => ["import", "node", "default"]
            .iter()
            .find_map(|key| conditions.get(*key).and_then(export_target)),
        _ => None,
    }
}

/// Resolve one package or package subpath through its package.json exports.
/// The oracle intercepts Node resolution with the immutable runtime package
/// table; the Node compatibility worker cannot intercept nested imports, so
/// the admission boundary resolves the entrypoint explicitly and Node's real
/// package-local links resolve nested dependencies.
fn package_entrypoint(package_dir: &Path, package_root: &str, name: &str) -> Result<PathBuf> {
    let manifest_path = package_dir.join("package.json");
    let manifest: serde_json::Value = serde_json::from_slice(
        &std::fs::read(&manifest_path)
            .with_context(|| format!("read {}", manifest_path.display()))?,
    )
    .with_context(|| format!("parse {}", manifest_path.display()))?;
    let suffix = name
        .strip_prefix(package_root)
        .expect("package root is a prefix");
    ensure!(
        suffix.is_empty() || suffix.starts_with('/'),
        "invalid package subpath {name:?}"
    );
    let export_key = if suffix.is_empty() {
        ".".to_owned()
    } else {
        format!(".{suffix}")
    };
    let exports = manifest.get("exports");
    let target = exports
        .and_then(|exports| exports.get(&export_key))
        .and_then(export_target)
        .or_else(|| {
            if suffix.is_empty() {
                manifest.get("main").and_then(serde_json::Value::as_str)
            } else {
                None
            }
        })
        .ok_or_else(|| anyhow!("package {package_root} exports no entry {export_key}"))?;
    ensure!(
        target.starts_with("./") && !target.split('/').any(|part| part == ".."),
        "package {package_root} export {export_key} is not a package-local file"
    );
    let path = package_dir.join(target.strip_prefix("./").expect("checked prefix"));
    ensure!(
        path.is_file(),
        "package {package_root} entry {} does not exist",
        path.display()
    );
    Ok(path)
}

fn valid_package_root(name: &str) -> Option<String> {
    let valid_part = |part: &str| {
        !part.is_empty()
            && part != "."
            && part != ".."
            && part
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"-._~".contains(&byte))
    };
    if let Some(scoped) = name.strip_prefix('@') {
        let mut parts = scoped.split('/');
        let scope = parts.next()?;
        let package = parts.next()?;
        (valid_part(scope) && valid_part(package)).then(|| format!("@{scope}/{package}"))
    } else {
        let package = name.split('/').next()?;
        valid_part(package).then(|| package.to_owned())
    }
}

/// Filesystem-backed admission for legacy modules. Native factories always win;
/// this resolver exists only so unmigrated product plugins fail or run at one
/// explicit compatibility boundary instead of being silently skipped.
struct RuntimeLegacyResolver {
    install_directory: PathBuf,
    profile_directory: PathBuf,
    packages: HashMap<String, PathBuf>,
}

impl LegacyResolver for RuntimeLegacyResolver {
    fn resolve(&self, _id: &str, name: &str) -> Result<Option<LegacyModule>> {
        if name.starts_with("file://")
            || name.starts_with("./")
            || name.starts_with("../")
            || Path::new(name).is_absolute()
        {
            return Ok(Some(LegacyModule {
                specifier: name.to_owned(),
                base_url: None,
            }));
        }
        if name.starts_with("@deepseek-ai/") && app_boot::legacy_admission(name).is_none() {
            return Err(anyhow!(
                "first-party plugin {name:?} has no native factory and no explicit compatibility admission"
            ));
        }
        let Some(package_root) = valid_package_root(name) else {
            return Ok(None);
        };
        if let Some(package_dir) = self.packages.get(&package_root) {
            let entrypoint = package_entrypoint(package_dir, &package_root, name)?;
            return Ok(Some(LegacyModule {
                specifier: entrypoint.display().to_string(),
                base_url: Some(package_dir.display().to_string()),
            }));
        }
        let source_cli = self.install_directory.join("apps/cli");
        for base in [
            self.profile_directory.clone(),
            self.install_directory.clone(),
            source_cli,
        ] {
            if base
                .join("node_modules")
                .join(&package_root)
                .join("package.json")
                .is_file()
            {
                return Ok(Some(LegacyModule {
                    specifier: name.to_owned(),
                    base_url: Some(base.display().to_string()),
                }));
            }
        }
        if package_root.starts_with("@deepseek-ai/") {
            return Err(anyhow!(
                "cannot resolve product plugin package {package_root:?} from {} or {}",
                self.install_directory.display(),
                self.profile_directory.display()
            ));
        }
        Ok(None)
    }
}

fn compose_directory_profile(
    dir: &Path,
    install_anchor: &Path,
    home: &Path,
    overlays: &[PathBuf],
    cwd: &Path,
) -> Result<Composition> {
    let profile = app_boot::profile::load_profile_directory("dsh", dir, install_anchor, true)
        .map_err(|message| anyhow!(message))?;
    let manifest =
        app_boot::read_profile_manifest("dsh", dir).map_err(|message| anyhow!(message))?;
    std::fs::write(profile.dir.join("cordis.yml"), PROFILE_ROOT_CONFIG)
        .with_context(|| format!("write {}", profile.dir.join("cordis.yml").display()))?;

    let mut labels = Vec::new();
    let mut patches = Vec::new();
    let mut push = |label: String, values: Vec<dsh_prelude::serde_json::Value>| {
        labels.extend(std::iter::repeat_n(label, values.len()));
        patches.extend(values);
    };
    let mut layers = profile
        .layers
        .iter()
        .map(|layer| (layer.package_name.clone(), layer.patches.clone()))
        .collect::<HashMap<_, _>>();
    for bundle in manifest.bundles() {
        if let Some(data) = embedded_bundle_patches(&bundle) {
            layers.remove(&bundle);
            for (file, content) in data {
                let path = install_anchor.join(&bundle).join(file);
                push(bundle.clone(), include::parse_patch(content, &path)?);
            }
        } else if let Some(values) = layers.remove(&bundle) {
            push(bundle, values);
        } else {
            eprintln!(
                "dsh: skipping profile bundle {}: package is not installed and no native embedded bundle exists",
                dsh_prelude::serde_json::to_string(&bundle).unwrap_or_default()
            );
        }
    }
    push(
        profile.patch_path.display().to_string(),
        profile.patches.clone(),
    );
    let home_patch = home.join(app_boot::PROFILE_PATCH_FILENAME);
    if home_patch.try_exists()? {
        push(
            home_patch.display().to_string(),
            load_overlay_patches("dsh", &home_patch).map_err(|message| anyhow!(message))?,
        );
    }
    for overlay in overlays {
        let path = cwd.join(overlay);
        push(
            path.display().to_string(),
            include::read_patch(&path, false)?,
        );
    }
    let mut warnings = Vec::new();
    let tree = include::compose(Vec::new(), patches, |index, message| {
        if let Some(label) = labels.get(index) {
            warnings.push(format!("{label}: {message}"));
        } else {
            warnings.push(message);
        }
    })?;
    Ok(Composition {
        name: profile.name,
        directory: profile.dir,
        tree,
        layers: Vec::new(),
        warnings,
        skipped_bundles: profile
            .skipped_bundles
            .into_iter()
            .filter(|skipped| embedded_bundle_patches(&skipped.package_name).is_none())
            .map(|skipped| app_boot::SkippedBundle {
                package_name: skipped.package_name,
                reason: skipped.reason,
            })
            .collect(),
    })
}

fn compose(options: &RuntimeBootOptions) -> Result<Composition> {
    if let Some(directory) = &options.profile_directory {
        return compose_directory_profile(
            directory,
            &install_anchor(&options.install_directory),
            &options.home,
            &options.overlays,
            &options.cwd,
        );
    }
    let composition = compose_profile(ComposeProfile {
        name: &options.profile_name,
        home: &options.home,
        install_directory: &options.install_directory,
        cwd: &options.cwd,
        overlays: &options.overlays,
        default_only: false,
        platform: Platform::current(),
        admission: None,
    })?;
    std::fs::write(
        composition.directory.join("cordis.yml"),
        PROFILE_ROOT_CONFIG,
    )
    .with_context(|| {
        format!(
            "write {}",
            composition.directory.join("cordis.yml").display()
        )
    })?;
    for skipped in &composition.skipped_bundles {
        eprintln!(
            "dsh: skipping profile bundle {}: {}",
            serde_json::to_string(&skipped.package_name).unwrap_or_default(),
            skipped.reason
        );
    }
    Ok(composition)
}

fn launch_environment(options: &RuntimeBootOptions) -> Result<(LaunchEnvironment, Vec<String>)> {
    let mut warnings = Vec::new();
    let environment = environment(&options.cwd, &options.home, std::env::vars(), |warning| {
        warnings.push(warning)
    })?;
    Ok((environment, warnings))
}

fn bridge() -> Arc<NodeJsBridge> {
    let mut config = NodeJsBridgeConfig::default();
    if let Some(node) = std::env::var_os("DSH_NODE_EXECUTABLE").filter(|value| !value.is_empty()) {
        config.node_bin = PathBuf::from(node);
    }
    Arc::new(NodeJsBridge::new(config))
}

/// Compose and activate one profile. Startup failure is loud and the partially
/// mounted tree is unwound by the loader before this returns an error.
pub async fn boot_profile(options: RuntimeBootOptions) -> Result<RuntimeBoot> {
    ensure!(
        !options.profile_name.is_empty(),
        "profile boot requires a profile name"
    );
    let composition = compose(&options)?;
    let (environment, mut warnings) = launch_environment(&options)?;
    warnings.extend(composition.warnings.iter().cloned());

    let install_anchor = install_anchor(&options.install_directory);
    let resolution_profile = app_boot::profile::load_profile_directory(
        "dsh",
        &composition.directory,
        &install_anchor,
        true,
    )
    .map_err(|message| anyhow!(message))?;
    let resolution = app_boot::profile::create_runtime_resolution(
        &install_anchor,
        Some(&resolution_profile),
        &options.home,
    )
    .map_err(|message| anyhow!(message))?;
    let plugin_packages = dsh_boot_app_boot::units::u093d::PluginPackagesPlugin::new(
        dsh_boot_app_boot::units::u093d::PluginPackagesConfig {
            resolution: Some(resolution.clone()),
        },
    );
    let packages = resolution
        .entries
        .iter()
        .map(|entry| (entry.name.clone(), entry.package_dir.clone()))
        .collect();

    let mut registry = Registry::default();
    app_boot::register_builtin_factories(&mut registry);
    registry.register_default(
        "@deepseek-ai/dsh-plugin-manager",
        Arc::new(PluginManagerNativeFactory::default()),
    );
    registry.register_default(
        "@deepseek-ai/dsh-plugin-manager/tools",
        Arc::new(PluginManagerToolNativeFactory::default()),
    );
    let inventory = app_boot::inventory_composition(&composition, &registry);
    let profile_directory = composition.directory.clone();
    registry.set_legacy_resolver(Arc::new(RuntimeLegacyResolver {
        install_directory: options.install_directory.clone(),
        profile_directory,
        packages,
    }));

    let (exit_sender, exit_requests) = watch::channel(None::<u8>);
    let exit = Arc::new(AppExit(Arc::new(move |code| {
        exit_sender.send_replace(Some(code));
    })));
    let ready = Arc::new(AppReady::default());
    let launcher = Launcher {
        args: options.args.clone(),
        exit,
        ready: Some(ready.clone()),
    };
    let required = options.required_entries.unwrap_or_else(|| {
        required_startup_entry_ids()
            .into_iter()
            .map(str::to_owned)
            .collect()
    });
    let profile_context_provider = PluginManagerProfileContextProvider {
        context: PluginManagerProfileContext {
            name: options.profile_name.clone(),
            dir: composition.directory.clone(),
            install_anchor: install_anchor.clone(),
            started_bundles: resolution_profile
                .layers
                .iter()
                .map(|layer| layer.package_name.clone())
                .collect(),
        },
    };
    let booted = boot_with(
        composition,
        &registry,
        bridge(),
        &environment,
        &options.cwd,
        &options.home,
        &required,
        &[&plugin_packages, &launcher, &profile_context_provider],
    )
    .await;
    let booted = match booted {
        Ok(booted) => booted,
        Err(error) => {
            ready.settle(false);
            return Err(error);
        }
    };
    let unadmitted_legacy = booted
        .activations
        .iter()
        .filter(|activation| {
            matches!(activation.kind, app_boot::ActivationKind::Legacy { .. })
                && activation.name.starts_with("@deepseek-ai/")
                && app_boot::legacy_admission(&activation.name).is_none()
        })
        .map(|activation| format!("{} ({})", activation.id, activation.name))
        .collect::<Vec<_>>();
    ensure!(
        unadmitted_legacy.is_empty(),
        "first-party production rows resolved through Node without an explicit compatibility admission: {}",
        unadmitted_legacy.join(", ")
    );
    warnings.extend(
        booted
            .warnings
            .iter()
            .map(|warning| format!("{}: {}", warning.id, warning.message)),
    );
    let boot_diff = app_boot::boot_diff(&inventory, &booted.activations);
    Ok(RuntimeBoot {
        booted,
        warnings,
        inventory,
        boot_diff,
        ready,
        exit_requests,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn package_entrypoint_uses_exact_runtime_exports() {
        let root =
            std::env::temp_dir().join(format!("dsh-runtime-boot-test-{}", uuid::Uuid::new_v4()));
        let package = root.join("package");
        std::fs::create_dir_all(package.join("lib")).unwrap();
        std::fs::write(
            package.join("package.json"),
            r#"{
              "name":"@deepseek-ai/fixture",
              "exports":{
                ".":{"types":"./lib/index.d.ts","default":"./lib/index.js"},
                "./host":"./lib/host.js"
              }
            }"#,
        )
        .unwrap();
        std::fs::write(package.join("lib/index.js"), "").unwrap();
        std::fs::write(package.join("lib/host.js"), "").unwrap();
        assert_eq!(
            package_entrypoint(&package, "@deepseek-ai/fixture", "@deepseek-ai/fixture").unwrap(),
            package.join("lib/index.js")
        );
        assert_eq!(
            package_entrypoint(
                &package,
                "@deepseek-ai/fixture",
                "@deepseek-ai/fixture/host"
            )
            .unwrap(),
            package.join("lib/host.js")
        );
        assert!(
            package_entrypoint(
                &package,
                "@deepseek-ai/fixture",
                "@deepseek-ai/fixture/missing"
            )
            .is_err()
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn package_roots_are_scoped_and_reject_traversal() {
        assert_eq!(
            valid_package_root("@deepseek-ai/dsh-tool-cordis/host"),
            Some("@deepseek-ai/dsh-tool-cordis".to_owned())
        );
        assert_eq!(
            valid_package_root("plain/subpath"),
            Some("plain".to_owned())
        );
        assert!(valid_package_root("../escape").is_none());
    }

    #[test]
    fn explicit_profile_composition_uses_embedded_bundles() {
        let root =
            std::env::temp_dir().join(format!("dsh-runtime-compose-test-{}", uuid::Uuid::new_v4()));
        let install = root.join("install");
        let home = root.join("home");
        let project = root.join("project");
        dsh_host::desktop_runtime::ensure_project_profile(&project).unwrap();
        let composition = compose_directory_profile(&project, &install, &home, &[], &project)
            .expect("embedded desktop profile composes");
        for id in [
            "webserver",
            "web-runtime",
            "modules",
            "connection",
            "agent-loop",
        ] {
            assert!(
                composition
                    .tree
                    .entries
                    .iter()
                    .any(|entry| entry["id"] == id),
                "embedded composition is missing {id}"
            );
        }
        assert!(
            composition.skipped_bundles.iter().all(|skipped| !matches!(
                skipped.package_name.as_str(),
                "@deepseek-ai/dsh-base" | "@deepseek-ai/dsh-web-app"
            )),
            "embedded bundles must not be reported as skipped: {:?}",
            composition
                .skipped_bundles
                .iter()
                .map(|skipped| skipped.package_name.as_str())
                .collect::<Vec<_>>()
        );
        let _ = std::fs::remove_dir_all(root);
    }
}
