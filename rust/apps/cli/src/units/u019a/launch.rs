use super::{Dump, ProfileInvocation};
use dsh_boot_app_boot::units::u093a::{
    self as app_boot, Booted, BundleAdmission, ComposeProfile, Composition, LaunchEnvironment,
    Platform, Registry,
};
use dsh_boot_cmdline::units::u100a::{AppExit, AppReady, Launcher};
use dsh_cordis::{Plugin, js_bridge::JsBridge};
use dsh_prelude::{
    anyhow::{Context, Result, anyhow, bail, ensure},
    serde_json::Value,
    tokio::sync::watch,
};
use std::{collections::BTreeMap, fs, io, path::Path, sync::Arc};

const ROOT_CONFIG: &str =
    "# dsh profile root — an empty entry list. The tree is composed as patches:
# each bundle in package.json's dsh.profile.bundles, then cordis.patch.yml, then any
# --patch overlays. Edit cordis.patch.yml, not this file.
[]
";
const TEMPLATES: &[&str] = &["acp", "headless", "sdk", "sdk-minimal", "web"];

/// Replace a custom profile in a sibling staging directory and restore it if promotion fails.
pub fn initialize_from_default(
    home: &Path,
    name: &str,
    source: &str,
    mut warn: impl FnMut(String),
) -> Result<()> {
    let path = app_boot::profile_directory(home, name)?;
    let bundles = app_boot::template(source).ok_or_else(|| {
        anyhow!(
            "dsh: unknown default profile {source:?}; expected one of {}",
            TEMPLATES.join(", ")
        )
    })?;
    ensure!(
        !TEMPLATES
            .iter()
            .any(|shipped| name.eq_ignore_ascii_case(shipped))
            && !name.eq_ignore_ascii_case("desktop"),
        "dsh: profile {name:?} is reserved and cannot be a custom profile target"
    );
    let parent = path.parent().expect("named profile parent");
    fs::create_dir_all(parent)?;
    let staging = tempfile::Builder::new()
        .prefix(".dsh-profile-")
        .tempdir_in(parent)?;
    let previous = staging.path().join("previous");
    let fresh = staging.path().join("new");
    app_boot::init_profile(&fresh, name, bundles)?;
    let displaced = match fs::rename(&path, &previous) {
        Ok(()) => true,
        Err(error) if error.kind() == io::ErrorKind::NotFound => false,
        Err(error) => return Err(error).with_context(|| format!("stage {}", path.display())),
    };
    if let Err(promote) = fs::rename(&fresh, &path) {
        if path.symlink_metadata().is_ok() {
            return Err(promote).with_context(|| {
                format!(
                    "dsh: profile {name:?} was recreated concurrently at {}",
                    path.display()
                )
            });
        }
        if displaced {
            if let Err(restore) = fs::rename(&previous, &path) {
                let retained = staging.keep();
                bail!(
                    "dsh: profile replacement failed ({promote}) and {} could not be restored ({restore}) from {}",
                    path.display(),
                    retained.join("previous").display()
                );
            }
        }
        return Err(promote).with_context(|| format!("replace {}", path.display()));
    }
    let staging_path = staging.path().to_owned();
    if let Err(error) = staging.close() {
        warn(format!(
            "dsh: replaced profile {name:?} but could not remove {}: {error}",
            staging_path.display()
        ));
    }
    Ok(())
}

pub struct LaunchLocation<'a> {
    pub home: &'a Path,
    pub cwd: &'a Path,
    pub install_directory: &'a Path,
    pub platform: Platform<'a>,
    pub bundle_admission: Option<&'a dyn BundleAdmission>,
}

pub fn prepare_profile(
    invocation: &ProfileInvocation,
    location: &LaunchLocation<'_>,
    mut warn: impl FnMut(String),
) -> Result<Composition> {
    if let Some(source) = &invocation.from_default_profile {
        initialize_from_default(location.home, &invocation.profile, source, &mut warn)?;
    }
    let composition = app_boot::compose_profile(ComposeProfile {
        name: &invocation.profile,
        home: location.home,
        install_directory: location.install_directory,
        cwd: location.cwd,
        overlays: &invocation.patches,
        default_only: invocation.dump == Some(Dump::DefaultConfig),
        platform: location.platform,
        admission: location.bundle_admission,
    })?;
    for skipped in &composition.skipped_bundles {
        warn(format!(
            "dsh: skipped bundle {}: {}",
            skipped.package_name, skipped.reason
        ));
    }
    for warning in &composition.warnings {
        warn(format!("dsh: {warning}"));
    }
    let root = composition.directory.join("cordis.yml");
    fs::write(&root, ROOT_CONFIG).with_context(|| format!("write {}", root.display()))?;
    Ok(composition)
}

pub trait SchemaProvider {
    fn schema(&self, profile: &Composition) -> Result<Value>;
}

pub fn render_dump(
    dump: Dump,
    profile: &Composition,
    schema: &dyn SchemaProvider,
) -> Result<String> {
    match dump {
        Dump::Config | Dump::DefaultConfig => Ok(profile.dump()),
        Dump::Schema => Ok(format!(
            "{}\n",
            dsh_prelude::serde_json::to_string_pretty(&schema.schema(profile)?)?
        )),
    }
}

/// Encode the selected profile as the version component of a User-Agent product.
pub fn user_agent_profile(name: &str) -> String {
    use std::fmt::Write;
    let mut encoded = String::new();
    for byte in name.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.!~*'".contains(&byte) {
            encoded.push(char::from(byte));
        } else {
            write!(&mut encoded, "%{byte:02X}").expect("format into string");
        }
    }
    encoded
}

pub fn launch_environment(
    location: &LaunchLocation<'_>,
    name: &str,
    inherited: impl IntoIterator<Item = (String, String)>,
    warn: impl FnMut(String),
) -> Result<LaunchEnvironment> {
    let mut inherited: BTreeMap<_, _> = inherited.into_iter().collect();
    inherited.insert(
        "DSH_USER_AGENT_SUFFIX".to_owned(),
        format!("dsh-profile/{}", user_agent_profile(name)),
    );
    app_boot::environment(location.cwd, location.home, inherited, warn)
}

pub struct ProfileRuntime {
    pub booted: Booted,
    pub ready: Arc<AppReady>,
    exit: watch::Receiver<Option<u8>>,
}

pub enum BootOutcome {
    Running(ProfileRuntime),
    Exited(u8),
}

impl ProfileRuntime {
    /// Wait for the first exit request from the mounted application.
    pub async fn requested_exit(&mut self) -> u8 {
        self.exit
            .wait_for(Option::is_some)
            .await
            .map_or(1, |value| value.expect("requested exit"))
    }

    pub async fn shutdown(self) {
        self.ready.settle(false);
        self.booted.runtime.shutdown().await;
    }
}

/// Mount a prepared profile. The executable commits readiness once its own host setup succeeds.
pub async fn boot_profile(
    profile: Composition,
    args: Vec<String>,
    location: &LaunchLocation<'_>,
    environment: &LaunchEnvironment,
    registry: &Registry,
    bridge: Arc<dyn JsBridge>,
    required: &[String],
    providers: &[&dyn Plugin],
) -> Result<BootOutcome> {
    let (sender, exit) = watch::channel(None);
    let ready = Arc::new(AppReady::default());
    let launcher = Launcher {
        args,
        ready: Some(ready.clone()),
        exit: Arc::new(AppExit(Arc::new(move |code| {
            sender.send_if_modified(|exit| {
                if exit.is_some() {
                    return false;
                }
                *exit = Some(code);
                true
            });
        }))),
    };
    let mut providers = providers.to_vec();
    providers.insert(0, &launcher);
    let boot = app_boot::boot_with(
        profile,
        registry,
        bridge,
        environment,
        location.cwd,
        location.home,
        required,
        &providers,
    )
    .await;
    let requested = *exit.borrow();
    match boot {
        Ok(booted) if requested.is_some() => {
            ready.settle(false);
            booted.runtime.shutdown().await;
            Ok(BootOutcome::Exited(requested.expect("recorded exit")))
        }
        Ok(booted) => Ok(BootOutcome::Running(ProfileRuntime {
            booted,
            exit,
            ready,
        })),
        Err(error) if requested.is_some() && error.is::<app_boot::StartupError>() => {
            ready.settle(false);
            Ok(BootOutcome::Exited(requested.expect("recorded exit")))
        }
        Err(error) => {
            ready.settle(false);
            Err(error)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_profile_uses_template_instead_of_shipped_profile_state() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let path = app_boot::profile_directory(home, "custom").unwrap();
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("old"), "").unwrap();
        initialize_from_default(home, "custom", "sdk", |_| {}).unwrap();
        assert!(!path.join("old").exists());
        let manifest: Value =
            dsh_prelude::serde_json::from_slice(&fs::read(path.join("package.json")).unwrap())
                .unwrap();
        assert_eq!(
            manifest["dsh"]["profile"]["bundles"],
            dsh_prelude::serde_json::json!(app_boot::template("sdk").unwrap())
        );
        assert!(initialize_from_default(home, "SDK", "sdk", |_| {}).is_err());
        assert_eq!(
            user_agent_profile("My (测试)%"),
            "My%20%28%E6%B5%8B%E8%AF%95%29%25"
        );
    }
}
